use chipwise_cam::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};
use chipwise_geom::Vec3;
use chipwise_stockview::DexelStock;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::json;

#[path = "support/wavefront.rs"]
mod wavefront;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");

#[test]
fn default_coupon_facing_leaves_a_cutting_skin_for_the_flat_finish() {
    for (sample, step) in [("pocket", POCKET), ("profile", PROFILE)] {
        let part = analyse_step(step).unwrap();
        // Only the facing and the top face's finish run.
        let mut job = Planner::default()
            .plan_preview_with_registry(
                &part,
                chipwise_cam::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        for operation in &mut job.operations {
            operation.enabled = operation.kind == "facing"
                || operation.kind == "flat_finish" && operation.name.starts_with("Finish top face");
        }
        let planned = Planner::default()
            .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
            .unwrap();
        let setup = &planned.plan["setups"][0];
        let targets = setup["operations"].as_array().unwrap();
        let facing = targets.iter().find(|op| op["kind"] == "facing").unwrap();
        let finish = targets
            .iter()
            .find(|op| op["kind"] == "flat_finish" && op["top_face"] == true)
            .unwrap();
        let face_z = finish["flat_levels"][0]["z"].as_f64().unwrap();
        let floor = facing["params"]["floor_z_mm"]["value"].as_f64().unwrap();
        assert!((floor - face_z - 0.2).abs() < 1e-9, "{sample}: {facing}");
        assert_eq!(facing["params"]["bottom_allowance_mm"]["value"], 0.2);
        assert_eq!(finish["status"], "planned", "{sample}: {finish}");
        let id = finish["id"].as_str().unwrap();
        let path = planned.programs[0]
            .toolpaths
            .iter()
            .find(|path| path.op.0 == id)
            .unwrap();
        let stock = DexelStock::behind(planned.committed_stock().unwrap().as_ref()).unwrap();
        let history = stock.history();
        let removal = history.iter().find(|record| record.op.0 == id).unwrap();
        assert!(removal.removed_mm3 > 0.0, "{sample}: {removal:?}");

        let model_z = setup["origin_model"][2].as_f64().unwrap() + face_z;
        let cuts = path.spans.iter().flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        });
        let cutting_length: f64 = cuts
            .filter(|cut| {
                cut.kind == MoveKind::Cut
                    && (cut.curve.start().z - model_z).abs() < 1e-6
                    && (cut.curve.end().z - model_z).abs() < 1e-6
            })
            .map(|cut| {
                let length = cut.curve.length();
                let samples = length.ceil().max(1.0) as usize;
                let step = length / samples as f64;
                let probes: Vec<_> = (0..samples)
                    .map(|i| cut.curve.point_at((i as f64 + 0.5) * step) + Vec3::Z * 0.1)
                    .collect();
                let before = stock.occupied_at_batch(&probes, removal.time_s[0]);
                let after = stock.occupied_at_batch(&probes, removal.time_s[1]);
                before
                    .into_iter()
                    .zip(after)
                    .filter(|(before, after)| {
                        before.as_ref().is_ok_and(|&inside| inside)
                            && after.as_ref().is_ok_and(|&inside| !inside)
                    })
                    .count() as f64
                    * step
            })
            .sum();
        assert!(
            cutting_length > 10.0,
            "{sample}: {cutting_length} mm of stock cut at nominal Z"
        );
    }
}

#[test]
fn facing_allowance_follows_the_enabled_matching_finish_and_preserves_overrides() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let initial = planner
        .outline(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            registry,
        )
        .unwrap();
    let mut job = initial.job;
    let facing = job
        .operations
        .iter()
        .position(|op| op.setup == "top" && op.kind == "facing")
        .unwrap();
    let finish = job
        .operations
        .iter()
        .position(|op| op.setup == "top" && op.name.starts_with("Finish top face"))
        .unwrap();
    let floor = |planned: &chipwise_cam::Planned| {
        planned.job.operations[facing].params["floor_z_mm"]["value"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(job.operations[facing].params["floor_z_mm"]["value"], -0.8);
    job.operations[finish].enabled = false;
    assert_eq!(
        floor(&planner.outline(&part, job.clone(), registry).unwrap()),
        -1.0
    );
    job.operations[finish].enabled = true;
    assert_eq!(
        floor(&planner.outline(&part, job.clone(), registry).unwrap()),
        -0.8
    );

    job.operations[facing]
        .overrides
        .insert("bottom_allowance_mm".into(), json!(0.4));
    job.operations[finish]
        .overrides
        .insert("stepdown_mm".into(), json!(0.4));
    let edited = planner.outline(&part, job, registry).unwrap();
    assert_eq!(floor(&edited), -0.6);
    assert_eq!(
        edited.job.operations[finish].calculated.as_ref().unwrap()["floor_skin_mm"],
        0.4
    );

    let mut job = edited.job;
    job.operations[finish].enabled = false;
    job.operations[facing].overrides.clear();
    let target = edited.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == job.operations[facing].id)
        .unwrap();
    let ra_finish_id = "4121e2ea-7c4a-4bcc-8fa9-4a7cba3298ad";
    let mut ra_finish = job.operations[facing].clone();
    ra_finish.id = ra_finish_id.into();
    ra_finish.order = ra_finish.order.map(|order| order + 1);
    ra_finish
        .overrides
        .insert("surface_finish_ra".into(), json!(0.8));
    ra_finish.targets = Some(OperationTargets {
        faces: serde_json::from_value(target["target_faces"].clone()).unwrap(),
        ..OperationTargets::default()
    });
    job.operations.push(ra_finish);
    let edited = planner.outline(&part, job, registry).unwrap();
    assert_eq!(floor(&edited), -0.8);
    let ra_finish = edited
        .job
        .operations
        .iter()
        .find(|op| op.id == ra_finish_id)
        .unwrap();
    assert_eq!(ra_finish.params["floor_z_mm"]["value"], -1.0);
}
