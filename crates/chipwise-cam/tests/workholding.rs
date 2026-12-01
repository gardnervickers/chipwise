use chipwise_cam::{Job, Planner, Workholding, analyse_step, plan};
use serde_json::json;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

#[test]
fn job_workholding_defaults_to_visible_vise_and_explicit_modes_remove_its_limit() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        setups: vec![Default::default()],
        ..Job::default()
    };
    let checked = plan(&part, job).unwrap();
    assert_eq!(
        checked.plan["job_settings"]["workholding"],
        json!({"value":"vise","source":"auto"})
    );
    let setup = &checked.plan["setups"][0];
    assert_eq!(
        setup["workholding"],
        checked.plan["job_settings"]["workholding"]
    );
    assert_eq!(setup["vise"]["gripDepth"], 6.);
    assert_eq!(setup["vise"]["gripDepthSource"], "auto");
    let fixtures = setup["fixtures"].as_array().unwrap();
    assert_eq!(
        fixtures
            .iter()
            .filter(|item| item["kind"] == "vise")
            .count(),
        2
    );
    assert_eq!(
        fixtures.iter().filter(|item| item["kind"] == "box").count(),
        2
    );
    assert_eq!(setup["parallels"], true);
    assert_eq!(
        setup["vise_lowest_side_z"]["value"],
        setup["stock"]["min"][2].as_f64().unwrap() + 7.
    );

    let mut job = checked.job;
    job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":6.}})).unwrap();
    let mut planner = Planner::default();
    for (mode, value) in [
        (Workholding::None, "none"),
        (Workholding::Clamps, "clamps"),
        (Workholding::Plate, "plate"),
    ] {
        job.workholding = Some(mode);
        assert_eq!(serde_json::to_value(&job).unwrap()["workholding"], value);
        let changed = planner.plan_preview(&part, job.clone()).unwrap();
        let setup = &changed.plan["setups"][0];
        assert_eq!(setup["workholding"], json!({"value":value,"source":"job"}));
        assert!(setup["vise"].is_null() && setup["vise_lowest_side_z"].is_null());
        assert_eq!(setup["fixtures"], json!([]));
    }
}
