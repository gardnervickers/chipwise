//! A through pilot may open onto a shoulder at *each* end. STEP gives
//! one representative entry. Keep the pilot and its identity, and walk
//! outward from its other end across complete annuli and cylinder walls.

use super::*;
use haecceity::{
    brep,
    geom::{cross, dist, norm, sub},
};
use std::f64::consts::TAU;

const EPS: f64 = 1e-6;

struct Rim {
    center: V3,
    radius: f64,
    walls: Vec<usize>,
}

/// A complete plane / cylinder intersection, including split arcs. Work
/// from analytic trims and incidence, never a fit to display polylines.
fn rim(mesh: &Value, faces: &[Value], plane: usize, wire: &Value) -> Option<Rim> {
    let mut result: Option<Rim> = None;
    let mut sweep = 0.;
    for item in wire.as_array()? {
        let id = item[0].as_u64()? as usize;
        let edge = &mesh["chamfer_edges"][id];
        let circle = &edge["circle"];
        let center = v3(&circle["center"]).ok()?;
        let radius = dist(v3(&edge["start"]).ok()?, center);
        let [a, b] = mesh["edge_face_ids"][id].as_array()?.as_slice() else {
            return None;
        };
        let wall = if a.as_u64()? as usize == plane {
            b
        } else if b.as_u64()? as usize == plane {
            a
        } else {
            return None;
        };
        let wall = wall.as_u64()? as usize;
        let face = faces.get(wall)?;
        let axis = v3(&face["direction"]).ok()?;
        if face["kind"] != "cylinder"
            || (face["radius"].as_f64()? - radius).abs() > EPS
            || norm(cross(axis, sub(center, v3(&face["origin"]).ok()?))) > EPS
            || norm(cross(axis, v3(&faces[plane]["direction"]).ok()?)) > EPS
        {
            return None;
        }
        let ring = result.get_or_insert_with(|| Rim {
            center,
            radius,
            walls: Vec::new(),
        });
        if dist(ring.center, center) > EPS || (ring.radius - radius).abs() > EPS {
            return None;
        }
        ring.walls.push(wall);
        sweep += circle["sweep"].as_f64()?.abs();
    }
    let mut ring = result?;
    ring.walls.sort_unstable();
    ring.walls.dedup();
    ((sweep - TAU).abs() <= EPS).then_some(ring)
}

struct Opening {
    normal: V3,
    inner: Rim,
    outer: Option<Rim>,
}

fn opposite(
    feature: &Value,
    faces: &[Value],
    openings: &HashMap<usize, Vec<&Opening>>,
) -> Option<Value> {
    let record = &feature["record"];
    if record["bottom"] != "through" || truthy(record.get("exit_obstructions")) {
        return None;
    }
    let axis = unit(v3(&record["axis"]).ok()?).ok()?;
    let length = pilot_offset_mm(record).ok()? + record["depth"].as_f64()?;
    let exit = add(v3(&record["location"]).ok()?, scale(axis, length));
    let radius = record["diameter"].as_f64()? / 2.;
    let aligned = |opening: &&Opening| dot(opening.normal, axis) > 1. - AXIS_TOLERANCE;
    let mut current = feature["faces"]
        .as_array()?
        .iter()
        .filter_map(|face| openings.get(&(face.as_u64()? as usize)))
        .flatten()
        .copied()
        .filter(aligned)
        .find(|opening| {
            (opening.inner.radius - radius).abs() <= EPS
                && dist(opening.inner.center, exit) <= LEVEL_EPS
        })?;
    let mut steps = Vec::new();
    let mut walls = Vec::new();
    while let Some(outer) = &current.outer {
        if outer.radius <= current.inner.radius + EPS
            || dist(outer.center, current.inner.center) > EPS
        {
            break;
        }
        let next = openings
            .get(outer.walls.first()?)?
            .iter()
            .copied()
            .filter(aligned)
            .find(|opening| opening.inner.walls == outer.walls)?;
        let delta = sub(next.inner.center, outer.center);
        let depth = dot(delta, axis);
        let area = outer
            .walls
            .iter()
            .map(|&id| faces[id]["area"].as_f64())
            .sum::<Option<f64>>()?;
        // Both complete rims must bound the same full cylinder. Reject
        // interrupted walls, offset axes, inward steps and internal grooves.
        if depth <= LEVEL_EPS
            || norm(cross(delta, axis)) > EPS
            || (next.inner.radius - outer.radius).abs() > EPS
            || (area - TAU * outer.radius * depth).abs() > area * EPS
        {
            return None;
        }
        steps.push(json!({"diameter":2.*outer.radius,"depth":depth}));
        walls.extend_from_slice(&outer.walls);
        current = next;
    }
    steps.reverse();
    (!steps.is_empty()).then(|| {
        json!({
            "axis": scale(axis,-1.),
            "location": current.inner.center,
            "outer_steps": steps,
            "faces": walls,
        })
    })
}

pub(crate) fn recognize(part: &brep::Part, analysis: &mut Value, mesh: &Value) {
    let (Some(faces), Some(features)) = (
        analysis["faces"].as_array(),
        analysis["features"].as_array(),
    ) else {
        return;
    };
    if !features
        .iter()
        .any(|f| f["family"] == HOLE_FEATURE_FAMILY && f["record"]["bottom"] == "through")
    {
        return;
    }
    let mut rings = Vec::new();
    for (plane, face) in faces
        .iter()
        .enumerate()
        .filter(|(_, f)| f["kind"] == "plane")
    {
        let Some((outer, inner)) = mesh["face_wires"][plane]
            .as_array()
            .and_then(|w| w.split_first())
        else {
            continue;
        };
        let Ok(normal) = v3(&face["direction"]) else {
            continue;
        };
        for wire in inner {
            if let Some(ring) = rim(mesh, faces, plane, wire) {
                rings.push(Opening {
                    inner: ring,
                    normal,
                    outer: if inner.len() == 1 {
                        // On a round blank an exterior lip can also bound
                        // a complete annulus. Only a concave turn leads
                        // from a shoulder onto an enclosing bore wall.
                        rim(mesh, faces, plane, outer).filter(|ring| {
                            ring.walls
                                .iter()
                                .all(|&wall| part.arc(plane, wall) == Some(brep::Arc::Concave))
                        })
                    } else {
                        None
                    },
                });
            }
        }
    }
    let mut openings = HashMap::<usize, Vec<&Opening>>::new();
    for ring in &rings {
        for wall in &ring.inner.walls {
            openings.entry(*wall).or_default().push(ring);
        }
    }
    let additions = features
        .iter()
        .enumerate()
        .filter(|(_, f)| f["family"] == HOLE_FEATURE_FAMILY)
        .filter_map(|(i, f)| Some((i, opposite(f, faces, &openings)?)))
        .collect::<Vec<_>>();
    for (i, entry) in additions {
        let feature = &mut analysis["features"][i];
        let members = feature["faces"].as_array_mut().expect("recognized pilot");
        for wall in entry["faces"].as_array().unwrap() {
            if !members.contains(wall) {
                members.push(wall.clone());
            }
        }
        // PartModel compares the sorted remapped set on STEP reimport.
        members.sort_unstable_by_key(Value::as_u64);
        feature["record"]["reverse_entry"] = entry;
    }
}

/// The enlargement stack facing a setup. Callers still check alignment
/// and whether the selected stage is accessible.
pub(crate) fn facing_entry(record: &Value, tool_axis: V3) -> &Value {
    record
        .get("reverse_entry")
        .filter(|entry| v3(&entry["axis"]).is_ok_and(|axis| dot(axis, tool_axis) < 0.))
        .unwrap_or(record)
}

/// The pilot belongs to both approaches. Equal-diameter seats on opposite
/// shoulders do not. Stage consumers still check height and diameter.
pub(crate) fn owns_wall(record: &Value, tool_axis: V3, id: u64, diameter: f64) -> bool {
    let Some(entry) = record.get("reverse_entry") else {
        return true;
    };
    if record["diameter"]
        .as_f64()
        .is_some_and(|pilot| (pilot - diameter).abs() <= LEVEL_EPS)
    {
        return true;
    }
    let on_reverse = entry["faces"]
        .as_array()
        .is_some_and(|faces| faces.iter().any(|face| face.as_u64() == Some(id)));
    v3(&entry["axis"]).is_ok_and(|axis| (dot(axis, tool_axis) < 0.) == on_reverse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Operation, OperationTargets, Part, SetupAxes};

    const PLATE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/opposed-bores.step");

    fn setup(name: &str) -> Value {
        let (rows, origin) = match name {
            "front" => ([[1, 0, 0], [0, 0, 1], [0, -1, 0]], [0, 0, 0]),
            "back" => ([[1, 0, 0], [0, 0, -1], [0, 1, 0]], [0, 20, 24]),
            _ => unreachable!(),
        };
        json!({"id":name,"rotation":rows,"origin_model":origin,
            "stock":{"min":[0,0,-20],"max":[48,24,0]}})
    }

    fn resolve(part: &Part, side: &str, kind: OpKind, targets: Value) -> Value {
        let targets: OperationTargets = serde_json::from_value(targets).unwrap();
        axial::geometry(&Operation::new(kind), &targets, part, &setup(side)).unwrap()
    }

    fn all(part: &Part, side: &str, kind: OpKind) -> Vec<Value> {
        resolve(part, side, kind, json!({"axial":{"mode":"all"}}))["axialSites"]
            .as_array()
            .unwrap()
            .clone()
    }

    #[test]
    fn opposed_y_seats_belong_to_one_pilot_and_keep_their_own_axial_intervals() {
        let part = crate::analyse_step(PLATE).unwrap();
        let holes: Vec<_> = part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["family"] == "holes")
            .collect();
        assert_eq!(holes.len(), 2);
        let reimport = crate::analyse_step(PLATE).unwrap();
        let model = part.model.as_ref().unwrap();
        let next = reimport.model.as_ref().unwrap();
        let slots = (0..part.analysis["faces"].as_array().unwrap().len())
            .map(|slot| (slot, slot))
            .collect();
        for hole in &holes {
            let id = hole["id"].as_str().unwrap();
            assert_eq!(model.remap_feature(id, next, &slots), Some(id));
        }
        assert!(
            holes
                .iter()
                .all(|h| h["record"]["reverse_entry"].is_object()),
            "{holes:?}"
        );
        let spans = |side, kind| {
            let sites = all(&part, side, kind);
            let mut rows = sites
                .iter()
                .map(|site| {
                    assert_eq!(site["faces"].as_array().unwrap().len(), 1);
                    [
                        site["center"][0].as_f64().unwrap(),
                        site["diameter"].as_f64().unwrap(),
                        site["segmentTopZ"].as_f64().unwrap(),
                        site["segmentBottomZ"].as_f64().unwrap(),
                    ]
                })
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| a[0].total_cmp(&b[0]));
            rows
        };
        assert_eq!(
            spans("front", OpKind::Counterbore),
            [[12., 16., 0., -3.], [36., 12., 0., -2.]]
        );
        assert_eq!(
            spans("back", OpKind::Counterbore),
            [
                [12., 12., 0., -4.],
                [12., 10., -4., -6.],
                [36., 12., 0., -2.]
            ]
        );
        assert_eq!(
            spans("front", OpKind::Holes),
            [[12., 6., -3., -14.], [36., 6., -2., -18.]]
        );
        assert_eq!(
            spans("back", OpKind::Holes),
            [[12., 6., -6., -17.], [36., 6., -2., -18.]]
        );
        let templates = holes_along_axis(&part, &setup("back")).unwrap();
        let seats: Vec<_> = templates
            .iter()
            .filter(|op| op["kind"] == OpKind::Counterbore)
            .collect();
        assert_eq!(seats.len(), 3);
        assert!(
            seats
                .iter()
                .any(|op| op["diameter"] == 10. && op["top_z"] == -4. && op["floor_z"] == -6.)
        );
        let options = Options {
            setups: ["front", "back"]
                .map(|name| Setup {
                    id: name.into(),
                    axes: SetupAxes::facing(name).unwrap(),
                    ..Setup::default()
                })
                .to_vec(),
            ..Options::default()
        };
        let generated = plan(&part.analysis, Some(&part.mesh), &options).unwrap();
        let count = |kind| {
            generated["setups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["operations"].as_array().unwrap())
                .filter(|o| o["kind"] == kind)
                .map(|o| o["centers"].as_array().unwrap().len())
                .sum::<usize>()
        };
        assert_eq!(count(OpKind::Holes), 2);
        assert_eq!(count(OpKind::Counterbore), 5);
        let rear = generated["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setup| setup["id"] == "back")
            .unwrap();
        let diameters = rear["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["kind"] == OpKind::Counterbore)
            .map(|op| op["diameter"].as_f64().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(diameters, [12., 12., 10.]);
    }

    #[test]
    fn a_round_blanks_outer_wall_does_not_hide_or_create_a_seat() {
        const PLAIN: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/plain-ring.step");
        const SEATED: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/seated-ring.step");
        for (file, seated) in [(PLAIN, false), (SEATED, true)] {
            let part = crate::analyse_step(file).unwrap();
            let holes: Vec<_> = part.analysis["features"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["family"] == "holes")
                .collect();
            assert_eq!(holes.len(), 1);
            assert_eq!(
                holes[0]["faces"].as_array().unwrap().len(),
                if seated { 3 } else { 1 }
            );
            for (side, z, sign, diameter, depth) in
                [("top", 12, 1, 14., 3.), ("bottom", 0, -1, 12., 2.)]
            {
                let setup = json!({"id":side, "origin_model":[0,0,z],
                    "rotation":[[1,0,0],[0,sign,0],[0,0,sign]],
                    "stock":{"min":[-14,-14,-12],"max":[14,14,0]}});
                let targets = serde_json::from_value(json!({"axial":{"mode":"all"}})).unwrap();
                let sites = |kind| {
                    axial::geometry(&Operation::new(kind), &targets, &part, &setup).unwrap()
                        ["axialSites"].as_array().unwrap().clone()
                };
                let pilots = sites(OpKind::Holes);
                assert_eq!(pilots.len(), 1);
                assert_eq!(pilots[0]["diameter"], 6.);
                let seats = sites(OpKind::Counterbore);
                assert_eq!(seats.len(), usize::from(seated));
                if seated {
                    assert_eq!(seats[0]["diameter"], diameter);
                    assert_eq!(seats[0]["segmentTopZ"], 0.);
                    assert_eq!(seats[0]["segmentBottomZ"], -depth);
                }
            }
        }
    }

    #[test]
    fn equal_opposed_seats_do_not_redirect_picks_or_exclusions() {
        let part = crate::analyse_step(PLATE).unwrap();
        let kind = OpKind::Counterbore;
        let symmetric = |side| {
            all(&part, side, kind)
                .into_iter()
                .find(|s| s["center"][0] == 36.)
                .unwrap()
        };
        let rear = symmetric("back");
        let front = symmetric("front");
        assert_eq!(front["feature"], rear["feature"]);
        assert_ne!(front["id"], rear["id"]);
        let wall = rear["faces"][0].as_u64().unwrap() as usize;
        let edges: Vec<_> = part.mesh["face_wires"][wall]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|wire| wire.as_array().unwrap())
            .filter_map(|item| item[0].as_u64())
            .filter(|&id| part.mesh["chamfer_edges"][id as usize]["circle"].is_object())
            .collect();
        assert_eq!(edges.len(), 2);
        for pick in [
            json!({"faces":[wall]}),
            json!({"edges":[edges[0].to_string()]}),
            json!({"edges":[edges[1].to_string()]}),
        ] {
            let selected = resolve(&part, "back", kind, pick.clone());
            assert_eq!(selected["axialSites"][0]["id"], rear["id"], "{selected}");
            let wrong = resolve(&part, "front", kind, pick);
            assert!(wrong["refusal"].is_string(), "{wrong}");
            assert_eq!(wrong["axialSites"], json!([]));
        }
        let same = resolve(
            &part,
            "back",
            kind,
            json!({"axial":{"mode":"sameDiameter"},"faces":[wall]}),
        );
        assert_eq!(same["axialSites"].as_array().unwrap().len(), 2);
        let stale = resolve(
            &part,
            "front",
            kind,
            json!({"axial":{"mode":"all","exclude":[rear["id"]]}}),
        );
        assert!(stale["refusal"].is_string());
        assert_eq!(stale["axialOmissions"][0]["reason"], "missingExclusion");
    }

    #[test]
    fn material_over_a_far_shoulder_blocks_its_own_approach() {
        let mut part = crate::analyse_step(PLATE).unwrap();
        let kind = OpKind::Counterbore;
        let positions = part.mesh["positions"].as_array_mut().unwrap();
        let start = positions.len() / 3;
        // At radius 4, outside the pilot and inside the back seat.
        positions.extend([15.5, 21., 11., 16.5, 21., 11., 16., 21., 13.].map(Value::from));
        part.mesh["indices"]
            .as_array_mut()
            .unwrap()
            .extend((start..start + 3).map(Value::from));
        let rear = resolve(&part, "back", kind, json!({"axial":{"mode":"all"}}));
        assert_eq!(rear["axialSites"].as_array().unwrap().len(), 1, "{rear}");
        assert_eq!(rear["axialOmissions"][0]["reason"], "occluded");
        assert_eq!(all(&part, "front", kind).len(), 2);
        assert_eq!(all(&part, "back", OpKind::Holes).len(), 2);
    }
}
