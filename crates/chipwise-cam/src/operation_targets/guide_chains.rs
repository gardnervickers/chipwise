//! Resolve each authored guide independently. Side, depth, and width come from
//! the selected geometry or an explicit contour setting.
mod capsule;
mod channel;
pub(super) use channel::drawn_slot;
mod fins;
mod placement;
mod profile;
mod slot;
use chipwise_geom::{Point2, Point3, plane2d::Contour2};
use serde_json::{Value, json};

use super::{DirectedCurve, SurfaceTargets};
use crate::{
    Operation,
    engine::spec::{OpKind, targets},
};

pub(super) fn geometry(
    kind: OpKind,
    operation: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    let picks = operation
        .targets
        .as_ref()
        .ok_or("Missing guide selections.")?;
    let transform = crate::plan::setup_transform(surface.setup)?;
    if kind == targets::SLOT
        && let Some(slot) = channel::picked(operation, surface, &transform)?
    {
        return Ok(slot);
    }
    if kind == targets::SLOT
        && let Some(slots) = fins::from_floor(operation, surface, &transform)
    {
        return combine_regions(slots?);
    }
    // A slot picked by the top edges of its two walls, as two open chains.
    if kind == targets::SLOT
        && let [first, second] = picks.chains.as_slice()
    {
        let rims = [first, second].map(|chain| {
            surface
                .part
                .resolve_curve(chain)
                .map(|curve| curve.in_frame(&transform))
        });
        if let [Ok(near), Ok(far)] = &rims
            && !near.closed
            && !far.closed
            && let Some(floor) = wall_floor(surface, [first, second], &transform)
            && let Some(slot) = slot::between_rims(operation, [near, far], floor, surface.setup)?
        {
            return Ok(slot);
        }
    }
    // An open slot picked as one open chain round its rim, as Fusion's Slot
    // takes one: its first and last straight runs are the opposing walls.
    if kind == targets::SLOT
        && let [chain] = picks.chains.as_slice()
        && let Ok(rim) = surface
            .part
            .resolve_curve(chain)
            .map(|curve| curve.in_frame(&transform))
        && !rim.closed
        && let Some([near, far]) = slot::opposing_runs(&rim)
        && let Some(floor) = wall_floor(surface, [chain, chain], &transform)
        && let Some(slot) = slot::between_rims(operation, [&near, &far], floor, surface.setup)?
    {
        return Ok(slot);
    }
    let mut regions = Vec::new();
    for chain in &picks.chains {
        let curve = surface.part.resolve_curve(chain)?;
        let guide = curve.in_frame(&transform);
        let profile = guide.planar_profile()?;
        let z = guide.points[0][2];
        let ids = chain
            .edges
            .iter()
            .map(|id| id.trim_start_matches("edge-").to_owned())
            .collect::<Vec<_>>();
        match kind {
            OpKind::OutsideProfile => {
                let wall = wall_band(&profile, guide.closed, z, &ids, templates, surface)?;
                // Wall face picks can resolve an upper rim as a guide when
                // the section has no coincident STEP edge at its lower limit.
                let floor = if picks.faces.is_empty() && picks.features.is_empty() {
                    z
                } else {
                    wall.as_ref()
                        .and_then(|w| w.band["floor_z"].as_f64())
                        .unwrap_or(z)
                };
                let profile = profile::bulges(surface.part, chain, &guide.points, &transform)?;
                let mut placement = chain.clone();
                if chain.flip_side {
                    placement.side = chain.side.map(crate::ChainSide::opposite);
                }
                let profile = placement::offset(&placement, profile)?;
                let mut region = json!({"guide_profile":profile, "closed":guide.closed,
                    "guide_edges":chain.edges, "flip_side":chain.flip_side,
                    "guide_side":wall.as_ref().map(|w| &w.band["side"]), "floor_z":floor, "contour_z":floor});
                // Extra travel belongs to these directed ends. It is not
                // part of the STEP guide used to offset or place bridges.
                if chain.has_extensions() {
                    region["guide_extensions"] =
                        json!([chain.start_extension, chain.end_extension]);
                }
                // The chain's own side outranks the operation's and the wall's.
                if let Some(side) = chain.side {
                    region["chain_side"] = json!(side.as_str());
                }
                if !chain.has_extensions()
                    && chain.offset == 0.0
                    && let Some(top) = local_wall_top(surface, chain, &guide, &transform)
                {
                    region["local_wall_top_z"] = json!(top);
                }
                // The section only qualifies the physical wall. A changed
                // side, moved guide or extension keeps the side hint and
                // becomes a profile at the selected level.
                let wall = wall.filter(|_| !chain.has_placement() && !chain.has_extensions());
                if let Some(wall) = wall
                    && crate::spec::params::SIDE
                        .get(&operation.overrides)
                        .is_none_or(Value::is_null)
                {
                    let mut band = wall.band;
                    if !wall.complete_profile {
                        band[targets::WALL_PROFILE_FIELD] = region["guide_profile"].clone();
                    }
                    region["target_faces"] = band["faces"].clone();
                    region["top_z"] = band["top_z"].clone();
                    region["wall_bands"] = Value::Array(vec![band]);
                    region.as_object_mut().unwrap().extend(wall.limits);
                }
                regions.push(region);
            }
            OpKind::Slot => {
                if let Some(slot) = slot::authored(operation, &guide, surface.setup)? {
                    if regions.contains(&slot) {
                        return Err("Two guides select the same authored slot.".into());
                    }
                    regions.push(slot);
                    continue;
                }
                let mut matching = templates
                    .iter()
                    .filter(|t| t["kind"] == kind && t.get("refusal").is_none())
                    .filter_map(|t| match_slot(t, &profile, guide.closed, z, &ids, surface));
                let slot = matching.next().or_else(|| {
                    if !guide.closed {
                        return None;
                    }
                    capsule::from_floor(&ids, surface)
                        .map(|slot| slot.geometry)
                        .or_else(|| capsule::from_rim(&ids, &profile, z, surface))
                });
                // A slot through the side of the part, from its floor outline.
                let slot = match slot {
                    Some(slot) => Some(slot),
                    None => slot::open_floor(operation, &guide, surface.setup)?,
                };
                let slot = slot.ok_or(
                    "Pick a complete straight-slot outline, or choose Centerline or Paired rims for a guided slot."
                )?;
                if matching.next().is_some() || regions.contains(&slot) {
                    return Err("The selected guides do not identify distinct slots.".into());
                }
                regions.push(slot);
            }
            _ => {
                return Err(format!(
                    "This operation does not accept guide chains: {kind}."
                ));
            }
        }
    }
    combine_regions(regions)
}

/// Find a level upper rim across the selected run on one vertical planar face.
/// The selected edge can carry an explicit cutter side without opting in to
/// the wall-band finishing strategy.
fn local_wall_top(
    surface: &SurfaceTargets<'_>,
    chain: &crate::GeometryChain,
    guide: &DirectedCurve,
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Option<f64> {
    const EPS: f64 = 0.002;
    let [edge] = chain.edges.as_slice() else {
        return None;
    };
    if guide.closed {
        return None;
    }
    let side = chain.side?;
    let side = if chain.flip_side {
        side.opposite()
    } else {
        side
    };
    let first = Point3::from_array(*guide.points.first()?);
    let last = Point3::from_array(*guide.points.last()?);
    let run = last.truncate() - first.truncate();
    if run.length() <= EPS {
        return None;
    }
    let along = run.normalize();
    let outward = match side {
        crate::ChainSide::Inside => along.perp(),
        crate::ChainSide::Outside => -along.perp(),
        crate::ChainSide::On => return None,
    };
    let across = |p: Point3| (p.truncate() - first.truncate()).dot(outward);
    if guide
        .points
        .iter()
        .any(|&p| across(Point3::from_array(p)).abs() > EPS)
    {
        return None;
    }
    let edge = edge.strip_prefix("edge-")?.parse::<usize>().ok()?;
    let owners = surface.part.mesh["edge_face_ids"].get(edge)?.as_array()?;
    let origin = Point3::from_array(transform([0.; 3]));
    let mut candidates = owners.iter().filter_map(|id| {
        let id = id.as_u64()? as usize;
        let face = surface.part.analysis["faces"].get(id)?;
        if face["kind"] != "plane" {
            return None;
        }
        let normal = Point3::from_array(transform(
            serde_json::from_value(face["direction"].clone()).ok()?,
        )) - origin;
        if normal.truncate().dot(outward) < 0.999999 || normal.z.abs() > 1e-6 {
            return None;
        }
        let wires = surface.part.face_chains(id).ok()?;
        let [wire] = wires.as_slice() else {
            return None;
        };
        let wire = surface.part.resolve_curve(wire).ok()?.in_frame(transform);
        let top = wire.points.iter().map(|p| p[2]).reduce(f64::max)?;
        if top <= first.z + EPS || wire.points.iter().any(|p| p[2] < first.z - EPS) {
            return None;
        }
        // A rim covering both ends establishes the full run's height.
        wire.points
            .iter()
            .zip(wire.points.iter().cycle().skip(1))
            .any(|(&a, &b)| {
                let [a, b] = [a, b].map(Point3::from_array);
                let [lo, hi] = [a, b].map(|p| (p.truncate() - first.truncate()).dot(along));
                (a.z - top).abs() <= EPS
                    && (b.z - top).abs() <= EPS
                    && lo.min(hi) <= EPS
                    && lo.max(hi) >= run.length() - EPS
            })
            .then_some(top)
    });
    let top = candidates.next()?;
    candidates.next().is_none().then_some(top)
}

pub(super) fn combine_regions(mut regions: Vec<Value>) -> Result<Value, String> {
    if regions.len() == 1 {
        return Ok(regions.remove(0));
    }
    let min = |key: &str| {
        regions
            .iter()
            .filter_map(|r| r[key].as_f64())
            .reduce(f64::min)
    };
    let top = regions
        .iter()
        .filter_map(|r| r["top_z"].as_f64())
        .reduce(f64::max);
    Ok(
        json!({"floor_z":min("floor_z"),"top_z":top,"width":min("width"),"max_tool_diameter":min("max_tool_diameter"),"regions":regions}),
    )
}

/// Use the same floor proof to set the heights of any corresponding
/// recognized slot. The template keeps its feature identity and cut shape.
pub(crate) fn bound_slot_rims(templates: &mut [Value], surface: &SurfaceTargets<'_>) {
    for slot in templates.iter_mut().filter(|slot| {
        slot["kind"] == OpKind::Slot && slot["bottom"] == "blind" && slot.get("refusal").is_none()
    }) {
        if let Some(measured) = measure_slot_template(slot, surface) {
            for key in ["floor_z", "rim_z", "top_z", "target_faces"] {
                slot[key] = measured[key].clone();
            }
        }
    }
}

fn measure_slot_template(slot: &Value, surface: &SurfaceTargets<'_>) -> Option<Value> {
    let floors = super::feature_chains::slot_floors(slot, surface).ok()?;
    let [floor] = floors.as_slice() else {
        return None;
    };
    let wires = surface.part.face_chains(*floor as usize).ok()?;
    let [wire] = wires.as_slice() else {
        return None;
    };
    let ids = wire
        .edges
        .iter()
        .map(|id| id.trim_start_matches("edge-").to_owned())
        .collect::<Vec<_>>();
    let measured = capsule::from_floor(&ids, surface)?.geometry;
    let ends_match = if slot["ends"].is_null() {
        measured["ends"] == json!(["round", "round"])
    } else {
        measured["ends"] == slot["ends"]
    };
    if !ends_match || measured["target_faces"] != json!([floor]) {
        return None;
    }
    let endpoints = |geometry: &Value| {
        ["a", "b"].map(|key| {
            serde_json::from_value::<[f64; 2]>(geometry[key].clone()).map(Point2::from_array)
        })
    };
    let ([Ok(a), Ok(b)], [Ok(p), Ok(q)]) = (endpoints(slot), endpoints(&measured)) else {
        return None;
    };
    // Recognized capsules publish to a 0.01 mm grid.
    const GRID: f64 = 0.01;
    ((slot["width"].as_f64()? - measured["width"].as_f64()?).abs() <= GRID
        && ((a.distance(p) <= GRID && b.distance(q) <= GRID)
            || (a.distance(q) <= GRID && b.distance(p) <= GRID)))
        .then_some(measured)
}

/// A through-slot has no floor face to own its perimeter. Match the
/// actual B-rep rim to the qualified round-ended slot and its wall identities.
pub(super) fn capsule_rim(
    slot: &Value,
    surface: &SurfaceTargets<'_>,
    z: f64,
) -> Result<crate::GeometryChain, String> {
    capsule::recognized_rim(slot, surface, z).map(|(chain, _)| chain)
}

fn match_slot(
    slot: &Value,
    profile: &[[f64; 3]],
    closed: bool,
    z: f64,
    ids: &[String],
    surface: &SurfaceTargets<'_>,
) -> Option<Value> {
    if ![
        &slot["floor_z"],
        slot.get("rim_z").unwrap_or(&slot["top_z"]),
    ]
    .iter()
    .any(|v| v.as_f64().is_some_and(|h| (h - z).abs() < 0.001))
    {
        return None;
    }
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    let endpoint = |key: &str| {
        serde_json::from_value::<[f64; 2]>(slot[key].clone())
            .ok()
            .map(Point2::from_array)
    };
    let (a, b) = (endpoint("a")?, endpoint("b")?);
    if !closed {
        let start = xy(&profile[0]);
        let end = xy(profile.last().unwrap());
        let line = chipwise_geom::plane2d::Seg2::Line { from: a, to: b };
        return (((start.distance(a) < 0.001 && end.distance(b) < 0.001)
            || (start.distance(b) < 0.001 && end.distance(a) < 0.001))
            && profile
                .iter()
                .all(|p| line.closest_point(xy(p)).distance(xy(p)) < 0.001))
        .then(|| slot.clone());
    }
    let matches = |rim: &crate::GeometryChain| {
        rim.edges.len() == ids.len()
            && rim.edges.iter().all(|edge| {
                ids.iter()
                    .any(|id| edge.strip_prefix("edge-") == Some(id.as_str()))
            })
    };
    if super::feature_chains::slot_floors(slot, surface).is_ok_and(|floors| {
        floors.into_iter().any(|floor| {
            surface
                .part
                .face_chains(floor as usize)
                .is_ok_and(|rings| rings.iter().any(matches))
        })
    }) {
        return Some(slot.clone());
    }
    let (rim, measured) = capsule::recognized_rim(slot, surface, z).ok()?;
    matches(&rim).then_some(measured)
}

/// The toolpath's tangential extension past each open end, in mm.
pub(super) fn tangential_extension(operation: &Operation) -> Result<f64, String> {
    let key = crate::spec::params::TANGENTIAL_EXTENSION;
    match operation.overrides.get(key.key()) {
        None => Ok(0.0),
        value => key
            .decode(value)
            .filter(|mm| *mm >= 0.0)
            .ok_or_else(|| "The tangential extension must be zero or more.".into()),
    }
}

/// Lowest point on the faces either side of the picked rim edges.
fn wall_floor(
    surface: &SurfaceTargets<'_>,
    chains: [&crate::GeometryChain; 2],
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Option<f64> {
    let mesh = &surface.part.mesh;
    let owners = mesh["edge_face_ids"].as_array()?;
    let positions = mesh["positions"].as_array()?;
    let indices = mesh["indices"].as_array()?;
    let ranges = mesh["faces"].as_array()?;
    let mut lowest = f64::INFINITY;
    for id in chains.iter().flat_map(|chain| &chain.edges) {
        let edge: usize = id.trim_start_matches("edge-").parse().ok()?;
        for face in owners.get(edge)?.as_array()? {
            let range = ranges.get(usize::try_from(face.as_u64()?).ok()?)?;
            let (start, count) = (range[0].as_u64()? as usize, range[1].as_u64()? as usize);
            for index in indices.iter().skip(start * 3).take(count * 3) {
                let at = index.as_u64()? as usize * 3;
                let point = std::array::from_fn(|i| {
                    positions
                        .get(at + i)
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::NAN)
                });
                lowest = lowest.min(transform(point)[2]);
            }
        }
    }
    lowest.is_finite().then_some(lowest)
}

#[derive(PartialEq)]
pub(super) struct MatchedWall {
    band: Value,
    // Only a complete open section can supply its original ordered arcs.
    complete_profile: bool,
    // A selected island still has to fit inside its parent pocket.
    limits: serde_json::Map<String, Value>,
}

pub(super) fn wall_band(
    profile: &[[f64; 3]],
    closed: bool,
    z: f64,
    ids: &[String],
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Option<MatchedWall>, String> {
    let Some(owners) = surface.part.mesh["edge_face_ids"].as_array() else {
        return Ok(None);
    };
    let tol = 0.002
        + surface.part.mesh["deflection_mm"]
            .as_f64()
            .unwrap_or_default();
    let mut result = None;
    for template in templates
        .iter()
        .filter(|t| t.get("refusal").is_none() && t["kind"] == targets::OUTSIDE_PROFILE)
    {
        for band in template["wall_bands"].as_array().into_iter().flatten() {
            let Some(faces) = band["faces"].as_array() else {
                continue;
            };
            if !ids.iter().all(|id| {
                id.parse::<usize>()
                    .ok()
                    .and_then(|i| owners.get(i))
                    .and_then(Value::as_array)
                    .is_some_and(|fs| fs.iter().any(|f| faces.contains(f)))
            }) {
                continue;
            }
            let (Some(floor), Some(top)) = (band["floor_z"].as_f64(), band["top_z"].as_f64())
            else {
                continue;
            };
            if z < floor - tol || z > top + tol {
                continue;
            }
            let verts: Vec<[f64; 3]> =
                serde_json::from_value(band[targets::WALL_PROFILE_FIELD].clone())
                    .map_err(|e| format!("Wall geometry: {e}"))?;
            let ring = Contour2::from_bulges(&verts, band["closed"] == true, 1e-6)
                .map_err(|e| e.to_string())?;
            let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
            if !profile
                .iter()
                .all(|p| ring.closest_point(xy(p)).distance(xy(p)) <= tol)
            {
                continue;
            }
            let dir = xy(&profile[1]) - xy(&profile[0]);
            let start = xy(&profile[0]) + 0.5 * dir;
            let seg = ring
                .segments()
                .iter()
                .min_by(|a, b| {
                    a.closest_point(start)
                        .distance(start)
                        .total_cmp(&b.closest_point(start).distance(start))
                })
                .unwrap();
            let tangent = match *seg {
                chipwise_geom::plane2d::Seg2::Line { from, to } => to - from,
                chipwise_geom::plane2d::Seg2::Arc { center, ccw, .. } => {
                    let tangent = (seg.closest_point(start) - center).perp();
                    if ccw { tangent } else { -tangent }
                }
            };
            let same = tangent.dot(dir) > 0.;
            let mut selected = band.clone();
            selected["closed"] = json!(closed);
            if !closed {
                // Imported wall sections consistently keep material on their left.
                selected["side"] = json!(if same { "outside" } else { "inside" });
            }
            let selected_faces = faces
                .iter()
                .filter(|face| {
                    ids.iter().any(|id| {
                        id.parse::<usize>()
                            .ok()
                            .and_then(|i| owners.get(i))
                            .and_then(Value::as_array)
                            .is_some_and(|fs| fs.contains(face))
                    })
                })
                .collect::<Vec<_>>();
            selected["faces"] = json!(selected_faces);
            let mut complete_profile = false;
            if selected_faces.len() == faces.len() && closed == ring.is_closed() && !closed {
                let first = xy(&profile[0]);
                let last = xy(profile.last().unwrap());
                let a = ring.point_at(0.);
                let b = ring.point_at(ring.length());
                let direct = first.distance(a) <= tol && last.distance(b) <= tol;
                let reverse = first.distance(b) <= tol && last.distance(a) <= tol;
                if direct || reverse {
                    selected[targets::WALL_PROFILE_FIELD] = if direct {
                        band[targets::WALL_PROFILE_FIELD].clone()
                    } else {
                        json!(ring.reversed().to_bulges())
                    };
                    complete_profile = true;
                }
            }
            let selected = MatchedWall {
                band: selected,
                complete_profile,
                limits: ["max_tool_diameter", "island_pocket", "pocket_tool_diameter"]
                    .into_iter()
                    .filter_map(|key| Some((key.to_owned(), template.get(key)?.clone())))
                    .collect(),
            };
            if result.as_ref().is_some_and(|v| v != &selected) {
                return Err(
                    "This edge matches multiple wall bands. Select the wall explicitly.".into(),
                );
            }
            result = Some(selected);
        }
    }
    Ok(result)
}
