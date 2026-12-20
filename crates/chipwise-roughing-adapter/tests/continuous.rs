//! A planner that prices cuts with the chosen feed must replan geometry
//! when it changes, even if only the stamped rates ultimately differ.
use chipwise_cam::{
    Job, Operation, OperationPlanningSource, Planned, Planner, analyse_step, authoring,
    engine::NextRegistry,
    spec::{OpKind, adaptive},
};
use chipwise_roughing_adapter::NativeAdapter;
use chipwise_toolpath::{Feed, MoveKind, Span};
use serde_json::json;

#[test]
fn continuous_replans_a_feed_edit_and_matches_independent_planning() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/pocket.step")).unwrap();
    let mut registry = NextRegistry::with_builtin_strategies();
    registry.register_recorded_strategy(OpKind::Roughing, NativeAdapter, adaptive::LABEL);
    let mut planner = Planner::default();
    const ROUGH: &str = "3c1275d1-1008-407e-ba03-abb216640731";
    let mut op = Operation {
        id: ROUGH.into(),
        setup: "top".into(),
        targets: Some(serde_json::from_value(json!({"faces":[14]})).unwrap()),
        ..Operation::new(OpKind::Roughing)
    };
    op.overrides.insert("tool".into(), json!("em8"));
    op.overrides.insert("feed_mm_min".into(), json!(600.));
    let mut job = Job {
        setups: vec![Default::default()],
        operations: vec![op],
        ..Job::default()
    };
    let plan = |planner: &mut Planner, job: &Job| {
        planner
            .plan_preview_with_registry(&part, job.clone(), &registry)
            .unwrap()
    };
    let source = |planned: &Planned| {
        let result = planned
            .operation_outcomes
            .iter()
            .find(|o| o["id"] == ROUGH)
            .unwrap();
        assert_eq!(result["status"], "planned", "{result:?}");
        result.planning.unwrap().source
    };
    use OperationPlanningSource::{Planned as Computed, Reused};
    assert_eq!(source(&plan(&mut planner, &job)), Computed);
    // Saving an unstamped default must not change its identity.
    authoring::stamp_job(&mut job);
    assert_eq!(job.operations[0].method.as_deref(), Some(adaptive::KIND));
    assert_eq!(source(&plan(&mut planner, &job)), Reused);
    const RETURN: &str = "no_engagement_feed_mm_min";
    for (key, rate) in [
        ("feed_mm_min", Some(660.)),
        ("ramp_mm_min", Some(173.)),
        ("plunge_mm_min", Some(127.)),
        (RETURN, Some(1250.)),
        ("feed_mm_min", Some(720.)),
        (RETURN, Some(480.)),
        (RETURN, None),
    ] {
        let settings = &mut job.operations[0].overrides;
        if let Some(rate) = rate {
            settings.insert(key.into(), json!(rate));
        } else {
            settings.remove(RETURN);
        }
        let cutting = settings["feed_mm_min"].as_f64().unwrap();
        let returning = settings
            .get(RETURN)
            .and_then(|v| v.as_f64())
            .unwrap_or(cutting);
        let plunge = settings
            .get("plunge_mm_min")
            .and_then(|v| v.as_f64())
            .unwrap_or(150.);
        let edited = plan(&mut planner, &job);
        assert_eq!(source(&edited), Computed, "{key}");
        let path = edited
            .programs
            .iter()
            .flat_map(|setup| &setup.toolpaths)
            .find(|path| path.op.0 == ROUGH)
            .unwrap();
        let moves = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten();
        let mut cut = false;
        let mut level_link = false;
        let mut landing = false;
        for m in moves {
            match m.kind {
                MoveKind::Cut => cut = true,
                MoveKind::Retract => {}
                MoveKind::Link if m.curve.end().z < m.curve.start().z => {
                    // The cleared portion of the descent keeps the cutting rate.
                    // The final approach keeps the independently edited plunge.
                    if m.feed == Feed::PerMinute(plunge) {
                        landing = true;
                        continue;
                    }
                }
                MoveKind::Link if m.feed == Feed::PerMinute(returning) => {
                    assert_eq!(m.curve.start().z, m.curve.end().z);
                    level_link = true;
                    continue;
                }
                MoveKind::Link => {}
                _ => continue,
            }
            assert_eq!(m.feed, Feed::PerMinute(cutting), "{m:?}");
        }
        assert!(cut && level_link && landing, "{cut} {level_link} {landing}");
        let repeat = plan(&mut planner, &job);
        assert_eq!(source(&repeat), Reused);
        let fresh = plan(&mut Planner::without_plan_reuse(), &job);
        let expected = serde_json::to_vec(&fresh).unwrap();
        assert!(serde_json::to_vec(&edited).unwrap() == expected);
        assert!(serde_json::to_vec(&repeat).unwrap() == expected);
    }
}
