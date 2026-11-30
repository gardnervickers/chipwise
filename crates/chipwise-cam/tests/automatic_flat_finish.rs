use camlib::motion::MoveKind;
use chipwise_cam::{Job, Planned, Planner, analyse_step, plan};
use serde_json::json;

fn plunges(plan: &Planned, operation: &str) -> usize {
    plan.programs
        .iter()
        .flat_map(|p| &p.motions)
        .filter(|m| m.operation == operation && m.kind == MoveKind::Plunge)
        .count()
}

#[test]
fn automatic_narrow_floor_finish_reduces_entries_and_honors_authored_directions() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let automatic = plan(&part, Job::default()).unwrap();
    assert!(
        automatic.export.eligible,
        "{:?}",
        automatic.export.blocking_reasons
    );
    assert!(automatic.programs.iter().all(|p| p.posted.is_some()));
    let floors: Vec<_> = automatic
        .job
        .operations
        .iter()
        .filter(|op| op.kind == "flat_finish")
        .collect();
    assert!(
        floors
            .iter()
            .any(|op| op.params["pattern"]["value"] == "parallel")
    );
    let ledge = floors
        .into_iter()
        .filter(|op| op.params["pattern"]["value"] == "offset")
        .min_by_key(|op| plunges(&automatic, &op.id))
        .expect("narrow bracket ledge has contour-parallel automatic passes");
    assert_eq!(ledge.params["pattern"]["source"], "auto");
    let entries = plunges(&automatic, &ledge.id);
    assert!(entries > 0 && entries <= 8);
    let mut planner = Planner::default();
    for (key, value) in [
        ("linking", json!("one-way")),
        ("pattern", json!("parallel")),
        ("pass_angle_deg", json!(90.0)),
        ("cut_direction", json!("conventional")),
    ] {
        let mut job = automatic.job.clone();
        let op = job
            .operations
            .iter_mut()
            .find(|op| op.id == ledge.id)
            .unwrap();
        op.overrides.insert(key.into(), value.clone());
        let preview = planner.plan_preview(&part, job).unwrap();
        let result = preview
            .job
            .operations
            .iter()
            .find(|op| op.id == ledge.id)
            .unwrap();
        assert_eq!(result.status.as_deref(), Some("generated"));
        assert_eq!(result.params["pattern"]["value"], "parallel");
        assert_eq!(result.params[key]["value"], value);
        assert_eq!(result.params[key]["source"], "override");
        if key == "linking" {
            assert!(plunges(&preview, &ledge.id) > 4 * entries);
        }
    }
}
