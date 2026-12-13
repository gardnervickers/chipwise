// Append this test to crates/chipwise-cam/src/engine/holes/tests.rs at f41b927b7.
// Run cargo test -p chipwise-cam --lib portfolio_audit_hole_hand -- --nocapture.
// The authored case changes recognition provenance after STEP import.

#[test]
fn portfolio_audit_hole_hand() {
    let mut part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/holes.step"
    ))
    .unwrap();
    let feature = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["family"] == "holes" && f["record"]["diameter"] == 4.2)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let original = part.analysis["recognized_threads"][&feature].clone();
    assert_ne!(original["left_hand"], true);
    let registry = NextRegistry::production();
    for basis in [original["basis"].as_str().unwrap(), "authored_thread"] {
        let mut recognition = original.clone();
        recognition["basis"] = json!(basis);
        part.analysis["recognized_threads"][&feature] = recognition;
        for (kind, requested_hand) in [
            (OpKind::Thread, "right"),
            (OpKind::Thread, "left"),
            (OpKind::Tap, "left"),
        ] {
            let mut requested = sample_job("holes");
            requested.rigid_tap = kind == OpKind::Tap;
            let mut planner = JobPlanner::default();
            let requested = planner.with_suggested_setups(&part, requested).unwrap();
            let outlined = planner.outline(&part, requested, &registry).unwrap();
            let mut job = outlined.job;
            job.prefs.keep_operation_order = true;
            for op in &mut job.operations {
                op.enabled = op.kind == OpKind::Holes && op.name == "Machine 1 × Ø4.2 mm";
                if op.enabled {
                    op.order = Some(0);
                }
            }
            let id = "5b0c7a52-6f1e-4c2d-9d3a-2e7f1a9c4b61";
            job.operations.push(Operation {
                id: id.into(),
                setup: "top".into(),
                order: Some(1),
                targets: Some(serde_json::from_value(json!({"features":[feature]})).unwrap()),
                overrides: serde_json::from_value(json!({"thread_hand":requested_hand})).unwrap(),
                ..Operation::new(kind)
            });
            let planned = planner
                .plan_preview_with_registry(&part, job, &registry)
                .unwrap();
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|row| row["id"] == id)
                .unwrap();
            eprintln!(
                "portfolio basis={basis} kind={kind} requested={requested_hand} outcome={outcome:?}"
            );
            assert_eq!(outcome["status"], "planned");
            let program = planned
                .programs
                .iter()
                .find(|program| program.setup == "top")
                .unwrap();
            let resolved = planned.plan["setups"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == "top")
                .unwrap();
            let (_, posted) =
                post_hole_job("portfolio-hand-probe", &part, &planned, program, resolved);
            let index = program.toolpaths.iter().position(|p| p.op.0 == id).unwrap();
            let curves: Vec<&str> = posted
                .program
                .move_lines
                .iter()
                .filter(|row| row.operation == index)
                .filter_map(|row| row.lines)
                .flat_map(|range| {
                    posted
                        .program
                        .text
                        .lines()
                        .skip(range.first - 1)
                        .take(range.last - range.first + 1)
                })
                .filter(|line| {
                    line.split_whitespace()
                        .any(|word| matches!(word, "G2" | "G3" | "G33.1"))
                        && line.split_whitespace().any(|word| word.starts_with('Z'))
                })
                .collect();
            eprintln!(
                "portfolio basis={basis} kind={kind} requested={requested_hand} blocks={curves:?}"
            );
            assert!(!curves.is_empty());
        }
    }
}
