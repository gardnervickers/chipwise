use camlib::motion::{DrillCycle, Event};
use chipwise_cam::{Job, Planned, Planner, analyse_step, cutting, plan};
use chipwise_gcode::contract::{MachineConfig, Severity};
use serde_json::json;
use std::sync::OnceLock;

fn bracket_plan() -> &'static Planned {
    static PLANNED: OnceLock<Planned> = OnceLock::new();
    PLANNED.get_or_init(|| {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        plan(&part, Job::default()).unwrap()
    })
}

#[test]
fn bracket_blind_m5_holes_are_drilled_and_tapped_and_deep_drills_retract_rapidly() {
    let planned = bracket_plan();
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
    assert_eq!(m5_params["cycle"]["value"], "G81");
    assert_eq!(m5_params["r_plane_z_mm"]["value"], -9.0);
    let deep_params = &job_op(deep_through).params;
    assert_eq!(deep_params["peck_mm"]["source"], "calc");
    assert_eq!(deep_params["peck_mm"]["value"], 9.0);
    assert_eq!(deep_params["cycle"]["value"], "G83");
    let deep_r = deep_through["top_z"].as_f64().unwrap() + 2.;
    assert_eq!(deep_params["r_plane_z_mm"]["value"], deep_r);
    assert_eq!(job_op(tap).params["r_plane_z_mm"]["value"], -9.0);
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
    assert!(
        posted
            .text
            .lines()
            .any(|line| line.contains("G99 G81") && line.contains(" R-9 "))
    );
    assert!(
        posted
            .text
            .lines()
            .any(|line| line.contains("G99 G83") && line.contains(&format!(" R{deep_r} ")))
    );
    assert!(
        posted
            .text
            .lines()
            .any(|line| line.contains("G84 ") && line.contains(" R-9 "))
    );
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
        assert_eq!(segment.feed_mm_min, Some(segment.spindle_rpm * 0.8));
    }

    for center in deep_through["centers"].as_array().unwrap() {
        let x = center[0].as_f64().unwrap();
        let y = center[1].as_f64().unwrap();
        assert!(top_program.program.events.iter().any(|event| matches!(
            event,
            Event::Cycle {
                cycle: DrillCycle::Peck,
                center_mm,
                peck_mm: Some(9.0),
                ..
            } if *center_mm == [x, y]
        )));
        let vertical: Vec<_> = operation_segments(deep_through)
            .filter(|s| s.start_work[..2] == [x, y] && s.end_work[..2] == [x, y])
            .collect();
        assert!(vertical.iter().filter(|s| s.is_feed()).count() > 1);
        let first_peck = vertical.iter().find(|segment| segment.is_feed()).unwrap();
        assert_eq!(
            (first_peck.start_work[2], first_peck.end_work[2]),
            (deep_r, deep_r - 9.)
        );
        assert!(
            vertical
                .iter()
                .any(|s| s.start_work[2] < 0. && s.end_work[2] == deep_r)
        );
        assert!(
            vertical
                .iter()
                .filter(|s| s.start_work[2] < s.end_work[2])
                .all(|s| s.is_rapid())
        );
    }
}

#[test]
fn bracket_tap_is_labelled_by_thread_size_and_pitch() {
    let planned = bracket_plan();
    let tap = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "tap")
        .unwrap();
    assert!(tap.name.contains("Tap M5x0.8"), "{}", tap.name);
    let top = planned
        .programs
        .iter()
        .find(|setup| setup.setup == "top")
        .unwrap();
    let posted = top.posted.as_ref().unwrap();
    assert!(
        posted
            .text
            .lines()
            .any(|line| line.contains("D5 mm M5x0.8 tap") && line.contains("stickout"))
    );
    assert!(
        !posted
            .text
            .lines()
            .any(|line| line.contains("D4.2 mm") && line.contains(" tap"))
    );
}

#[test]
fn tapping_rpm_override_updates_synchronized_feed_and_spindle_load() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
    let mut planner = Planner::default();
    let baseline = planner.plan_preview(&part, Job::default()).unwrap();
    let mut job = baseline.job.clone();
    let tap = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "tap")
        .unwrap();
    let tap_id = tap.id.clone();
    let baseline_rpm = tap.params["rpm"]["value"].as_f64().unwrap();
    let baseline_power = tap.readouts["powerKw"].as_f64().unwrap();
    tap.overrides.insert("spindle_rpm".into(), json!(600));

    let slow = planner.plan_preview(&part, job).unwrap();
    let tap = slow
        .job
        .operations
        .iter()
        .find(|op| op.id == tap_id)
        .unwrap();
    assert_eq!(tap.status.as_deref(), Some("generated"), "{:?}", tap.reason);
    assert_eq!(tap.params["rpm"]["value"], 600);
    assert_eq!(tap.params["feed"]["value"], 480.0);
    assert_eq!(tap.readouts["chipLoad"], 0.8);
    let slow_power = tap.readouts["powerKw"].as_f64().unwrap();
    assert!((slow_power - baseline_power * 600.0 / baseline_rpm).abs() < 1e-10);
    let feeds: Vec<_> = slow
        .programs
        .iter()
        .flat_map(|setup| &setup.motions)
        .filter(|motion| motion.operation == tap_id)
        .filter_map(|motion| motion.feed_mm_min)
        .collect();
    assert!(!feeds.is_empty());
    assert!(feeds.iter().all(|feed| *feed == 480.0));

    let mut job = slow.job;
    let tap = job
        .operations
        .iter_mut()
        .find(|op| op.id == tap_id)
        .unwrap();
    tap.overrides.insert("spindle_rpm".into(), json!(10_000));
    let fast = planner.plan_preview(&part, job).unwrap();
    let tap = fast
        .job
        .operations
        .iter()
        .find(|op| op.id == tap_id)
        .unwrap();
    assert_eq!(tap.status.as_deref(), Some("refused"));
    assert!(tap.reason.as_deref().unwrap().contains("tapping speed"));
    assert_eq!(tap.params["feed"]["value"], 8000.0);
    assert!(tap.readouts["powerKw"].as_f64().unwrap() > slow_power);
}

#[test]
fn drill_peck_defaults_at_three_diameters_of_tip_travel() {
    let library = cutting::default_library();
    let drill = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["type"] == "drill" && tool["diameter"] == 6.0)
        .unwrap();
    let calculate = |depth| {
        cutting::calculate(
            "aluminum",
            cutting::DEFAULT_MACHINE,
            drill,
            &json!({
                "kind": "drilling",
                "top_z_mm": -7.0,
                "depth_z_mm": depth,
                "depth_reference": "tip",
            }),
        )
        .unwrap()
    };

    assert!(calculate(-24.9)["peck_mm"].is_null());
    assert_eq!(calculate(-25.0)["peck_mm"], 6.0);
    assert_eq!(calculate(-25.1)["peck_mm"], 6.0);
}
