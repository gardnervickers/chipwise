use super::*;
use crate::{analyse_step, engine::environment::part_mesh};
use chipwise_geom::Point3;

#[test]
fn through_bore_has_two_curved_rims_across_the_cylindrical_seam() {
    let part = analyse_step(include_bytes!(
        "../../../../../../cam/fixtures/coupons/bar-cross-bore.step"
    ))
    .unwrap();
    let mesh = part_mesh(&part).unwrap();
    let rims: Vec<_> = mesh
        .faces()
        .iter()
        .flat_map(|face| mesh.opening_rims(&[face.id]))
        .collect();
    assert_eq!(rims.len(), 2);
    for rim in rims {
        assert!(!rim.planar);
        assert!(rim.normal.get().y.abs() > 0.99);
        let vertices = rim.vertices.clone();
        let patch = bridge(rim, &part, 0.01, &|| false).unwrap();
        assert_eq!(&patch.vertices[..vertices.len()], vertices);
        assert!(patch.vertices.len() > vertices.len());
        let error = |p: Point3| (chipwise_trig::hypot(p.y, p.z) - 6.).abs();
        for &v in &patch.vertices {
            assert!(error(v) < 1e-5, "off cylinder at {v:?}");
        }
        for t in patch.triangles {
            let [a, b, c] = t.map(|i| patch.vertices[i as usize]);
            for p in [(a + b + c) / 3., (a + b) / 2., (b + c) / 2., (c + a) / 2.] {
                assert!(error(p) < 0.011, "chord deviates at {p:?} by {}", error(p));
            }
        }
    }
}

#[test]
fn a_closed_trim_is_a_continuous_drive_face_without_changing_the_stock_model() {
    use chipwise_geom::region::restrict_faces;
    let part = analyse_step(include_bytes!(
        "../../../../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let mesh = part_mesh(&part).unwrap();
    let rim = mesh
        .faces()
        .iter()
        .flat_map(|face| mesh.opening_rims(&[face.id]))
        .find(|r| r.normal.get().z > 0.99)
        .unwrap();
    let top = rim.owners[0];
    let patch = bridge(rim, &part, 0.05, &|| false).unwrap();
    let drive = SurfacePatch::drive_mesh(&[patch], &mesh).unwrap();
    let boundary = |m: &chipwise_geom::TriMesh| {
        let face = restrict_faces(m, &[top]).materialize(m).unwrap();
        face.boundary_edges().len()
    };
    // The only open edges on the drive face are the four outside edges.
    assert_eq!(boundary(&drive), 4);
    assert!(boundary(&mesh) > 4);
    assert!(mesh.is_closed());
}

#[test]
fn toggling_machine_over_openings_replans_real_strokes_and_restores_the_same_path() {
    use crate::{Job, OperationTargets, Planner, intent::Target};
    use chipwise_toolpath::{MoveKind, Span};
    use serde_json::json;
    let part = analyse_step(include_bytes!(
        "../../../../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let mesh = part_mesh(&part).unwrap();
    let top = mesh
        .faces()
        .iter()
        .flat_map(|face| mesh.opening_rims(&[face.id]))
        .find(|r| r.normal.get().z > 0.99)
        .unwrap()
        .owners[0];
    let mut job: Job = serde_json::from_value(json!({
        "machine":"generic-mill","material":"aluminum",
        "stock":{"kind":"relative","xMin":0,"xMax":0,"yMin":0,"yMax":0,"zMin":0,"zMax":0},
        "setups":[{"id":"top","fixture":"none"}]
    }))
    .unwrap();
    let id = job
        .add_operation(
            "parallel",
            "top",
            OperationTargets {
                faces: vec![u64::from(top.0)],
                ..Default::default()
            },
            None,
            json!({"tool":"bm3","stepover_mm":1.,"pass_angle_deg":0.,"floor_z_mm":-0.1})
                .as_object()
                .unwrap()
                .clone(),
        )
        .unwrap();
    let mut planner = Planner::default();
    let run = |planner: &mut Planner, job: &Job, enabled: bool| {
        let plan = planner.plan_preview(&part, job.clone()).unwrap();
        let outcome = plan
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        let Target::Surface(surface) = &outcome.intent().unwrap().target else {
            panic!()
        };
        assert_eq!(surface.patches.len(), usize::from(enabled));
        let path = plan
            .programs
            .iter()
            .flat_map(|p| &p.toolpaths)
            .find(|p| p.op.0 == id)
            .unwrap();
        let crossed = path.spans.iter().any(|span| {
            let Span::ConstantAxis { moves, .. } = span else {
                return false;
            };
            moves.iter().any(|m| {
                let a = m.curve.start();
                let b = m.curve.end();
                m.kind == MoveKind::Cut
                    && a.x.min(b.x) <= 0.
                    && a.x.max(b.x) >= 0.
                    && a.y.abs() < 1.5
                    && b.y.abs() < 1.5
            })
        });
        assert_eq!(crossed, enabled);
        serde_json::to_vec(path).unwrap()
    };
    let default = run(&mut planner, &job, true);
    let key = "machine_over_openings";
    job.operations[0].overrides.insert(key.into(), json!(false));
    let off = run(&mut planner, &job, false);
    assert!(off == run(&mut Planner::without_plan_reuse(), &job, false));
    job.operations[0].overrides.remove(key);
    assert!(default == run(&mut planner, &job, true));
}
