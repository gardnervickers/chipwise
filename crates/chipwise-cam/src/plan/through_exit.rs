//! A local exit may be well above the setup's lowest point. Only the
//! diagnostic uses this test. Breakthrough still uses the full part mesh.
use super::*;
use haecceity::geom::dist;

impl Context<'_> {
    /// A complete inner wire of a plane facing out along the hole axis,
    /// trimmed directly by the pilot walls. Use the imported arcs, including
    /// seams. A clear column alone would also accept a far-side enlargement.
    pub(super) fn plain_exit(&self, feature: &Value, exit: V3, axis: V3, radius: f64) -> bool {
        let Some(mesh) = self.mesh.filter(|_| self.triangles.is_some()) else {
            return false;
        };
        let Some(walls) = feature["faces"].as_array() else {
            return false;
        };
        let edge = |item: &Value| -> Option<&Value> {
            mesh["chamfer_edges"].get(item[0].as_u64()? as usize)
        };
        let arc = |item: &Value| -> Option<f64> {
            let edge = edge(item)?;
            let circle = &edge["circle"];
            let center = v3(&circle["center"]).ok()?;
            if dist(center, exit) > LEVEL_EPS
                || (dist(v3(&edge["start"]).ok()?, center) - radius).abs() > LEVEL_EPS
            {
                return None;
            }
            let pilot = edge["sides"].as_array()?.iter().any(|side| {
                walls.contains(&side["wall"])
                    && side["wall"]
                        .as_u64()
                        .and_then(|id| self.faces.get(&id))
                        .is_some_and(|face| face["kind"] == "cylinder")
                    && v3(&side["top_normal"]).is_ok_and(|n| dot(n, axis) > 1. - AXIS_TOLERANCE)
            });
            pilot.then_some(circle["sweep"].as_f64()?.abs())
        };
        self.faces.iter().any(|(&id, face)| {
            if face["kind"] != "plane" {
                return false;
            }
            let Some((outer, inner)) = mesh["face_wires"][id as usize]
                .as_array()
                .and_then(|wires| wires.split_first())
            else {
                return false;
            };
            let rim = inner.iter().any(|wire| {
                wire.as_array().is_some_and(|edges| {
                    edges
                        .iter()
                        .map(arc)
                        .sum::<Option<f64>>()
                        .is_some_and(|sweep| {
                            (sweep - std::f64::consts::TAU).abs() <= AXIS_TOLERANCE
                        })
                })
            });
            // A counterbore floor has the same pilot rim, but its outer
            // boundary turns into a concentric wall. Keep unknown trims visible.
            rim && outer.as_array().is_some_and(|edges| {
                !edges.is_empty()
                    && edges.iter().all(|item| {
                        let Some(circle) = edge(item).and_then(|e| e.get("circle")) else {
                            return false;
                        };
                        circle.is_null()
                            || v3(&circle["center"]).is_ok_and(|c| dist(c, exit) > LEVEL_EPS)
                    })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reversed_hole_through_a_low_step_ends_at_its_own_face() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/step-holes.step"
        ))
        .unwrap();
        let options = Options {
            setups: vec![Setup {
                axes: crate::SetupAxes::facing("bottom").unwrap(),
                ..Setup::default()
            }],
            top_stock: 0.,
            ..Options::default()
        };
        let doc = plan(&part.analysis, Some(&part.mesh), &options).unwrap();
        let op = doc["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["kind"] == "holes" && op["diameter"] == 6.)
            .unwrap();
        assert_eq!(op["bottom_z"], -4.);
        assert_eq!(op["exit_clear_mm"], Value::Null);
        assert!(
            doc["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["code"] != "through_hole_short"),
            "{}",
            doc["warnings"]
        );
    }

    // A plate with its front at Y=10, an entry counterbore down to Y=7
    // and a split pilot opening at Y=3. Other material extends to Y=-20.
    fn flange() -> Value {
        let arc = |x: f64, wall: u64| {
            json!({
                "start":[x,3.,0.], "circle":{"center":[0.,3.,0.], "sweep":std::f64::consts::PI},
                "sides":[{"wall":wall, "top_normal":[0.,-1.,0.]}]
            })
        };
        json!({
            "face_wires":[null,null,[[[2,true]],[[0,true],[1,true]]]],
            "chamfer_edges":[arc(-2.,0),arc(2.,1),{"circle":{"center":[5.,3.,0.]}}]
        })
    }

    fn check(mesh: &Value, triangles: &[Tri], warning: bool) -> Option<f64> {
        let stock = Bounds {
            min: [-10., -20., -10.],
            max: [10., 10., 10.],
        };
        let frame = Frame::new(face_rows("back"), stock, stock, stock, Origin::default());
        let feature = json!({"id":"pilot", "faces":[0,1],
            "record":{"axis":[0.,-1.,0.],"location":[0.,10.,0.],"diameter":4.,
                "depth":4.,"bottom":"through","cbore":{"diameter":7.,"depth":3.}}});
        let plane = json!({"kind":"plane"});
        let wall = json!({"kind":"cylinder"});
        let cx = Context {
            frames: &HashMap::from([("back", frame)]),
            preferred: &["back"],
            triangles: Some(triangles),
            deflection: 0.,
            mesh: Some(mesh),
            faces: &HashMap::from([(0, &wall), (1, &wall), (2, &plane)]),
            part_faces: &HashMap::from([("back", -30.)]),
            all_features: &[],
        };
        let (_, hole, warnings) = hole_geometry(&feature, &cx, None, false).unwrap().unwrap();
        assert_eq!((hole.bore_top_z, hole.bottom_z), (-3., -7.));
        assert_eq!(warnings.len(), usize::from(warning), "{warnings:?}");
        if let Some(w) = warnings.first() {
            assert_eq!(w.code, Code::ThroughHoleShort);
            assert_eq!(w.target, crate::WarningTarget::Feature("pilot".into()));
            assert_eq!(w.message.contains("breakthrough"), !triangles.is_empty());
            assert!(!w.message.contains("short"));
        }
        hole.exit_clear.unwrap()
    }

    #[test]
    fn a_split_exit_rim_still_respects_material_below_it() {
        assert_eq!(check(&flange(), &[], false), None);
        let bridge = [[-4., 2., -4.], [4., 2., -4.], [0., 2., 4.]];
        assert_eq!(check(&flange(), &[bridge], true), Some(1.));
    }

    #[test]
    fn a_clear_column_does_not_resolve_a_far_seat_or_a_partial_exit() {
        let mut counterbore = flange();
        counterbore["chamfer_edges"][2]["circle"]["center"] = json!([0., 3., 0.]);
        assert_eq!(check(&counterbore, &[], true), None);
        let mut partial = flange();
        partial["face_wires"][2][1] = json!([[0, true]]);
        assert_eq!(check(&partial, &[], true), None);
        let mut chamfer = flange();
        chamfer["chamfer_edges"][1]["sides"] = json!([]);
        assert_eq!(check(&chamfer, &[], true), None);
        let mut curved = flange();
        curved["chamfer_edges"][0] = Value::Null;
        assert_eq!(check(&curved, &[], true), None);
        assert_eq!(check(&Value::Null, &[], true), None);
    }
}
