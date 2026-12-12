use chipwise_feeds::{
    ProfileSnapshot,
    physics::{Contact, Limits, Motion},
};
use chipwise_loads::{Calculator, Policy, ReplayConfig, analyze};
use chipwise_toolpath::{Feed, MachineEvent, Span, SpindleDirection, ToolpathDocument};
use std::process::Command;

fn input() -> (ProfileSnapshot, ToolpathDocument, ReplayConfig) {
    (
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap(),
        ToolpathDocument::from_json_str(include_str!("../examples/path.json")).unwrap(),
        serde_json::from_str(include_str!("../examples/stock.json")).unwrap(),
    )
}

fn policy() -> Policy {
    Policy {
        limits: Limits {
            max_chip_mm: Some(0.045),
            max_force_n: Some(105.0),
            ..Default::default()
        },
        feed_cap_mm_min: Some(650.0),
    }
}

#[test]
fn replay_agrees_with_wall_and_independent_stock_volume() {
    let (p, doc, stock) = input();
    let before = doc.clone();
    let analysis = analyze(&p, None, policy(), &doc, stock).unwrap();
    assert_eq!(doc, before);
    assert!(analysis.stock.material_fingerprint().is_some());
    let report = analysis.report;
    let s = &report.samples;
    assert!(s.windows(2).all(|pair| pair[1].time_s > pair[0].time_s));
    let calc = Calculator::new(&p, None, policy()).unwrap();
    for (item, width_mm) in [(0, 6.35), (2, 1.5), (4, 3.0)] {
        let row = s
            .iter()
            .find(|s| s.item == item && (s.tip_mm[0] - 12.0).abs() < 0.3)
            .unwrap();
        let reading = &row.reading;
        let wall = calc
            .evaluate(
                Motion {
                    rpm: 3000.0,
                    center_mm_min: 360.0,
                },
                Contact::StraightWall {
                    width_mm,
                    depth_mm: 2.0,
                },
            )
            .unwrap();
        let a = reading.loads.unwrap();
        let b = wall.loads.unwrap();
        assert!((a.area_mm2 / b.area_mm2 - 1.0).abs() < 0.005);
        assert!((a.peak_resultant_force_n / b.peak_resultant_force_n - 1.0).abs() < 0.005);
        assert_eq!(reading.suggested_feed_mm_min.unwrap() > 360.0, item == 2);
    }
    assert!(s.iter().any(|s| s.item == 5));
    for row in s.iter().filter(|r| r.item == 5) {
        assert_eq!(row.reading.coverage, "air");
        assert_eq!(row.reading.loads.unwrap().mrr_cm3_min, 0.0);
        assert!(row.reading.suggested_feed_mm_min.is_none());
    }
    let exact = 24.0 * (6.35 + 1.5 + 3.0) * 2.0;
    assert!((report.predicted_removed_mm3.unwrap() / exact - 1.0).abs() < 0.01);
    assert!((report.stock_removed_mm3.unwrap() / exact - 1.0).abs() < 0.01);
}

#[test]
fn stock_and_spindle_events_carry_between_operations() {
    let (p, mut doc, mut stock) = input();
    stock.rpm = Some(2000.0);
    let first = &mut doc.toolpaths[0];
    let Span::ConstantAxis { moves, .. } = &mut first.spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    moves[0].feed = Feed::PerRevolution(0.1);
    let mut second = first.clone();
    second.op.0 = "repeat".into();
    first.spans.push(Span::Event(MachineEvent::Spindle {
        rpm: 3000.0,
        direction: SpindleDirection::Cw,
    }));
    doc.toolpaths.push(second);
    let report = analyze(&p, None, policy(), &doc, stock).unwrap().report;
    assert_eq!(report.samples.first().unwrap().feed_mm_min, Some(200.0));
    assert_eq!(report.samples.last().unwrap().feed_mm_min, Some(300.0));
    assert!(
        report
            .samples
            .iter()
            .filter(|s| s.op == "repeat")
            .all(|s| s.reading.coverage == "air")
    );
}

#[test]
fn incomplete_inputs_never_get_suggestions() {
    let (p, mut doc, mut stock) = input();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    // A genuinely thin layer, entirely within the first stock uncertainty band.
    stock.pitch_mm = 0.25;
    stock.axial_step_mm = 0.05;
    stock.max_mm[2] = moves[0].curve.start().to_array()[2] + 0.06;
    let report = analyze(&p, None, policy(), &doc, stock).unwrap().report;
    assert!(
        report
            .samples
            .iter()
            .any(|s| s.reading.coverage == "unresolved")
    );
    assert!(
        report
            .samples
            .iter()
            .all(|s| s.reading.suggested_feed_mm_min.is_none())
    );
    assert!(report.predicted_removed_mm3.is_none());
    stock.rpm = None;
    let report = analyze(&p, None, policy(), &doc, stock).unwrap().report;
    assert!(
        report
            .samples
            .iter()
            .all(|s| s.reading.coverage == "unsupported" && s.reading.loads.is_none())
    );
    doc.toolpaths[0].tool.0 = "wrong-tool".into();
    assert!(analyze(&p, None, policy(), &doc, stock).is_err());
}

#[test]
fn advice_is_rechecked_against_all_limits() {
    let (mut p, _, _) = input();
    let wall = Contact::StraightWall {
        width_mm: 6.35,
        depth_mm: 2.0,
    };
    let motion = Motion {
        rpm: 3000.0,
        center_mm_min: 360.0,
    };
    let calc = Calculator::new(&p, None, policy()).unwrap();
    let suggestion = calc
        .evaluate(motion, wall)
        .unwrap()
        .suggested_feed_mm_min
        .unwrap();
    assert!(suggestion < 360.0);
    let at = |feed| {
        calc.evaluate(
            Motion {
                center_mm_min: feed,
                ..motion
            },
            wall,
        )
        .unwrap()
        .status
    };
    assert_eq!(at(suggestion), "within_limits");
    assert_eq!(at(suggestion + 0.01), "exceeds_limits");
    let mut limits = policy();
    limits.limits.min_chip_mm = Some(0.04);
    assert!(
        Calculator::new(&p, None, limits)
            .unwrap()
            .evaluate(motion, wall)
            .unwrap()
            .suggested_feed_mm_min
            .is_none()
    );
    limits.limits.max_chip_mm = None;
    assert!(Calculator::new(&p, None, limits).is_err());
    let slow = Motion {
        center_mm_min: 120.0,
        ..motion
    };
    assert_eq!(
        Calculator::new(&p, None, Policy::default())
            .unwrap()
            .evaluate(slow, wall)
            .unwrap()
            .suggested_feed_mm_min,
        Some(120.0)
    );
    p.material.chip_thickness_exponent = 1.1;
    assert!(
        Calculator::new(&p, None, policy())
            .unwrap()
            .evaluate(motion, wall)
            .unwrap()
            .suggested_feed_mm_min
            .is_none()
    );
}

#[test]
fn standalone_wall_needs_no_toolpath_and_invalid_dimensions_fail() {
    let wall = |step| {
        Command::new(env!("CARGO_BIN_EXE_chipwise-loads"))
            .args([
                "wall",
                "--profile",
                "examples/profile.json",
                "--rpm",
                "3000",
                "--feed",
                "360",
                "--stepdown",
                "2",
                "--stepover",
                step,
            ])
            .output()
            .unwrap()
    };
    let result = wall("1.5");
    assert!(result.status.success());
    let v: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(v["reading"]["loads"]["mrr_cm3_min"], 1.08);
    for bad in ["0", "NaN", "7"] {
        assert!(!wall(bad).status.success());
    }
}

#[test]
fn profile_assemblies_sweep_the_actual_nose_and_reject_wrong_stock_tools() {
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_loads::ReplayOptions;
    use chipwise_stockview::ToolTable;

    let (mut p, mut doc, mut stock) = input();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    stock.path_step_mm = 1.0;
    stock.angular_samples = 72;
    p.tool.diameter_mm = 6.0;
    // A full slot 2 mm deep. Cross-sections are a rectangle, a rectangle
    // with two filleted corners, a circular segment, or a trapezoid.
    let filleted = 12.0 - 2.0 + std::f64::consts::FRAC_PI_2;
    let cases = [
        ("face_mill", "face", None, false, 12.0),
        ("face_mill", "face", None, true, 8.0),
        ("face_mill", "face", Some(1.0), false, filleted),
        ("bullnose_endmill", "bullnose", Some(1.0), false, filleted),
        // Circle radius 3 mm, chord one mm below its center.
        ("ball_endmill", "ball", None, false, 8.250207631320782),
        ("chamfer_mill", "chamfer", None, true, 8.0),
    ];
    for (family, geometry, corner, cone, exact) in cases {
        p.family.name = family.into();
        p.tool.family = family.into();
        p.family.geometry = geometry.into();
        p.family.ballnose = geometry == "ball";
        p.tool.ballnose = p.family.ballnose;
        p.tool.corner_radius_mm = corner;
        p.tool.included_angle_deg = cone.then_some(90.);
        p.tool.tip_diameter_mm = cone.then_some(2.);
        let analysis = analyze(&p, None, Policy::default(), &doc, stock).unwrap();
        let row = analysis.report.at_distance(17.).unwrap();
        assert_eq!(
            row.reading.coverage, "resolved",
            "{geometry} corner={corner:?} cone={cone}: {:?}",
            row.reading.reason
        );
        let loads = row.reading.loads.unwrap();
        assert!(
            (loads.area_mm2 / exact - 1.).abs() < 0.01,
            "{geometry} corner={corner:?} cone={cone}: {loads:?}"
        );
        assert!(loads.peak_resultant_force_n > 0.);
        let volume = analysis.report.stock_removed_mm3.unwrap();
        assert!(
            (volume / (24. * exact) - 1.).abs() < 0.03,
            "{geometry} corner={corner:?} cone={cone}: swept {volume} mm³, expected {}",
            24. * exact
        );

        // A same-diameter cutter with a different nose must fail even on a recut.
        let tool = Assembly::new(
            Cutter::new(
                CutterShape::Bull {
                    diameter: 6.,
                    corner_radius: 0.5,
                },
                19.,
            )
            .unwrap(),
            AssemblyGeometry {
                stickout: 25.,
                shank_diameter: 6.,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let mut tools = ToolTable::new();
        let path = &doc.toolpaths[0];
        tools.insert(path.tool.clone(), tool);
        let calc = Calculator::new(&p, None, Policy::default()).unwrap();
        assert!(
            calc.analyze_path(path, &tools, analysis.stock, ReplayOptions::default())
                .is_err()
        );
    }
}

#[test]
fn path_json_includes_time_and_load_statistics() {
    let output = Command::new(env!("CARGO_BIN_EXE_chipwise-loads"))
        .args([
            "path",
            "--profile",
            "examples/profile.json",
            "--stock",
            "examples/stock.json",
            "--path",
            "examples/path.json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let summary = &v["summary"];
    // Four 34 mm passes and two links (1.5 + 3 mm) at 6 mm/s.
    let seconds = summary["air_s"].as_f64().unwrap() + summary["cutting_s"].as_f64().unwrap();
    assert!((seconds - 140.5 / 6.).abs() < 1e-9);
    assert_eq!(summary["unknown_s"], 0.);
    let peak = v["samples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            s["reading"]["loads"]["peak_resultant_force_n"]
                .as_f64()
                .unwrap()
        })
        .fold(0., f64::max);
    assert_eq!(summary["force_n"]["peak"], peak);
    assert!(summary["spindle_pct"]["p95"].as_f64().unwrap() > 0.);
}
