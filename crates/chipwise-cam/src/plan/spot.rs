//! A spot starts at the outer rim of a widening entry. The bore record
//! often ends at the narrow end of a small edge break. Only a recognized
//! countersink supplies a larger target diameter and a required point angle.

use super::*;
use haecceity::geom::dist;

#[derive(Default)]
pub(super) struct Openings<'a> {
    // A stepped or through hole can have a different rim at each stage.
    levels: HashMap<&'a str, Vec<(f64, f64)>>,
}

struct Trim<'a> {
    center: V3,
    radius: f64,
    bore: Option<&'a str>,
}

impl<'a> Openings<'a> {
    pub(super) fn new(
        mesh: Option<&Value>,
        faces: &HashMap<u64, &Value>,
        features: &'a [Value],
        project: impl Fn(V3) -> V3,
    ) -> Self {
        let Some(mesh) = mesh else {
            return Self::default();
        };
        let mut walls = HashMap::new();
        for feature in features
            .iter()
            .filter(|f| f["family"] == HOLE_FEATURE_FAMILY)
        {
            let Some(key) = feature["id"].as_str() else {
                continue;
            };
            for id in feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
            {
                if faces.get(&id).is_some_and(|f| f["kind"] == "cylinder") {
                    walls.insert(id, key);
                }
            }
        }
        // Use the exact circular trims, including split arcs. A nearby
        // unrelated cone cannot change the origin of a spot.
        let mut cones = HashMap::<u64, Vec<Trim>>::new();
        let incidence = mesh["edge_face_ids"].as_array().into_iter().flatten();
        for (edge, ids) in incidence.enumerate() {
            let Some(ids) = ids.as_array() else { continue };
            let owners = ids.iter().filter_map(Value::as_u64);
            for cone in owners
                .clone()
                .filter(|id| faces.get(id).is_some_and(|f| f["kind"] == "cone"))
            {
                let arc = &mesh["chamfer_edges"][edge];
                let (Ok(center), Ok(start)) = (v3(&arc["circle"]["center"]), v3(&arc["start"]))
                else {
                    continue;
                };
                cones.entry(cone).or_default().push(Trim {
                    center: project(center),
                    radius: dist(center, start),
                    bore: owners.clone().find_map(|id| walls.get(&id).copied()),
                });
            }
        }
        let mut openings = Self::default();
        for arcs in cones.values() {
            for base in arcs {
                let Some(key) = base.bore else { continue };
                let [x, y, z] = base.center;
                for rim in arcs {
                    let [u, v, top] = rim.center;
                    if top > z
                        && rim.radius > base.radius
                        && chipwise_trig::hypot(u - x, v - y) <= (top - z) * AXIS_TOLERANCE
                    {
                        openings.levels.entry(key).or_default().push((r(z), r(top)));
                    }
                }
            }
        }
        openings
    }

    fn top(&self, feature: &Value, base: f64) -> f64 {
        feature
            .as_str()
            .and_then(|id| self.levels.get(id))
            .into_iter()
            .flatten()
            .filter(|(z, _)| (z - base).abs() <= LEVEL_EPS)
            .map(|&(_, rim)| rim)
            .fold(base, f64::max)
    }

    pub(super) fn spots(&self, holes: &[Value]) -> Vec<Value> {
        struct Group<'a> {
            z: f64,
            centers: Vec<&'a Value>,
            features: Vec<&'a Value>,
        }
        let mut spots = Vec::new();
        for hole in holes {
            let seat = &hole["seat"];
            let Some(base) = hole["bore_top_z"]
                .as_f64()
                .or_else(|| hole["top_z"].as_f64())
            else {
                continue;
            };
            let Some(diameter) = seat["diameter"]
                .as_f64()
                .or_else(|| hole["diameter"].as_f64())
            else {
                continue;
            };
            // Equal bores can have different entrances. Keep the drill group
            // intact and only split the spots that need different levels.
            let mut groups: Vec<Group> = Vec::new();
            for (i, center) in hole["centers"].as_array().into_iter().flatten().enumerate() {
                let feature = &hole["features"][i];
                let z = seat["top_z"]
                    .as_f64()
                    .unwrap_or_else(|| self.top(feature, base));
                if let Some(group) = groups.iter_mut().find(|group| group.z == z) {
                    group.centers.push(center);
                    group.features.push(feature);
                } else {
                    groups.push(Group {
                        z,
                        centers: vec![center],
                        features: vec![feature],
                    });
                }
            }
            for Group {
                z,
                centers,
                features,
            } in groups
            {
                let mut spot = json!({
                    "kind": strategy_targets::SPOT, "target_key": format!("spot-{z}-{diameter}"),
                    "diameter":diameter, "top_z":z, "bottom_z":hole["bottom_z"],
                    "centers": centers, "features": features,
                });
                // A plain spot has no tip depth until its tool is bound.
                if let Some(angle) = seat["included_angle"].as_f64() {
                    spot["included_angle"] = json!(angle);
                    let depth = chipwise_ops_prismatic::holes::point_height(
                        diameter,
                        Some(angle.to_radians()),
                    );
                    spot["depth_z"] = json!(r(z - depth));
                }
                if hole["thread"]["optional_thread"] == false {
                    spot["thread"] = hole["thread"].clone();
                }
                spots.push(spot);
            }
        }
        spots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_bores_keep_their_own_entry_rims_and_reverse_independently() {
        // Two Ø4 holes start at X10. One opens out through a split cone
        // to X10.6. A second flare is at its far end. The other hole has
        // a nearby but unconnected cone, and a contracting drill point.
        let features = [
            json!({"family":"holes","id":"a","faces":[0]}),
            json!({"family":"holes","id":"b","faces":[1]}),
        ];
        let cylinder = json!({"kind":"cylinder"});
        let cone = json!({"kind":"cone"});
        let faces = HashMap::from([
            (0, &cylinder),
            (1, &cylinder),
            (2, &cone),
            (3, &cone),
            (4, &cone),
            (5, &cone),
        ]);
        let arc = |x, y, r: f64| {
            json!({
                "circle":{"center":[x,y,1.]}, "start":[x,y+r,1.]
            })
        };
        let mesh = json!({
            "edge_face_ids":[[0,2],[0,2],[2,6],[2,6],[3,0],[3,7],[4,6],[4,7],[1,5],[5,6]],
            "chamfer_edges":[
                arc(10.,3.,2.),arc(10.,3.,2.),arc(10.6,3.,2.3),arc(10.6,3.,2.3),
                arc(0.,3.,2.),arc(-0.2,3.,2.5),
                arc(10.,8.,2.),arc(11.,8.,3.),
                arc(10.,8.,2.),arc(10.6,8.,1.)
            ],
        });
        let index = |sign: f64| {
            Openings::new(Some(&mesh), &faces, &features, |[x, y, z]| {
                [y, sign * z, sign * x - 12.]
            })
        };
        let bores = [json!({
            "features":["a","b"], "centers":[[3.,1.],[8.,1.]],
            "diameter":4., "top_z":-2., "bottom_z":-12.
        })];
        let spots = index(1.).spots(&bores);
        assert_eq!(spots.len(), 2);
        assert_eq!(spots[0]["features"], json!(["a"]));
        assert_eq!(spots[0]["centers"], json!([[3., 1.]]));
        assert_eq!(spots[0]["top_z"], -1.4);
        assert_eq!(spots[0]["diameter"], 4.);
        assert!(spots[0].get("included_angle").is_none());
        assert_eq!(spots[1]["features"], json!(["b"]));
        assert_eq!(spots[1]["top_z"], -2.);
        assert_eq!(index(-1.).top(&json!("a"), -12.), -11.8);
        assert_eq!(index(1.).top(&json!("a"), -8.), -8.);
        assert_eq!(Openings::default().spots(&bores).len(), 1);
    }
}
