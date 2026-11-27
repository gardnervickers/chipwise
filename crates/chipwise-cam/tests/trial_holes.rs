use chipwise_cam::{Job, analyse_step, plan};
use chipwise_gcode::contract::{MachineConfig, Severity};

#[test]
fn bracket_blind_m5_holes_are_drilled_and_tapped_and_deep_drills_retract_rapidly() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let planned = plan(&part, Job::default()).unwrap();
    let top = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == "top")
        .unwrap();
    let operations = top["operations"].as_array().unwrap();
    let drill_group = |diameter| {
        operations
            .iter()
            .find(|op| op["kind"] == "holes" && op["diameter"] == diameter)
            .unwrap()
    };
    let m5_pilots = drill_group(4.2);
    let deep_through = drill_group(9.0);
    let tap = operations.iter().find(|op| op["kind"] == "tap").unwrap();
    let spot = operations
        .iter()
        .find(|op| op["kind"] == "spot" && op["features"] == m5_pilots["features"])
        .unwrap();
    let order = |op: &serde_json::Value| {
        operations
            .iter()
            .position(|item| item["id"] == op["id"])
            .unwrap()
    };
    assert!(order(spot) < order(m5_pilots) && order(m5_pilots) < order(tap));
    assert_eq!(m5_pilots["bottom"], "flat");
    assert_eq!(tap["spec"], "M5");
    assert_eq!(tap["through"], false);
    assert_eq!(tap["features"], m5_pilots["features"]);
    assert_eq!(tap["centers"], m5_pilots["centers"]);
    assert_eq!(tap["centers"].as_array().unwrap().len(), 3);

    let job_op = |geometry: &serde_json::Value| {
        planned
            .job
            .operations
            .iter()
            .find(|op| geometry["id"] == op.id)
            .unwrap()
    };
    let m5_params = &job_op(m5_pilots).params;
    assert_eq!(m5_params["hole_entry_z_mm"]["value"], -11.0);
    assert_eq!(m5_params["model_bore_end_z_mm"]["value"], -23.0);
    assert_eq!(m5_params["model_bore_depth_mm"]["value"], 12.0);
    assert_eq!(m5_params["drill_depth_mm"]["value"], 12.0);
    assert_eq!(m5_params["depth_reference"]["value"], "tip");
    assert_eq!(m5_params["peck_mm"]["source"], "calc");
    assert_eq!(m5_params["peck_mm"]["value"], 0.0);
    let deep_params = &job_op(deep_through).params;
    assert_eq!(deep_params["peck_mm"]["source"], "calc");
    assert_eq!(deep_params["peck_mm"]["value"], 9.0);
    assert!(deep_params["drill_depth_mm"]["value"].as_f64().unwrap() > 27.);
    for geometry in [spot, m5_pilots, deep_through, tap] {
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|o| o["id"] == geometry["id"])
            .unwrap();
        assert_eq!(outcome["status"], "generated", "{outcome}");
    }

    let top_program = planned
        .programs
        .iter()
        .find(|setup| setup.setup == "top")
        .unwrap();
    let posted = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&top_program.program, &planned.effective_post_options)
        .unwrap();
    let program = chipwise_gcode::linuxcnc::interpret(
        &posted.text,
        &MachineConfig {
            initial_machine_xyz: top_program.program.initial_position_mm,
            work_offsets: [(top_program.work_offset.clone(), [0.; 3])].into(),
            ..Default::default()
        },
    );
    assert!(program.program_ended, "{:?}", program.diagnostics);
    assert!(
        program
            .diagnostics
            .iter()
            .all(|d| d.severity != Severity::Error),
        "{:?}",
        program.diagnostics
    );
    let operation_segments = |geometry: &serde_json::Value| {
        let id = geometry["id"].as_str().unwrap();
        let mut lines = top_program
            .motions
            .iter()
            .zip(&posted.motion_lines)
            .filter_map(|(motion, lines)| (motion.operation == id).then_some(lines));
        let first = lines.next().unwrap();
        let start = first.first;
        let end = lines.last().unwrap_or(first).last;
        program
            .segments
            .iter()
            .filter(move |segment| (start..=end).contains(&segment.line))
    };

    let pilot_feed_depths: Vec<_> = operation_segments(m5_pilots)
        .filter(|segment| segment.is_feed())
        .map(|segment| segment.end_work[2])
        .collect();
    assert_eq!(pilot_feed_depths, [-23.; 3]);
    assert!(operation_segments(m5_pilots).all(|s| s.end_work[2] >= -23.));

    let tap_feeds: Vec<_> = operation_segments(tap)
        .filter(|segment| segment.cycle.as_deref() == Some("G84") && segment.is_feed())
        .collect();
    assert_eq!(
        tap_feeds.iter().filter(|s| s.end_work[2] == -20.5).count(),
        3
    );
    for segment in tap_feeds {
        assert_eq!(
            segment.feed_mm_min,
            Some((segment.spindle_rpm * 0.8).round())
        );
    }

    for center in deep_through["centers"].as_array().unwrap() {
        let x = center[0].as_f64().unwrap();
        let y = center[1].as_f64().unwrap();
        let vertical: Vec<_> = operation_segments(deep_through)
            .filter(|s| s.start_work[..2] == [x, y] && s.end_work[..2] == [x, y])
            .collect();
        assert!(vertical.iter().filter(|s| s.is_feed()).count() > 1);
        assert!(
            vertical
                .iter()
                .any(|s| s.start_work[2] < 0. && s.end_work[2] == 2.)
        );
        assert!(
            vertical
                .iter()
                .filter(|s| s.start_work[2] < s.end_work[2])
                .all(|s| s.is_rapid())
        );
    }
}
