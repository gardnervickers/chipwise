//! Resolve each authored guide independently. Side, depth, and width come from
//! the selected geometry or an explicit contour setting.
mod capsule;
mod fins;
mod placement;
mod profile;
mod slot;
use chipwise_geom::{Point2, plane2d::Contour2};
use serde_json::{Value, json};

use super::{DirectedCurve, SurfaceTargets, select_chamfer};
use crate::{
    Operation, OperationTargets,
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
        && let Some(slots) = fins::from_floor(operation, surface, &transform)
    {
        return combine_regions(slots?);
    }
    // A slot picked by the top edges of its two walls, as two open chains.
    if kind == targets::SLOT
        && let [first, second] = picks.chains.as_slice()
    {
        let rims = [first, second]
            .map(|chain| surface.part.resolve_curve(chain).map(|curve| curve.in_frame(&transform)));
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
        && let Ok(rim) = surface.part.resolve_curve(chain).map(|curve| curve.in_frame(&transform))
        && !rim.closed
        && let Some([near, far]) = slot::opposing_runs(&rim)
        && let Some(floor) = wall_floor(surface, [chain, chain], &transform)
        && let Some(slot) = slot::between_rims(operation, [&near, &far], floor, surface.setup)?
    {
        return Ok(slot);
    }
    let mut regions = Vec::new();
    let mut chamfer_guides = Vec::new();
    for (group, chain) in picks.chains.iter().enumerate() {
        let mut curve = surface.part.resolve_curve(chain)?;
        if kind == targets::TRACE {
            // The toolpath's tangential extension runs past both ends of an
            // open chain that sets no extension of its own.
            let extension = tangential_extension(operation)?;
            if !chain.closed && !chain.has_extensions() && extension > 0.0 {
                let mut extended = chain.clone();
                extended.start_extension = extension;
                extended.end_extension = extension;
                extended.extend_ends(&mut curve.points)?;
            } else {
                chain.extend_ends(&mut curve.points)?;
            }
            regions.push(json!({"edges":chain.edges,"model_points":curve.points}));
            continue;
        }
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
                // A profile along a rim needs a depth from the wall or the
                // authored floor. A lone open edge has no inherent inside.
                let band = wall_band(&profile, guide.closed, z, &ids, templates, surface)?;
                let floor = band
                    .as_ref()
                    .and_then(|b| b["floor_z"].as_f64())
                    .unwrap_or(z);
                let profile = profile::bulges(surface.part, chain, &guide.points, &transform)?;
                let profile = placement::offset(chain, profile)?;
                let mut region = json!({"guide_profile":profile, "closed":guide.closed,
                    "guide_side":band.as_ref().map(|b| &b["side"]), "floor_z":floor});
                // The chain's own side outranks the operation's and the wall's.
                if let Some(side) = chain.side {
                    region["chain_side"] = json!(side.as_str());
                }
                regions.push(region);
            }
            OpKind::WallFinish => {
                let mut band = wall_band(&profile, guide.closed, z, &ids, templates, surface)?
                    .ok_or("This guide does not follow one qualified wall band. Pick a wall with a resolved side and depth.")?;
                // Reuse qualified section arcs and their material-side ordering
                // when the guide covers the entire wall band.
                if band.get("complete_profile").is_none() {
                    band[targets::WALL_PROFILE_FIELD] = json!(profile::bulges(
                        surface.part,
                        chain,
                        &guide.points,
                        &transform
                    )?);
                }
                band.as_object_mut().unwrap().remove("complete_profile");
                regions.push(json!({"wall_bands":[band],"target_faces":band["faces"],"floor_z":band["floor_z"],"top_z":band["top_z"],"wall_mesh_reserve_mm":band["wall_mesh_reserve_mm"],"max_tool_diameter":band["max_tool_diameter"]}));
            }
            OpKind::EdgeChamfer => {
                chamfer_guides.push(
                    guide
                        .points
                        .into_iter()
                        .map(|[x, y, _]| [x, y])
                        .collect::<Vec<_>>(),
                );
                for id in ids {
                    let matching = templates.iter().filter(|t| {
                        t["kind"] == kind
                            && t.get("refusal").is_none()
                            && ["edge_ids", "upper_edge_ids"].iter().any(|key| {
                                t[*key]
                                    .as_array()
                                    .is_some_and(|a| a.iter().any(|v| v == &id))
                            })
                    });
                    // Chamfers follow top outside edges, hole rims and
                    // modelled chamfers; an edge number means nothing here.
                    let template = matching.into_iter().next().ok_or(
                        "Not a chamfer edge in this setup: only top outside edges, hole rims and modelled chamfers.",
                    )?;
                    let mut region = select_chamfer(
                        template,
                        &OperationTargets {
                            edges: vec![id],
                            ..Default::default()
                        },
                    );
                    region["guide_group"] = json!(group);
                    regions.push(region);
                }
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
                    .filter(|t| slot_matches(t, &profile, guide.closed, z, &ids, surface));
                let slot = matching.next().cloned().or_else(|| {
                    if !guide.closed {
                        return None;
                    }
                    capsule::from_floor(&ids, z, surface)
                        .or_else(|| capsule::from_rim(&ids, &profile, z, surface))
                });
                // A slot through the side of the part, from its floor outline.
                let slot = match slot {
                    Some(slot) => Some(slot),
                    None => slot::open_floor(operation, &guide, surface.setup)?,
                };
                let slot = slot.ok_or(
                    "Pick a complete straight-slot outline, or pick a straight centerline and specify its width and end shapes."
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
    if kind == targets::TRACE {
        // The lowest point traced, for the tool's reach from the stock top.
        let lowest = regions
            .iter()
            .flat_map(|region| region["model_points"].as_array().into_iter().flatten())
            .filter_map(|point| serde_json::from_value::<[f64; 3]>(point.clone()).ok())
            .map(|point| transform(point)[2])
            .reduce(f64::min);
        return Ok(json!({"trace_chains":regions, "reach_floor_z":lowest}));
    }
    if kind == targets::EDGE_CHAMFER {
        let mut result = if regions.len() == 1 {
            regions.remove(0)
        } else {
            json!({"regions":regions})
        };
        result["chamfer_guides"] = json!(chamfer_guides);
        return Ok(result);
    }
    if kind == targets::OUTSIDE_PROFILE
        && regions
            .windows(2)
            .any(|w| w[0]["floor_z"] != w[1]["floor_z"])
        && !operation
            .overrides
            .contains_key(crate::spec::params::FLOOR_Z.key())
        && crate::spec::heights::resolve_for(kind, &operation.overrides, surface.setup)?
            .and_then(|h| h.at(crate::spec::heights::Slot::Bottom))
            .is_none()
    {
        return Err("These profile chains have different nominal floors. Set a common floor or use separate operations.".into());
    }
    combine_regions(regions)
}

fn combine_regions(mut regions: Vec<Value>) -> Result<Value, String> {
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

/// A through-slot has no floor face to own its perimeter. Match the
/// actual B-rep rim to the qualified round-ended slot and its wall identities.
pub(super) fn capsule_rim(
    slot: &Value,
    surface: &SurfaceTargets<'_>,
    z: f64,
) -> Result<crate::GeometryChain, String> {
    if slot["ends"]
        .as_array()
        .is_some_and(|ends| ends.iter().any(|v| v != "round"))
    {
        return Err("This slot has no full round-ended perimeter.".into());
    }
    let endpoint = |key: &str| {
        serde_json::from_value::<[f64; 2]>(slot[key].clone())
            .map(Point2::from_array)
            .map_err(|_| "Missing slot centerline endpoint.")
    };
    let (a, b) = (endpoint("a")?, endpoint("b")?);
    let radius = slot["width"]
        .as_f64()
        .filter(|v| *v > 0.0)
        .ok_or("Missing slot width.")?
        * 0.5;
    let line = chipwise_geom::plane2d::Seg2::Line { from: a, to: b };
    let transform = crate::plan::setup_transform(surface.setup)?;
    let tolerance = surface.part.mesh["deflection_mm"].as_f64().unwrap_or(0.04) + 0.002;
    let on_wall = |p: Point2| (line.closest_point(p).distance(p) - radius).abs() <= tolerance;
    let incidence = surface
        .edges
        .get_or_init(|| surface.part.edge_faces())
        .as_ref()
        .map_err(Clone::clone)?;
    let features = slot["features"]
        .as_array()
        .ok_or("Slot has no recognized feature identity.")?;
    let wall_ids: std::collections::BTreeSet<_> = surface.part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| features.contains(&feature["id"]))
        .flat_map(|f| f["faces"].as_array().into_iter().flatten())
        .filter_map(Value::as_u64)
        .collect();
    let axis: [f64; 3] = serde_json::from_value(surface.setup["rotation"][2].clone())
        .map_err(|_| "Missing slot setup axis.")?;
    let mut sweeps = [0.0_f64; 2];
    let mut identified = false;
    let mut ids = Vec::new();
    for (i, owners) in incidence.iter().enumerate() {
        if owners.is_empty() {
            continue;
        }
        let flat: Vec<f64> = serde_json::from_value(surface.part.mesh["edges"][i].clone())
            .map_err(|e| e.to_string())?;
        let (samples, extra) = flat.as_chunks::<3>();
        if !extra.is_empty() || samples.len() < 2 {
            continue;
        }
        let pts: Vec<_> = samples.iter().copied().map(&transform).collect();
        if pts.iter().any(|p| (p[2] - z).abs() > 0.002) {
            continue;
        }
        let pts: Vec<_> = pts.iter().map(|p| Point2::new(p[0], p[1])).collect();
        if !pts.iter().copied().all(on_wall) {
            continue;
        }
        if let Some(circle) = surface.part.mesh["chamfer_edges"][i]
            .get("circle")
            .filter(|c| c.is_object())
        {
            // The display polyline can decimate a true semicircle to a handful
            // of chords. Test its native center, axis and sweep, not chord midpoints.
            let center = serde_json::from_value::<[f64; 3]>(circle["center"].clone())
                .map_err(|_| "Invalid slot end arc center.")?;
            let normal = serde_json::from_value::<[f64; 3]>(circle["axis"].clone())
                .map_err(|_| "Invalid slot end arc axis.")?;
            let [x, y, cz] = transform(center);
            let Some(cap) = [a, b]
                .iter()
                .position(|c| c.distance(Point2::new(x, y)) <= 0.002)
            else {
                continue;
            };
            if (cz - z).abs() > 0.002
                || axis
                    .into_iter()
                    .zip(normal)
                    .map(|(x, y)| x * y)
                    .sum::<f64>()
                    .abs()
                    < 0.999_999
            {
                continue;
            }
            sweeps[cap] += circle["sweep"]
                .as_f64()
                .ok_or("Invalid slot end arc sweep.")?
                .abs();
        } else if !pts.windows(2).all(|w| on_wall((w[0] + w[1]) * 0.5)) {
            continue;
        }
        ids.push(format!("edge-{i}"));
        identified |= owners
            .iter()
            .any(|&owner| wall_ids.contains(&(owner as u64)));
    }
    if !identified {
        return Err("No slot rim adjoins its recognized walls at the selected level.".into());
    }
    let chain = surface.part.geometry_chain(&ids, false)?;
    if !chain.closed {
        return Err("The slot mouth is not a complete closed STEP loop.".into());
    }
    if sweeps
        .iter()
        .any(|sweep| (sweep - std::f64::consts::PI).abs() * radius > tolerance)
    {
        return Err(
            "The STEP rim does not contain both complete round ends of the recognized slot.".into(),
        );
    }
    Ok(chain)
}

fn slot_matches(
    slot: &Value,
    profile: &[[f64; 3]],
    closed: bool,
    z: f64,
    ids: &[String],
    surface: &SurfaceTargets<'_>,
) -> bool {
    if ![
        &slot["floor_z"],
        slot.get("rim_z").unwrap_or(&slot["top_z"]),
    ]
    .iter()
    .any(|v| v.as_f64().is_some_and(|h| (h - z).abs() < 0.001))
    {
        return false;
    }
    let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
    let endpoint = |key: &str| {
        serde_json::from_value::<[f64; 2]>(slot[key].clone())
            .ok()
            .map(Point2::from_array)
    };
    let (Some(a), Some(b)) = (endpoint("a"), endpoint("b")) else {
        return false;
    };
    if !closed {
        let start = xy(&profile[0]);
        let end = xy(profile.last().unwrap());
        let line = chipwise_geom::plane2d::Seg2::Line { from: a, to: b };
        return ((start.distance(a) < 0.001 && end.distance(b) < 0.001)
            || (start.distance(b) < 0.001 && end.distance(a) < 0.001))
            && profile
                .iter()
                .all(|p| line.closest_point(xy(p)).distance(xy(p)) < 0.001);
    }
    let floor_match = super::feature_chains::slot_floors(slot, surface).is_ok_and(|floors| {
        floors.into_iter().any(|floor| {
            surface.part.face_chains(floor as usize).is_ok_and(|rings| {
                // Each selected guide must be one entire physical floor wire.
                rings.iter().any(|rim| {
                    rim.edges.len() == ids.len()
                        && rim.edges.iter().all(|e| {
                            ids.iter()
                                .any(|id| e.strip_prefix("edge-") == Some(id.as_str()))
                        })
                })
            })
        })
    });
    floor_match
        || capsule_rim(slot, surface, z).is_ok_and(|rim| {
            rim.edges.len() == ids.len()
                && rim.edges.iter().all(|edge| {
                    ids.iter()
                        .any(|id| edge.strip_prefix("edge-") == Some(id.as_str()))
                })
        })
}

/// The lowest point, in the setup frame, of the faces either side of the
/// picked edges: the floor their walls run down to.
/// The toolpath's tangential extension past each open end, in mm.
fn tangential_extension(operation: &Operation) -> Result<f64, String> {
    let key = crate::spec::params::TANGENTIAL_EXTENSION;
    match operation.overrides.get(key.key()) {
        None => Ok(0.0),
        value => key
            .decode(value)
            .filter(|mm| *mm >= 0.0)
            .ok_or_else(|| "The tangential extension must be zero or more.".into()),
    }
}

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
                let point = std::array::from_fn(|i| positions.get(at + i).and_then(Value::as_f64).unwrap_or(f64::NAN));
                lowest = lowest.min(transform(point)[2]);
            }
        }
    }
    lowest.is_finite().then_some(lowest)
}

pub(super) fn wall_band(
    profile: &[[f64; 3]],
    closed: bool,
    z: f64,
    ids: &[String],
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Option<Value>, String> {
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
        .filter(|t| t.get("refusal").is_none() && t["kind"] == targets::WALL_FINISH)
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
            selected[targets::WALL_PROFILE_FIELD] = json!(profile);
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
            selected["wall_mesh_reserve_mm"] = template["wall_mesh_reserve_mm"].clone();
            selected["max_tool_diameter"] = template["max_tool_diameter"].clone();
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
                    selected["complete_profile"] = json!(true);
                }
            }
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
