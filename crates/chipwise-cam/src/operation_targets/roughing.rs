//! Setup-local machining regions for selected pockets and bores.

use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, OnceLock},
};

use chipwise_geom::{BooleanOp, OffsetOptions, Point2, Region2, Seg2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{OperationTargets, spec::targets};

use super::{SurfaceTargets, selected_triangles};

mod bores;

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct PickedBore {
    pub(crate) centre: Point2,
    pub(crate) radius: f64,
    pub(crate) floor: f64,
    pub(crate) through: bool,
    pub(crate) faces: Vec<u64>,
    // Published with the operation's resolved targets; the cutting levels use
    // the independently qualified analytic radius and floor above.
    #[serde(skip)]
    mouth_chain: Option<Result<crate::GeometryChain, String>>,
}

/// The narrowest picked bore, in mm.
pub fn min_bore_diameter(geometry: &Value) -> Option<f64> {
    geometry["roughing_bores"]
        .as_array()?
        .iter()
        .filter_map(|bore| bore["radius"].as_f64().map(|radius| 2.0 * radius))
        .reduce(f64::min)
}

/// The span, in mm, of each separate patch of a finishing floor. A floor
/// level can hold a wide shelf and a narrow pocket at the same height.
pub(crate) fn floor_patch_spans(floor: &Value) -> Vec<f64> {
    floor["flat_levels"]
        .get(0)
        .map_or_else(Vec::new, level_patch_spans)
}

/// The span, in mm, of each separate patch of one flat level.
pub(crate) fn level_patch_spans(level: &Value) -> Vec<f64> {
    let Ok(triangles) = serde_json::from_value::<Vec<[[f64; 3]; 3]>>(level["triangles"].clone())
    else {
        return Vec::new();
    };
    let footprint: Vec<_> = triangles
        .iter()
        .map(|triangle| triangle.map(|[x, y, _]| Point2::new(x, y)))
        .collect();
    let Ok(region) = Region2::union_triangles(
        &footprint,
        OffsetOptions {
            tolerance_mm: 0.005,
        },
    ) else {
        return Vec::new();
    };
    region
        .components()
        .iter()
        .map(|component| {
            let bounds = component.outer.bounds();
            let size = bounds.max - bounds.min;
            size.x.min(size.y) - 0.06
        })
        .filter(|span| span.is_finite() && *span > 0.0)
        .collect()
}

/// The largest tool diameter from `smallest` to `largest` with which
/// Adaptive Wavefront clears a floor rest region wherever a `finisher`
/// diameter floor tool then cuts. A wide floor can pinch to a neck between
/// a boss and a wall: a tool with too little room there leaves the neck
/// standing at full height in the finisher's way. `None` when `largest`
/// already clears it, or when `smallest` cannot.
pub(crate) fn neck_tool_limit(
    rest: &Value,
    allowance: f64,
    finisher: f64,
    smallest: f64,
    largest: f64,
) -> Option<f64> {
    // A pure function of its inputs that offsets the region a dozen times,
    // asked again on every replan: earlier answers are kept.
    const REMEMBERED: usize = 1024;
    static LIMITS: OnceLock<Mutex<HashMap<[u8; 32], Option<f64>>>> = OnceLock::new();
    let key = serde_json::to_vec(&(
        &rest["roughing_region"],
        allowance,
        finisher,
        smallest,
        largest,
    ))
    .map(|bytes| <[u8; 32]>::from(Sha256::digest(&bytes)))
    .ok();
    let limits = LIMITS.get_or_init(Mutex::default);
    if let Some(key) = key
        && let Some(limit) = limits.lock().ok().and_then(|l| l.get(&key).copied())
    {
        return limit;
    }
    let limit = neck_tool_limit_uncached(rest, allowance, finisher, smallest, largest);
    if let Some(key) = key
        && let Ok(mut limits) = limits.lock()
    {
        if limits.len() >= REMEMBERED {
            limits.clear();
        }
        limits.insert(key, limit);
    }
    limit
}

fn neck_tool_limit_uncached(
    rest: &Value,
    allowance: f64,
    finisher: f64,
    smallest: f64,
    largest: f64,
) -> Option<f64> {
    // A strip under 1.5 mm wide is the wall allowance or the crescent the
    // minimum clearing width leaves in a square corner.
    const SLIVER_MM: f64 = 0.75;
    const STEPS: usize = 6;
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let region: Region2 = serde_json::from_value(rest["roughing_region"].clone()).ok()?;
    let grow = |region: &Region2, delta: f64| Some(region.offset(delta, options).ok()?.region);
    let swept = grow(&grow(&region, -0.5 * finisher)?, 0.5 * finisher)?;
    // The planner's rule: the tool centre keeps the allowance from every
    // wall and stays out of strips narrower than its minimum clearing width.
    let leaves_stock = |diameter: f64| {
        let radius = 0.5 * diameter;
        let half_width = 0.5 * crate::spec::adaptive::min_clearing_width(radius);
        let centres = grow(&region, -(radius + allowance))?;
        let entered = grow(&grow(&centres, -half_width)?, half_width)?;
        // Nor does it enter a piece with no room for its round helix. The
        // kernel can sometimes loop into one on a racetrack, but not at
        // every level, and a level it misses leaves the piece standing.
        let helix_room = chipwise_adaptive::min_helix_room(
            radius,
            crate::spec::adaptive::link_clearance(radius),
        );
        let mut entered_pieces = Vec::new();
        for component in entered.components() {
            let contours: Vec<_> = std::iter::once(component.outer.clone())
                .chain(component.holes.iter().cloned())
                .collect();
            let piece = Region2::from_contours(contours.clone(), options.tolerance_mm).ok()?;
            if !grow(&piece, -helix_room)?.components().is_empty() {
                entered_pieces.extend(contours);
            }
        }
        let entered = Region2::from_contours(entered_pieces, options.tolerance_mm).ok()?;
        let cleared = grow(&entered, radius)?;
        let left = swept
            .boolean(&cleared, BooleanOp::Difference, options)
            .ok()?
            .region;
        Some(!grow(&left, -SLIVER_MM)?.components().is_empty())
    };
    if largest <= smallest || !leaves_stock(largest)? || leaves_stock(smallest)? {
        return None;
    }
    let (mut clears, mut leaves) = (smallest, largest);
    for _ in 0..STEPS {
        let middle = 0.5 * (clears + leaves);
        if leaves_stock(middle)? {
            leaves = middle;
        } else {
            clears = middle;
        }
    }
    Some(clears)
}

/// Scope a smaller rougher to a finishing floor, with room to approach
/// through the stock margin wherever that floor reaches a part edge.
pub(crate) fn floor_rest(
    floor: &Value,
    setup: &Value,
    max_diameter: f64,
    bore_mouths: &[(Point2, f64)],
    open_shoulder: bool,
) -> Option<Value> {
    let level = floor["flat_levels"].get(0)?;
    let z = level["z"].as_f64()?;
    let triangles: Vec<[[f64; 3]; 3]> = serde_json::from_value(level["triangles"].clone()).ok()?;
    let footprint: Vec<_> = triangles
        .iter()
        .map(|triangle| triangle.map(|[x, y, _]| Point2::new(x, y)))
        .collect();
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let mut region = Region2::union_triangles(&footprint, options).ok()?;
    let mut opened_mouths = Vec::new();
    if !bore_mouths.is_empty() {
        // A bore opened by the preceding hole operation can support a move
        // across its mouth. Include only the matching circular opening.
        // The rest tip stays on or above the floor shared with the bore.
        let mouth_tolerance = 0.05;
        let mouth = |contour: &chipwise_geom::plane2d::Contour2| {
            bore_mouths.iter().copied().find(|&(centre, radius)| {
                contour.bounds().center().distance(centre) <= mouth_tolerance
                    && contour.segments().iter().all(|segment| {
                        [0.0, 0.5, 1.0].into_iter().all(|fraction| {
                            (segment.point_at(fraction).distance(centre) - radius).abs()
                                <= mouth_tolerance
                        })
                    })
            })
        };
        let mut contours = Vec::new();
        for component in region.components() {
            contours.push(component.outer.clone());
            for hole in &component.holes {
                if let Some(bore) = mouth(hole) {
                    opened_mouths.push(bore);
                } else {
                    contours.push(hole.clone());
                }
            }
        }
        if !opened_mouths.is_empty() {
            region = Region2::from_contours(contours, options.tolerance_mm).ok()?;
        }
    }
    let mut region = extend_open_mouth(region, setup)
        .ok()?
        .offset(options.tolerance_mm * 4.0, options)
        .ok()?
        .region;
    if open_shoulder && opened_mouths.len() > 1 {
        // Bore-side remnants can be separated by a long cleared shoulder.
        // Keep launch room at each bore, with independent entries across
        // the cleared gaps. Overlapping windows share one approach region.
        let mut windows = Region2::default();
        for &(centre, radius) in &opened_mouths {
            let reach = Point2::splat(radius + max_diameter + options.tolerance_mm * 4.0);
            let window = Region2::rectangle(centre - reach, centre + reach).ok()?;
            windows = windows
                .boolean(&window, BooleanOp::Union, options)
                .ok()?
                .region;
        }
        region = region
            .boolean(&windows, BooleanOp::Intersection, options)
            .ok()?
            .region;
    }
    if region.components().is_empty() {
        return None;
    }
    Some(json!({
        "kind":targets::ROUGHING,
        "floor_z":z,
        "selected_floor_z":z,
        "top_z":setup["stock"]["max"][2],
        "target_faces":floor["target_faces"],
        "target_key":floor["target_key"],
        "max_tool_diameter":max_diameter,
        "roughing_region":region,
        "generated_rest":true,
        "bore_mouths_included":!opened_mouths.is_empty(),
    }))
}

pub(super) fn geometry(
    targets: &OperationTargets,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
) -> Result<Value, String> {
    if !targets.edges.is_empty() || targets.filter.is_some() {
        return Err(
            "Select pockets, slots, steps, shoulders, bores or floor faces for roughing.".into(),
        );
    }
    let template = templates
        .iter()
        .find(|candidate| candidate["kind"] == "roughing");
    let mesh = &surface.part.mesh;
    if mesh["missing"]
        .as_array()
        .is_some_and(|faces| !faces.is_empty())
    {
        return Err("Roughing requires a complete part mesh.".into());
    }
    let picked_bores = bores::selections(targets, surface)?;
    if picked_bores.is_empty()
        && let Some(refusal) = template.and_then(|template| template["refusal"].as_str())
    {
        return Err(refusal.to_owned());
    }
    let bore_faces: BTreeSet<_> = picked_bores
        .iter()
        .flat_map(|bore| bore.faces.iter().copied())
        .collect();
    let rotation: [[f64; 3]; 3] = serde_json::from_value(surface.setup["rotation"].clone())
        .map_err(|error| format!("Setup rotation: {error}"))?;
    let horizontal: BTreeMap<u64, [f64; 3]> = surface.part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| {
            if face["kind"] != "plane" {
                return None;
            }
            let normal: [f64; 3] = serde_json::from_value(face["direction"].clone()).ok()?;
            let normal_z: f64 = normal.iter().zip(rotation[2]).map(|(n, z)| n * z).sum();
            if normal_z <= 0.999_999 {
                return None;
            }
            Some((
                face["id"].as_u64()?,
                serde_json::from_value(face["centroid"].clone()).ok()?,
            ))
        })
        .collect();
    let mut floors: BTreeSet<_> = targets
        .faces
        .iter()
        .copied()
        .filter(|face| !bore_faces.contains(face))
        .collect();
    let steep = floors
        .iter()
        .filter(|&&face| !horizontal.contains_key(&face))
        .count();
    if steep > 0 {
        return Err(match steep {
            1 => "The picked face is not an upward-facing floor in this setup.".into(),
            n => format!("{n} picked faces are not upward-facing floors in this setup."),
        });
    }
    let features = surface.part.analysis["features"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for id in &targets.features {
        let feature = features
            .iter()
            .find(|feature| feature["id"] == *id)
            .ok_or_else(|| format!("Feature {id} is not on this part."))?;
        let adjacency = &surface.part.mesh["face_adjacency"];
        let candidates = match feature["family"].as_str() {
            Some("holes") => continue,
            Some("pockets" | "open_pockets" | "closed_pockets" | "slots") => {
                pocket_floors(feature, rotation[2], &horizontal, adjacency)
                    .filter(|faces| !faces.is_empty())
                    .or_else(|| foot_floors(feature, rotation[2], &horizontal, adjacency))
            }
            // A step or shoulder is roughed down to its own floor; a riser
            // down to the floor at its foot.
            Some("step_levels" | "through_steps" | "risers") => {
                foot_floors(feature, rotation[2], &horizontal, adjacency)
            }
            _ => {
                return Err(format!(
                    "Feature {id} is not something roughing cuts down to."
                ));
            }
        }
        .ok_or_else(|| format!("Feature {id} has no upward-facing floor in this setup."))?;
        floors.extend(candidates);
    }
    let floors: Vec<_> = floors.into_iter().collect();
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let pocket = if floors.is_empty() {
        None
    } else {
        Some(floor_region(surface, &floors, options)?)
    };
    let mut floor = pocket
        .as_ref()
        .map_or(f64::INFINITY, |(floor, _, _)| *floor);
    let mut region = pocket
        .as_ref()
        .map_or_else(Region2::default, |(_, region, _)| region.clone());
    for bore in &picked_bores {
        floor = floor.min(bore.floor);
        region = region
            .boolean(
                &Region2::circle(bore.centre, bore.radius).map_err(|error| error.to_string())?,
                BooleanOp::Union,
                options,
            )
            .map_err(|error| format!("Resolving the roughing footprint: {error}"))?
            .region;
    }
    if region.components().is_empty() {
        return Err("The selected roughing targets have no planar area.".into());
    }
    let mut geometry = template.cloned().unwrap_or_else(|| {
        json!({
            "kind":"roughing",
            "top_z":surface.setup["stock"]["max"][2],
            "floor_z":floor,
        })
    });
    let geometry_fields = geometry.as_object_mut().unwrap();
    geometry_fields.remove("target_features");
    geometry_fields.remove("refusal");
    geometry["selected_floor_z"] = json!(floor);
    geometry["roughing_region"] = json!(region);
    let mut chains: Vec<_> = pocket
        .iter()
        .flat_map(|(_, _, rings)| rings.iter())
        .collect();
    let bore_chains = picked_bores
        .iter()
        .filter_map(|bore| bore.mouth_chain.as_ref())
        .map(Result::as_ref)
        .collect::<Result<Vec<_>, _>>();
    match bore_chains {
        Ok(bore_chains) => {
            chains.extend(bore_chains);
            if !chains.is_empty() {
                geometry["resolved_chains"] = json!(chains);
            }
        }
        Err(reason) => {
            // Qualified analytic cylinders can be interrupted at both rims.
            // Never donate just the subset that could be represented as closed curves.
            geometry["chain_resolution_error"] = json!(reason);
        }
    }
    geometry["target_faces"] = json!(floors.into_iter().chain(bore_faces).collect::<Vec<_>>());
    geometry["features"] = json!(targets.features);
    if !picked_bores.is_empty() {
        geometry["roughing_bores"] = json!(picked_bores);
        if let Some((floor, region, _)) = pocket {
            geometry["roughing_pocket"] = json!({"floor":floor,"region":region});
        }
    }
    Ok(geometry)
}

/// How far a neighbouring face may rise above a picked floor and still fall
/// away from it, and twice the smallest plan area (mm²) of its triangles
/// that the footprint keeps.
const FALLING_EPS_MM: f64 = 1e-6;

fn floor_region(
    surface: &SurfaceTargets<'_>,
    floors: &[u64],
    options: OffsetOptions,
) -> Result<(f64, Region2, Vec<crate::GeometryChain>), String> {
    let mesh = &surface.part.mesh;
    let transform = crate::plan::setup_transform(surface.setup)?;
    let triangles =
        selected_triangles(&mesh["positions"], &mesh["indices"], &mesh["faces"], floors)?
            .into_iter()
            .map(|t| t.map(|p| transform(p).map(crate::plan::r)))
            .collect::<Vec<_>>();
    let floor = triangles
        .iter()
        .flatten()
        .map(|p| p[2])
        .reduce(f64::min)
        .ok_or("The selected roughing floors have no surface.")?;
    // A face that falls away from the floor's edge (a chamfer, fillet or
    // turned surface below it) bounds nothing at the floor's height: the
    // cutter overhangs it to finish the edge, and through it the floor
    // reaches the part's outline and opens to the stock beyond.
    let adjacency = &mesh["face_adjacency"];
    let falling: Vec<u64> = floors
        .iter()
        .flat_map(|&face| neighbours(adjacency, face))
        .filter(|face| !floors.contains(face))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut overhang = Vec::new();
    for face in falling {
        let face_triangles = selected_triangles(
            &mesh["positions"],
            &mesh["indices"],
            &mesh["faces"],
            &[face],
        )?
        .into_iter()
        .map(|t| t.map(|p| transform(p).map(crate::plan::r)))
        .collect::<Vec<_>>();
        if face_triangles
            .iter()
            .flatten()
            .all(|p| p[2] <= floor + FALLING_EPS_MM)
        {
            // A wall's triangles stand on edge and cover no area.
            overhang.extend(face_triangles.into_iter().filter(|[a, b, c]| {
                let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
                (u[0] * v[1] - u[1] * v[0]).abs() > FALLING_EPS_MM
            }));
        }
    }
    // The incoming-stock sections and collision checks are built from the
    // machined surface triangles. A separately tessellated CAD edge can have
    // different corner stations, changing the remaining stock at a finish wall.
    let footprint = triangles
        .iter()
        .chain(&overhang)
        .map(|t| t.map(|[x, y, _]| Point2::new(x, y)))
        .collect::<Vec<_>>();
    let region = Region2::union_triangles(&footprint, options)
        .map_err(|error| format!("Resolving the roughing footprint: {error}"))?;
    if region.components().is_empty() {
        return Err("The selected roughing floors have no planar area.".into());
    }
    let mut selected = Vec::new();
    if mesh.get("face_wires").is_some() {
        for face in floors {
            selected.extend(surface.part.face_chains(*face as usize)?);
        }
    }
    Ok((floor, region, selected))
}

pub fn extend_open_mouth(
    mut region: Region2,
    setup: &Value,
) -> Result<Region2, chipwise_geom::Plane2dError> {
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let pad = options.tolerance_mm * 4.;
    let mut approaches = Vec::new();
    for (axis, cross) in [(0, 1), (1, 0)] {
        for (side, sign) in [("min", -1.), ("max", 1.)] {
            let (Some(part_edge), Some(stock_edge)) = (
                setup["part_bounds"][side][axis].as_f64(),
                setup["stock"][side][axis].as_f64(),
            ) else {
                continue;
            };
            for component in region.components() {
                for &segment in component.outer.segments() {
                    let Seg2::Line { from, to } = segment else {
                        continue;
                    };
                    let width = (from[cross] - to[cross]).abs();
                    if (from[axis] - part_edge).abs() > pad
                        || (to[axis] - part_edge).abs() > pad
                        || width <= pad
                    {
                        continue;
                    }
                    // Keep the side walls as boundaries and connect the
                    // selected mouth to air for a cutter that fits it.
                    let mut lo = from.min(to);
                    let mut hi = from.max(to);
                    if sign < 0. {
                        lo[axis] = stock_edge - width;
                        hi[axis] += pad;
                    } else {
                        lo[axis] -= pad;
                        hi[axis] = stock_edge + width;
                    }
                    approaches.push(Region2::rectangle(lo, hi)?);
                }
            }
        }
    }
    for approach in approaches {
        region = region.boolean(&approach, BooleanOp::Union, options)?.region;
    }
    Ok(region)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_tool_is_sized_to_a_neck_between_a_boss_and_a_wall() {
        let options = OffsetOptions {
            tolerance_mm: 0.005,
        };
        let plate = Region2::rectangle(Point2::new(0., 0.), Point2::new(60., 80.)).unwrap();
        let limit = |region: &Region2| {
            neck_tool_limit(&json!({ "roughing_region": region }), 0.3, 8., 2., 8.)
        };
        assert_eq!(limit(&plate), None);

        // The boss stands 11 mm from the wall at x = 60.
        let boss = Region2::circle(Point2::new(32., 40.), 17.).unwrap();
        let necked = plate
            .boolean(&boss, BooleanOp::Difference, options)
            .unwrap()
            .region;
        // The tool, two allowances and the 3 mm clearing width fill 11 mm
        // at 7.4 mm. A slightly larger tool still clears the short throat
        // by reaching in from both ends.
        let limit = limit(&necked).unwrap();
        assert!((7.4..7.8).contains(&limit), "{limit}");
    }

    #[test]
    fn grouped_manifold_floors_resolve_to_a_roughing_footprint() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/manifold.step")).unwrap();
        let coordinates = crate::plan::setup_coordinates(
            part.bbox,
            &crate::Stock::default(),
            &crate::Setup::default(),
        )
        .unwrap();
        let setup = json!({
            "rotation": coordinates.rotation,
            "origin_model": coordinates.origin_model,
            "stock": coordinates.stock,
        });
        // The upward planar faces at setup Z −7, −16 and −23 mm.
        let targets = OperationTargets {
            faces: vec![3, 46, 47, 54, 56],
            ..OperationTargets::default()
        };

        let resolved = geometry(&targets, &[], &SurfaceTargets::new(&part, &setup)).unwrap();

        // Selecting the counterbore floor also selects its wall, face 55.
        assert_eq!(resolved["target_faces"], json!([3, 46, 47, 54, 55, 56]));
        assert_eq!(resolved["selected_floor_z"], json!(-23.));
        let footprint: Region2 =
            serde_json::from_value(resolved["roughing_region"].clone()).unwrap();
        assert!(!footprint.components().is_empty());
    }

    #[test]
    fn picked_floor_resolves_in_a_side_setup_without_a_roughing_template() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let setup = crate::Setup {
            id: "front".into(),
            axes: crate::SetupAxes::facing("front").unwrap(),
            ..crate::Setup::default()
        };
        let coordinates =
            crate::plan::setup_coordinates(part.bbox, &crate::Stock::default(), &setup).unwrap();
        let setup = json!({
            "rotation":coordinates.rotation,
            "origin_model":coordinates.origin_model,
            "stock":coordinates.stock,
        });
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                serde_json::from_value::<[f64; 3]>(face["direction"].clone())
                    .is_ok_and(|direction| direction == coordinates.rotation[2])
            })
            .unwrap();
        let id = face["id"].as_u64().unwrap();
        let targets = OperationTargets {
            faces: vec![id],
            ..OperationTargets::default()
        };
        let resolved = geometry(&targets, &[], &SurfaceTargets::new(&part, &setup)).unwrap();
        assert_eq!(resolved["target_faces"], json!([id]));
        let transform = crate::plan::setup_transform(&setup).unwrap();
        let centre: [f64; 3] = serde_json::from_value(face["centroid"].clone()).unwrap();
        let [x, y, z] = transform(centre);
        assert_eq!(resolved["selected_floor_z"], json!(crate::plan::r(z)));
        let region: Region2 = serde_json::from_value(resolved["roughing_region"].clone()).unwrap();
        assert!(region.signed_clearance(Point2::new(x, y)) > 0.);
    }
}

/// The faces next to face `id` in the part's STEP topology.
fn neighbours(adjacency: &Value, id: u64) -> impl Iterator<Item = u64> + '_ {
    adjacency[id as usize]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|neighbor| {
            neighbor["face"]
                .as_str()?
                .strip_prefix("face-")?
                .parse()
                .ok()
        })
}

/// The floor a feature is roughed down to: its own faces that face up in
/// this setup, or else the up-facing faces next to it at its foot, the
/// lowest of them. `None` when it has neither.
fn foot_floors(
    feature: &Value,
    setup_axis: [f64; 3],
    horizontal: &BTreeMap<u64, [f64; 3]>,
    adjacency: &Value,
) -> Option<BTreeSet<u64>> {
    let members: Vec<u64> = feature["faces"]
        .as_array()?
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    let own: BTreeSet<u64> = members
        .iter()
        .copied()
        .filter(|id| horizontal.contains_key(id))
        .collect();
    if !own.is_empty() {
        return Some(own);
    }
    let height = |id: &u64| -> f64 {
        let centroid = horizontal[id];
        (0..3).map(|i| centroid[i] * setup_axis[i]).sum()
    };
    let neighbours: Vec<u64> = members
        .iter()
        .flat_map(|&id| neighbours(adjacency, id))
        .filter(|id| horizontal.contains_key(id))
        .collect();
    let lowest = neighbours.iter().map(height).reduce(f64::min)?;
    Some(
        neighbours
            .into_iter()
            .filter(|id| (height(id) - lowest).abs() <= 0.025)
            .collect(),
    )
}

pub(super) fn pocket_floors(
    feature: &Value,
    setup_axis: [f64; 3],
    horizontal: &BTreeMap<u64, [f64; 3]>,
    adjacency: &Value,
) -> Option<BTreeSet<u64>> {
    let record = &feature["record"];
    let axis = |key: &str| ["x", "y", "z"].iter().position(|axis| record[key] == *axis);
    let (width, length) = (axis("width_axis")?, axis("long_axis")?);
    if width == length {
        return None;
    }
    let depth = 3 - width - length;
    let sign = record["open_sign"].as_f64()?;
    if sign == 0.0 || setup_axis[depth] != sign {
        return None;
    }
    let floor = record[if sign > 0.0 { "d_lo" } else { "d_hi" }].as_f64()?;
    let members = feature["faces"]
        .as_array()?
        .iter()
        .filter_map(Value::as_u64);
    // A recognized pocket may identify only its walls. Follow their STEP
    // topology to a floor at the specified depth, in the same tool direction.
    Some(
        members
            .clone()
            .chain(members.flat_map(|id| neighbours(adjacency, id)))
            .filter(|id| {
                horizontal
                    .get(id)
                    .is_some_and(|p| (p[depth] - floor).abs() <= 0.025)
            })
            .collect(),
    )
}
