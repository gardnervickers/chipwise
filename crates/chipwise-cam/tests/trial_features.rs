use camlib::motion::MoveKind;
use chipwise_cam::{Job, analyse_step, plan};
use serde_json::Value;

#[test]
fn bracket_slot_and_modeled_chamfers_cut_or_have_named_readiness_notes() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    assert!(
        baseline.export.eligible,
        "{:?}",
        baseline.export.blocking_reasons
    );

    let ops = baseline.plan["setups"][0]["operations"].as_array().unwrap();
    let slot = ops
        .iter()
        .find(|op| op["kind"] == "slot" && op["width"] == 6.)
        .unwrap();
    let chamfer = ops
        .iter()
        .find(|op| op["kind"] == "edge_chamfer" && op["modeled"] == true)
        .unwrap();
    let pocket = ops
        .iter()
        .find(|op| op["kind"] == "flat_finish" && op["sharp_pocket"]["width"] == 12.)
        .unwrap();
    assert_eq!(pocket["target_faces"], serde_json::json!([6]));
    let pocket_id = pocket["id"].as_str().unwrap();
    let planned_pocket = baseline
        .job
        .operations
        .iter()
        .find(|op| op.id == pocket_id)
        .unwrap();
    assert_eq!(
        planned_pocket.calculated.as_ref().unwrap()["effective"]["tool"],
        "em4"
    );
    assert_eq!(chamfer["width"], 1.);
    let id = |op: &Value| op["id"].as_str().unwrap().to_string();
    let slot_id = id(slot);
    let chamfer_id = id(chamfer);
    let floor = slot["floor_z"].as_f64().unwrap();
    let motions = &baseline.programs[0].motions;
    assert!(motions.iter().any(|motion| {
        motion.operation == pocket_id
            && motion.kind == MoveKind::Cut
            && (motion.curve.end()[2] - pocket["sharp_pocket"]["floor_z"].as_f64().unwrap()).abs()
                < 0.001
    }));
    assert!(motions.iter().any(|move_| move_.operation == slot_id
        && move_.kind == MoveKind::Cut
        && (move_.curve.end()[2] - floor).abs() < 0.001));
    assert!(
        motions
            .iter()
            .any(|move_| move_.operation == chamfer_id && move_.kind == MoveKind::Cut)
    );
    for feature in slot["features"]
        .as_array()
        .unwrap()
        .iter()
        .chain(chamfer["features"].as_array().unwrap())
    {
        assert!(
            !baseline.plan["skipped"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["feature"] == *feature)
        );
    }

    let mut job = baseline.job;
    for op in &mut job.operations {
        op.enabled = op.kind == "facing";
    }
    let inactive = plan(&part, job).unwrap();
    for (op, label) in [
        (slot, "6 mm slot"),
        (chamfer, "Modeled chamfer"),
        (pocket, "Pocket"),
    ] {
        for feature in op["features"].as_array().unwrap() {
            let id = feature.as_str().unwrap();
            assert!(
                inactive.warnings.iter().any(|note| note.contains(label)
                    && note.contains(id)
                    && note.contains("disabled")),
                "{:?}",
                inactive.warnings
            );
            assert!(
                inactive.plan["skipped"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["feature"] == *feature && entry["name"] == label)
            );
        }
    }
}
