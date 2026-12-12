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
    let summary = report.summary();
    // Neither the 11 second initial clock nor the rapid contributes to feed time.
    assert!((summary.air_s + summary.cutting_s - 68. / 6.).abs() < 1e-9);
    assert_eq!(summary.unknown_s, 0.);
    assert_eq!(report.peak_force_n(), Some(summary.force_n.unwrap().peak));
    assert_eq!(
        report.peak_spindle_pct(),
        Some(summary.spindle_pct.unwrap().peak)
    );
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
    let recut = second.report.summary();
    assert_eq!(recut.cutting_s, 0.);
    assert_eq!(recut.unknown_s, 0.);
    assert!((recut.air_s - 34. * 60. / 200.).abs() < 1e-9);
    assert_eq!(recut.force_n.unwrap().std_dev, 0.);
    assert_eq!(recut.overload_duration_s, Some(0.));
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

#[test]
fn time_weighted_statistics_refuse_to_certify_missing_intervals() {
    use chipwise_feeds::physics::{LimitId, Margin};
    let (calc, path, tools, stock) = setup();
    let mut report = calc
        .analyze_path(&path, &tools, stock, options())
        .unwrap()
        .report;
    // Isolate aggregation from the underlying physics. 1 s in air, 18 s at
    // rated power and a one-second torque spike after a gap. The spike also
    // exceeds power, so summing durations independently would count it twice.
    report.samples.truncate(3);
    for (sample, (interval, force, power, torque)) in report.samples.iter_mut().zip([
        ([11., 12.], 0., 0., 0.),
        ([12., 30.], 10., 1., 0.6),
        ([45., 46.], 20., 1.1, 1.25),
    ]) {
        sample.interval_time_s = interval;
        let reading = &mut sample.reading;
        reading.coverage = if force == 0. { "air" } else { "resolved" };
        reading.loads = Some(chipwise_feeds::physics::Loads {
            peak_resultant_force_n: force,
            ..Default::default()
        });
        reading.margins = vec![
            Margin {
                id: LimitId::PowerKw,
                bound: 1.,
                actual: Some(power),
            },
            Margin {
                id: LimitId::TorqueNm,
                bound: 1.,
                actual: Some(torque),
            },
        ];
    }
    let metric = Metric::PeakResultantForceN;
    let summary = report.summary();
    assert_eq!(
        (summary.air_s, summary.cutting_s, summary.unknown_s),
        (1., 19., 0.)
    );
    assert_eq!(report.peak_spindle_pct(), Some(125.));
    assert_eq!(report.peak_force_n(), Some(20.));
    assert_eq!(report.overload_duration_s(), Some(1.));
    assert_eq!(report.duration_above(metric, 10.), Some(1.));
    assert_eq!(report.duration_above(metric, f64::NAN), None);
    let force = summary.force_n.unwrap();
    assert!((force.mean - 10.).abs() < 1e-12);
    assert!((force.std_dev - 10_f64.sqrt()).abs() < 1e-12);
    assert_eq!(force.p95, 10.);
    assert_eq!(summary.spindle_pct.unwrap().p95, 100.);
    for (p, value) in [
        (0., 0.),
        (5., 0.),
        (50., 10.),
        (95., 10.),
        (95.1, 20.),
        (100., 20.),
    ] {
        assert_eq!(report.percentile(metric, p), Some(value));
    }
    for invalid in [-1., 101., f64::NAN] {
        assert_eq!(report.percentile(metric, invalid), None);
    }
    report.samples[1].reading.coverage = "unresolved";
    report.samples[1].reading.loads = None;
    assert_eq!(report.summary().unknown_s, 18.);
    assert_eq!(report.peak(metric).unwrap().value, 20.);
    assert!(report.statistics(metric).is_none());
    assert_eq!(report.percentile(metric, 50.), None);
    assert_eq!(report.peak_spindle_pct(), None);
    assert_eq!(report.peak_force_n(), None);
    assert_eq!(report.overload_duration_s(), None);
    report.samples.clear();
    assert!(report.summary().force_n.is_none());
    assert_eq!(report.peak_force_n(), None);
    assert_eq!(report.overload_duration_s(), None);
}
