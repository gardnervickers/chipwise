//! A planner's view of the library. No CLI, concrete stock type or CAM host.
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_feeds::ProfileSnapshot;
use chipwise_geom::{Aabb3, Point3};
use chipwise_loads::{Calculator, Metric, Policy, ReplayOptions};
use chipwise_stockview::{EngagementDensity, StockSnapshot, ToolTable, box_snapshot};
use chipwise_toolpath::{
    Feed, MachineEvent, MoveKind, Span, SpindleDirection, Toolpath, ToolpathDocument,
};
use std::sync::Arc;

fn setup() -> (Calculator, Toolpath, ToolTable, Arc<dyn StockSnapshot>) {
    let profile: ProfileSnapshot =
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    let calculator = Calculator::new(&profile, None, Policy::default()).unwrap();
    let mut path = ToolpathDocument::from_json_str(include_str!("../examples/path.json"))
        .unwrap()
        .toolpaths
        .remove(0);
    path.tool.0 = "planner-tool".into();
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), assembly(6.35));
    let stock = box_snapshot(
        Aabb3 {
            min: Point3::new(0., 0., -5.),
            max: Point3::new(24., 14., 0.),
        },
        0.1,
    )
    .unwrap()
    .restarted(11., Some(3000.))
    .unwrap();
    (calculator, path, tools, stock)
}

fn assembly(diameter: f64) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter }, 19.).unwrap(),
        AssemblyGeometry {
            stickout: 25.,
            shank_diameter: diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn options() -> ReplayOptions {
    ReplayOptions {
        density: EngagementDensity {
            angular_samples: 72,
            axial_step_mm: 0.25,
            path_step_mm: Some(1.),
        },
        adaptive_step_mm: Some(0.2),
        ..Default::default()
    }
}

#[test]
fn queries_respect_the_absolute_clock_travel_gaps_and_peak_witnesses() {
    let (calc, mut path, tools, stock) = setup();
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        unreachable!()
    };
    moves.truncate(3);
    moves[1].kind = MoveKind::Rapid;
    moves[1].feed = Feed::Rapid;
    let analysis = calc
        .analyze_path(&path, &tools, stock.clone(), options())
        .unwrap();
    assert_eq!(stock.clock_s(), Some(11.));
    let report = analysis.report;
    // A 34 mm line at 6 mm/s, then a 1.5 mm rapid at 50 mm/s, then a second line.
    let midpoint = report.at_move(0, 0, 0.5).unwrap();
    assert_eq!(midpoint.reading.coverage, "resolved");
    assert!(midpoint.reading.suggested_feed_mm_min.is_none());
    assert_eq!(midpoint.time_s, report.at_distance(17.).unwrap().time_s);
    assert_eq!(
        midpoint.time_s,
        report.at_time(11. + 17. / 6.).unwrap().time_s
    );
    assert!(report.at_time(10.).is_none());
    assert!(report.at_time(11. + 34. / 6. + 0.015).is_none());
    assert!(report.at_time(f64::NAN).is_none());
    assert!(report.at_move(0, 1, 0.5).is_none());
    assert!(report.at_move(0, 0, 1.).is_none());
    assert!(report.at_distance(34.75).is_none());
    assert_eq!(report.at_distance(35.5).unwrap().item, 2);
    assert!(report.at_distance(69.5).is_none());
    assert!(report.predicted_removed_mm3.is_none());
    for metric in [
        Metric::PeakResultantForceN,
        Metric::PowerKw,
        Metric::TorqueNm,
        Metric::SpindleUtilization,
    ] {
        let peak = report.peak(metric).unwrap();
        assert_eq!(peak.sample.item, 0);
        assert_eq!(peak.sample.op, path.op.0);
        assert_eq!(
            peak.sample.tip_mm,
            report.at_time(peak.sample.time_s).unwrap().tip_mm
        );
        assert!(peak.value > 0.);
    }
    let slot = midpoint.reading.loads.unwrap();
    assert!((slot.mrr_cm3_min - 6.35 * 2. * 360. / 1000.).abs() < 0.01);
    assert!(
        (midpoint.reading.power_utilization().unwrap() - slot.power_kw / (0.746 * 0.9)).abs()
            < 1e-12
    );
    assert_eq!(
        midpoint.reading.spindle_utilization(),
        Some(
            midpoint
                .reading
                .power_utilization()
                .unwrap()
                .max(midpoint.reading.torque_utilization().unwrap())
        )
    );
}

#[test]
fn reusing_a_snapshot_preserves_cut_history_and_trailing_spindle_events() {
    let (calc, mut path, mut tools, stock) = setup();
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    moves[0].feed = Feed::PerRevolution(0.1);
    let repeat = path.clone();
    path.spans.push(Span::Event(MachineEvent::Spindle {
        rpm: 2000.,
        direction: SpindleDirection::Cw,
    }));
    let first = calc
        .analyze_path(&path, &tools, stock.clone(), options())
        .unwrap();
    assert_eq!(first.stock.spindle_rpm(), Some(2000.));
    let start = first.stock.clock_s().unwrap();
    let second = calc
        .analyze_path(&repeat, &tools, first.stock, options())
        .unwrap();
    let air = second.report.at_time(start).unwrap();
    assert_eq!(air.feed_mm_min, Some(200.));
    assert!(
        second
            .report
            .samples
            .iter()
            .all(|s| s.reading.coverage == "air")
    );
    assert_eq!(second.report.peak(Metric::PowerKw).unwrap().value, 0.);
    let combined = calc
        .analyze_paths(&[path, repeat.clone()], &tools, stock.clone(), options())
        .unwrap();
    assert_eq!(combined.report.at_distance(51.).unwrap().path_index, 1);
    assert_eq!(
        combined.report.at_move(1, 0, 0.5).unwrap().reading.coverage,
        "air"
    );
    assert_eq!(
        combined.stock.material_fingerprint(),
        second.stock.material_fingerprint()
    );
    let reverse = calc
        .analyze_path(
            &repeat,
            &tools,
            stock.clone(),
            ReplayOptions {
                spindle_direction: SpindleDirection::Ccw,
                ..options()
            },
        )
        .unwrap();
    assert_eq!(
        reverse.report.at_distance(17.).unwrap().reading.coverage,
        "unsupported"
    );
    assert!(reverse.report.peak(Metric::SpindleUtilization).is_none());
    assert!(reverse.report.peak(Metric::PeakResultantForceN).is_none());
    tools.insert(repeat.tool.clone(), assembly(5.));
    assert!(
        calc.analyze_path(&repeat, &tools, stock, options())
            .is_err()
    );
}
