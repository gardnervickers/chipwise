//! Selection groups for round faces split at STEP seams. These are offers
//! to add named faces, never an expansion of a saved machining target.
use crate::Part;
use haecceity::geom::{V3, cross, dist, dot, norm, sub, unit};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// One patch of a complete annulus or cylinder.
pub struct AngularPatch {
    /// Lowest face index in this connected group, local to the imported part.
    pub group: usize,
    /// Angle subtended by this patch around the common axis.
    pub degrees: f64,
}

/// Identify split seats in model coordinates, independent of setup and tool.
pub fn split_countersinks(part: &Part) -> BTreeMap<usize, AngularPatch> {
    groups(&part.analysis, &part.mesh["edge_face_ids"])
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct Seat {
    location: [f64; 3],
    axis: [f64; 3],
    major_diameter: f64,
    drill_diameter: f64,
    included_angle: f64,
    depth: f64,
}

fn groups(analysis: &Value, incidence: &Value) -> BTreeMap<usize, AngularPatch> {
    let mut seats = BTreeMap::new();
    for feature in analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] == "countersinks"
            && let Ok(seat) = Seat::deserialize(&feature["record"])
            && seat.major_diameter > seat.drill_diameter
            && seat.drill_diameter > 0.
            && seat.depth > 0.
            && seat.included_angle > 0.
            && seat.included_angle < 180.
        {
            for id in feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
            {
                seats.insert(id as usize, seat);
            }
        }
    }
    if seats.len() < 2 {
        return BTreeMap::new();
    }
    // Body selection keeps the STEP ids while dropping unselected rows.
    let areas: BTreeMap<_, _> = analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| {
            let id = face["id"].as_u64()? as usize;
            (seats.contains_key(&id) && face["kind"] == "cone")
                .then_some((id, face["area"].as_f64()?))
        })
        .collect();
    let mut result = BTreeMap::new();
    for ids in rings(incidence, |_, a, b| {
        seats.contains_key(&a) && seats.get(&a) == seats.get(&b)
    }) {
        let group = ids[0];
        // Area is proportional to angular span for sectors of one frustum.
        // A clipped or interrupted seat does not cover its full lateral area.
        let seat = seats[&group];
        let (rim, pilot) = (seat.major_diameter / 2., seat.drill_diameter / 2.);
        let full =
            std::f64::consts::PI * (rim + pilot) * chipwise_trig::hypot(rim - pilot, seat.depth);
        let area = |id: usize| areas.get(&id).copied().unwrap_or_default();
        let total = ids.iter().copied().map(area).sum::<f64>();
        if full > 0. && (total - full).abs() <= full * 1e-6 && ids.iter().all(|&id| area(id) > 0.) {
            for id in ids {
                result.insert(
                    id,
                    AngularPatch {
                        group,
                        degrees: 360. * area(id) / total,
                    },
                );
            }
        }
    }
    result
}

/// Two halves share two distinct seams with the same neighbour. Keep
/// both edges and require a closed cycle, even when the areas add up.
fn rings(incidence: &Value, join: impl Fn(usize, usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut links: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, edge) in incidence.as_array().into_iter().flatten().enumerate() {
        if let Ok([a, b]) = <[usize; 2]>::deserialize(edge)
            && a != b
            && join(i, a, b)
        {
            links.entry(a).or_default().push(b);
            links.entry(b).or_default().push(a);
        }
    }
    let mut result = Vec::new();
    while let Some((&group, _)) = links.first_key_value() {
        let mut pending = vec![group];
        let mut ids = Vec::new();
        let mut closed = true;
        while let Some(id) = pending.pop() {
            if let Some(next) = links.remove(&id) {
                closed &= next.len() == 2;
                ids.push(id);
                pending.extend(next);
            }
        }
        if closed {
            result.push(ids);
        }
    }
    result
}

const EPS: f64 = 1e-7;

struct Sector {
    ends: [V3; 2],
    radius: f64,
    sweep: f64,
    seams: [usize; 2],
}

// STEP edge geometry distinguishes an analytic line (null circle) from
// an unsupported trim (no edge geometry). Do not fit display polylines.
fn sector(face: &Value, mesh: &Value, axis: V3) -> Option<Sector> {
    let id = face["id"].as_u64()? as usize;
    let [wire] = mesh["face_wires"][id].as_array()?.as_slice() else {
        return None;
    };
    let radius = face["radius"].as_f64()?;
    let mut seams = Vec::new();
    let mut rims: Vec<(V3, f64)> = Vec::new();
    for item in wire.as_array()? {
        let edge = item[0].as_u64()? as usize;
        let data = &mesh["chamfer_edges"][edge];
        let circle = data.get("circle")?;
        if circle.is_null() {
            seams.push(edge);
            continue;
        }
        let center = V3::deserialize(&circle["center"]).ok()?;
        let normal = unit(V3::deserialize(&circle["axis"]).ok()?)?;
        let start = V3::deserialize(&data["start"]).ok()?;
        let sweep = circle["sweep"].as_f64()?.abs();
        if norm(cross(normal, axis)) > EPS
            || (dist(start, center) - radius).abs() > EPS
            || sweep <= 0.
        {
            return None;
        }
        if let Some(rim) = rims.iter_mut().find(|(c, _)| dist(*c, center) <= EPS) {
            rim.1 += sweep;
        } else {
            rims.push((center, sweep));
        }
    }
    let seams: [usize; 2] = seams.try_into().ok()?;
    let [(a, sweep), (b, other)]: [(V3, f64); 2] = rims.try_into().ok()?;
    let height = dot(sub(b, a), axis);
    if height.abs() <= EPS || norm(cross(sub(b, a), axis)) > EPS || (sweep - other).abs() > EPS {
        return None;
    }
    let ends = if height > 0. { [a, b] } else { [b, a] };
    for edge in seams {
        let data = &mesh["chamfer_edges"][edge];
        let p = V3::deserialize(&data["start"]).ok()?;
        let q = V3::deserialize(&data["end"]).ok()?;
        let [p, q] = if dot(sub(q, p), axis) > 0. {
            [p, q]
        } else {
            [q, p]
        };
        if norm(cross(sub(q, p), axis)) > EPS
            || dot(sub(p, ends[0]), axis).abs() > EPS
            || dot(sub(q, ends[1]), axis).abs() > EPS
        {
            return None;
        }
    }
    let area = radius * sweep * height.abs();
    ((face["area"].as_f64()? - area).abs() <= area * 1e-6).then_some(Sector {
        ends,
        radius,
        sweep,
        seams,
    })
}

/// Complete cylindrical wall sectors along the setup axis. A recognized
/// bore's pilot is not a Finish walls target, even beside a split seat.
pub fn split_cylinders(part: &Part, axis: V3) -> BTreeMap<usize, AngularPatch> {
    cylinders(&part.analysis, &part.mesh, axis)
}

fn cylinders(analysis: &Value, mesh: &Value, axis: V3) -> BTreeMap<usize, AngularPatch> {
    let Some(axis) = unit(axis) else {
        return BTreeMap::new();
    };
    let mut sectors: BTreeMap<_, _> = analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["kind"] == "cylinder")
        .filter_map(|f| Some((f["id"].as_u64()? as usize, sector(f, mesh, axis)?)))
        .collect();
    if sectors.len() < 2 {
        return BTreeMap::new();
    }
    for f in analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["family"] == "holes")
    {
        let record = &f["record"];
        let mouth = crate::plan::opposed::facing_entry(record, axis);
        let entry = V3::deserialize(&mouth["axis"])
            .ok()
            .is_some_and(|v| dot(v, axis) < -0.999999);
        let steps = crate::plan::steps_of(mouth).unwrap_or_default();
        for id in f["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
        {
            let id = id as usize;
            if let Some(s) = sectors.get(&id)
                && (!entry
                    || !crate::plan::opposed::owns_wall(record, axis, id as u64, 2. * s.radius)
                    || !steps
                        .iter()
                        .any(|(d, _)| (2. * s.radius - d).abs() <= 0.001))
            {
                sectors.remove(&id);
            }
        }
    }
    let mut result = BTreeMap::new();
    for ids in rings(&mesh["edge_face_ids"], |i, a, b| {
        [a, b]
            .iter()
            .all(|id| sectors.get(id).is_some_and(|s| s.seams.contains(&i)))
    }) {
        let group = ids[0];
        let reference = &sectors[&group];
        let full = ids.iter().map(|i| sectors[i].sweep).sum::<f64>();
        if (full - std::f64::consts::TAU).abs() > EPS
            || !ids.iter().all(|id| {
                let s = &sectors[id];
                (s.radius - reference.radius).abs() <= EPS
                    && s.ends
                        .iter()
                        .zip(reference.ends)
                        .all(|(&a, b)| dist(a, b) <= EPS)
            })
        {
            continue;
        }
        for id in ids {
            result.insert(
                id,
                AngularPatch {
                    group,
                    degrees: sectors[&id].sweep.to_degrees(),
                },
            );
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cylinders_require_axial_seams_matching_end_circles_and_a_whole_stage() {
        // Two sectors of a radius-three cylinder from X4 to X10. One
        // quarter and its complementary three quarters share both seams.
        let axis = [1., 0., 0.];
        let sweeps = [
            std::f64::consts::FRAC_PI_2,
            3. * std::f64::consts::FRAC_PI_2,
        ];
        let faces = [0, 1].map(|i| {
            json!({
                "id":i, "kind":"cylinder", "radius":3., "area":18.*sweeps[i]
            })
        });
        let rim = |x, y, z, sweep| {
            json!({
                "start":[x,y,z], "circle":{"center":[x,0.,0.],"axis":axis,"sweep":sweep}
            })
        };
        let model = json!({"faces":faces});
        let mesh = json!({
            "face_wires":[[[[0,true],[1,true],[2,false],[3,false]]],
                          [[[4,true],[3,true],[5,false],[1,false]]]],
            "edge_face_ids":[[0,2],[0,1],[0,3],[1,0],[1,2],[1,3]],
            "chamfer_edges":[rim(4.,3.,0.,sweeps[0]),
                {"start":[4.,0.,3.],"end":[10.,0.,3.],"circle":null},
                rim(10.,3.,0.,sweeps[0]),
                {"start":[4.,3.,0.],"end":[10.,3.,0.],"circle":null},
                rim(4.,0.,3.,sweeps[1]),rim(10.,0.,3.,sweeps[1])]
        });
        let groups = cylinders(&model, &mesh, axis);
        assert_eq!(groups[&0].degrees, 90.);
        assert_eq!(groups[&1].degrees, 270.);
        assert_eq!(groups[&0].group, groups[&1].group);
        assert!(cylinders(&model, &mesh, [0., 0., 1.]).is_empty());
        for (path, value) in [
            // Ellipses have no analytic circle entry.
            ("/chamfer_edges/0", Value::Null),
            ("/chamfer_edges/0/circle/center/0", json!(4.01)),
            ("/chamfer_edges/0/circle/center/1", json!(0.01)),
            ("/edge_face_ids/1", json!([0, 2])),
            (
                "/face_wires/0",
                json!([[[0, true], [1, true], [2, false], [3, false]], [[6, true]]]),
            ),
        ] {
            let mut interrupted = mesh.clone();
            *interrupted.pointer_mut(path).unwrap() = value;
            assert!(cylinders(&model, &interrupted, axis).is_empty(), "{path}");
        }
        let mut seat = model;
        seat["features"] = json!([{"family":"holes", "faces":[0,1],
            "record":{"axis":[-1.,0.,0.],"diameter":4.,"cbore":{"diameter":6.,"depth":6.}}}]);
        assert_eq!(cylinders(&seat, &mesh, axis).len(), 2);
        assert!(cylinders(&seat, &mesh, [-1., 0., 0.]).is_empty());
        // The same split wall belongs to the reverse entry only, even
        // with a seat of equal diameter on the primary side.
        let mut opposed = seat.clone();
        opposed["features"][0]["record"]["reverse_entry"] = json!({
            "axis":[1.,0.,0.],"faces":[0,1],"outer_steps":[{"diameter":6.,"depth":6.}]
        });
        assert!(cylinders(&opposed, &mesh, axis).is_empty());
        assert_eq!(cylinders(&opposed, &mesh, [-1., 0., 0.]).len(), 2);
        seat["features"][0]["record"]["cbore"] = json!({"diameter":8.,"depth":6.});
        assert!(cylinders(&seat, &mesh, axis).is_empty());
    }

    #[test]
    fn split_countersinks_require_the_same_complete_connected_frustum() {
        // A 3-4-5 profile gives a 25π lateral area. The first seat is
        // quartered on one side only. A second seat shares the same axis.
        let area = 25. * std::f64::consts::PI;
        let faces = [0, 1, 2, 3, 4]
            .map(|id| json!({"id":id,"kind":"cone","area":area * [0.25,0.5,0.25,0.5,0.5][id]}));
        let features = [0, 1, 2, 3, 4].map(|id| {
            json!({
                "family":"countersinks", "faces":[id], "record":{
                    "axis":[0,0,-1],"location":[0,0,if id < 3 {0} else {-10}],
                    "major_diameter":8,"drill_diameter":2,"depth":4,
                    "included_angle":2.*chipwise_trig::atan(0.75).to_degrees()
                }
            })
        });
        let model = json!({"features":features,"faces":faces});
        let seams = json!([[0, 1], [1, 2], [2, 0], [3, 4], [4, 3]]);
        let found = groups(&model, &seams);
        assert_eq!(found.len(), 5);
        for (id, angle) in [90., 180., 90., 180., 180.].into_iter().enumerate() {
            assert_eq!(found[&id].group, if id < 3 { 0 } else { 3 });
            assert!((found[&id].degrees - angle).abs() < 1e-9);
        }
        // Omitting one seam leaves an open chain even at equal total area.
        assert!(groups(&model, &json!([[0, 1], [1, 2]])).is_empty());
        for (field, value) in [
            ("included_angle", json!(90)),
            ("location", json!([0, 0, 1])),
            ("depth", json!(4.1)),
            ("axis", json!([0, 0, 1])),
        ] {
            let mut changed = model.clone();
            changed["features"][1]["record"][field] = value;
            assert_eq!(groups(&changed, &seams).len(), 2);
        }
        let mut clipped = model.clone();
        clipped["faces"][2]["area"] = json!(area * 0.23);
        assert_eq!(groups(&clipped, &seams).len(), 2);
        let selected = json!({"faces":&faces[3..], "features":&features[3..]});
        assert_eq!(groups(&selected, &seams)[&4].group, 3);
    }
}
