//! End faces and mixed motion need the actual cutter and pre-cut stock.
use chipwise_cutter::{Assembly, AssemblyGeometry, BarrelForm, Cutter, CutterShape};
use chipwise_feeds::ProfileSnapshot;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_loads::{Metric, Policy, ReplayConfig, analyze, analyze_with_tools};
use chipwise_stockview::ToolTable;
use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, MoveKind, Span, ToolpathDocument};
use std::f64::consts::{FRAC_PI_4, PI};

fn line(
    kind: MoveKind,
    a: [f64; 3],
    b: [f64; 3],
) -> (ProfileSnapshot, ToolpathDocument, ReplayConfig) {
    let mut profile: ProfileSnapshot =
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    profile.tool.diameter_mm = 4.;
    profile.tool.flute_length_mm = Some(4.);
    let mut doc = ToolpathDocument::from_json_str(include_str!("../examples/path.json")).unwrap();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    moves[0].kind = kind;
    moves[0].curve = Curve3::Line {
        from: Point3::from_array(a),
        to: Point3::from_array(b),
    };
    let mut stock: ReplayConfig =
        serde_json::from_str(include_str!("../examples/stock.json")).unwrap();
    stock.path_step_mm = 0.25;
    stock.angular_samples = 72;
    (profile, doc, stock)
}

// 0.016 kW/(cm³/min) with the model's 25% wear allowance gives
// a constant 1.2 J/mm³. Remove the chip-size and helix corrections.
fn constant_energy(p: &mut ProfileSnapshot) {
    p.material.chip_thickness_exponent = 0.;
    p.material.unit_power_kw_per_cm3_min = 0.016;
    p.tool.helix_angle_deg = 14.;
}

fn close(measured: f64, expected: f64, relative_error: f64) {
    assert!(
        (measured / expected - 1.).abs() <= relative_error,
        "measured {measured}, expected {expected} within {relative_error} relative error"
    );
}

#[test]
fn plunge_sweeps_a_disc_and_ramp_has_axial_and_lateral_contact() {
    let (mut p, doc, stock) = line(MoveKind::Plunge, [8., 7., 0.], [8., 7., -3.]);
    p.machine.max_thrust_n = Some(0.01);
    let report = analyze(&p, None, Policy::default(), &doc, stock)
        .unwrap()
        .report;
    let peak = report.peak(Metric::ThrustForceN).unwrap();
    assert!(peak.value > 0.01);
    assert_eq!(peak.sample.reading.status, "exceeds_limits");
    assert!((report.predicted_removed_mm3.unwrap() - 12. * PI).abs() < 1e-6);
    assert!(
        report
            .samples
            .iter()
            .all(|s| s.reading.suggested_feed_mm_min.is_none())
    );

    // Start on the top face so no initially immersed volume is unaccounted for.
    let (mut p, doc, mut stock) = line(MoveKind::Ramp, [4., 7., 0.], [16., 7., -2.]);
    constant_energy(&mut p);
    // The first sampled tip is only 0.0204 mm into the blank. Preserve
    // that thin contact as uncertain instead of silently dropping the side.
    let entry = analyze(&p, None, Policy::default(), &doc, stock)
        .unwrap()
        .report;
    assert_eq!(entry.samples[0].reading.coverage, "unresolved");
    assert!(entry.predicted_removed_mm3.is_none());
    // Seven equal intervals integrate the linear side area exactly, with
    // every midpoint deep enough for an independent stock witness.
    stock.path_step_mm = 2.;
    let report = analyze(&p, None, Policy::default(), &doc, stock)
        .unwrap()
        .report;
    let row = report.at_move(0, 0, 0.5).unwrap();
    let loads = row.reading.loads.expect("resolved ramp");
    // Sweeping a 4 mm cylinder down 2 mm opens a full disc per unit
    // descent and a 4 mm wide triangular slot over 12 mm of horizontal run.
    let volume = PI * 2_f64.powi(2) * 2. + 4. * 12. * 2. / 2.;
    let integrated = report.predicted_removed_mm3.unwrap();
    close(integrated, volume, 0.01);
    close(report.stock_removed_mm3.unwrap(), volume, 0.02);
    // With linear descent the midpoint area equals the mean swept area.
    let area = volume / 148_f64.sqrt();
    close(loads.area_mm2, area, 0.01);
    let watts = 1.2 * area * (360. / 60.);
    close(loads.power_kw * 1000., watts, 0.01);
    close(loads.torque_nm, watts / (2. * PI * 3000. / 60.), 0.01);
    assert!(loads.thrust_force_n > 0.);
    assert!(row.reading.suggested_feed_mm_min.is_none());
}

#[test]
fn drilled_hole_and_recut_follow_the_actual_point() {
    let (mut p, mut doc, mut stock) = line(MoveKind::Plunge, [8., 7., 0.], [8., 7., -4.]);
    constant_energy(&mut p);
    stock.path_step_mm = 0.05;
    stock.axial_step_mm = 0.125;
    p.family.name = "drill".into();
    p.family.geometry = "drill".into();
    p.tool.family = "drill".into();
    p.tool.included_angle_deg = Some(90.);
    p.tool.flutes = 2;
    let hole = HoleTarget {
        top: Point3::new(8., 7., 0.),
        depth: 4.,
        retract: 0.,
    };
    doc.toolpaths[0].spans = vec![Span::Cycle {
        axis: Unit3::Z,
        cycle: HoleCycle {
            kind: CycleKind::Drill,
            feed: Feed::PerRevolution(0.1),
            dwell_s: None,
            peck: None,
            reentry: None,
            lift: None,
            shift: None,
            shift_angle: None,
            pitch: None,
        },
        holes: vec![hole],
    }];
    doc.toolpaths.push(doc.toolpaths[0].clone());
    for tip in [None, Some(1.)] {
        p.tool.tip_diameter_mm = tip;
        let analysis = analyze(&p, None, Policy::default(), &doc, stock).unwrap();
        let report = analysis.report;
        // The 90° point is a frustum of height 2 - r, below a cylindrical
        // bore. Integrate only cutting intervals, excluding the rapid return.
        let r = tip.unwrap_or(0.) / 2.;
        let height = 2. - r;
        let volume = PI * (4. * (4. - height) + height * (4. + 2. * r + r * r) / 3.);
        let integrated: f64 = report
            .samples
            .iter()
            .filter(|s| s.path_index == 0)
            .map(|s| s.reading.loads.expect("drill contact").area_mm2 * s.distance_mm.unwrap())
            .sum();
        close(integrated, volume, 0.01);
        close(report.stock_removed_mm3.unwrap(), volume, 0.03);
        let first = report.at_move(0, 0, 0.8).unwrap();
        assert_eq!(first.feed_mm_min, Some(300.));
        let loads = first.reading.loads.expect("engaged drill");
        assert!((loads.area_mm2 - 4. * PI).abs() < 1e-6);
        // Full engagement at 0.1 mm/rev. One turn removes 0.4π mm³.
        // Work per revolution divided by 2π gives torque. With constant
        // cutting energy the force acts at half the outer radius (1 mm).
        let torque = 1.2 * 0.4 * PI / (2. * PI);
        close(loads.torque_nm, torque, 1e-9);
        close(loads.mean_tangential_force_n, torque / 0.001, 1e-9);
        close(loads.power_kw * 1000., 1.2 * 4. * PI * (300. / 60.), 1e-9);
        // Thrust uses half the tangential force. The flat center faces
        // axially, while the 45° lips project by 1/√2.
        let axial_fraction = (r + (2. - r) * std::f64::consts::FRAC_1_SQRT_2) / 2.;
        close(loads.thrust_force_n, 0.5 * 240. * axial_fraction, 1e-9);
        assert!(first.reading.suggested_feed_mm_min.is_none());

        let mut repeat_distance = 0.;
        for sample in report.samples.iter().filter(|s| s.path_index == 1) {
            repeat_distance += sample.distance_mm.unwrap();
            assert_eq!(sample.reading.coverage, "air", "{sample:?}");
            let empty = sample.reading.loads.unwrap();
            assert_eq!(empty.area_mm2, 0.);
            assert_eq!(empty.power_kw, 0.);
            assert_eq!(empty.thrust_force_n, 0.);
            assert_eq!(empty.peak_resultant_force_n, 0.);
        }
        close(repeat_distance, 4., 1e-12);
        assert!(analysis.stock.last_commit().unwrap().removed_mm3.abs() < 1e-9);
    }
}

#[test]
fn supplied_taper_drives_the_sweep_and_rejects_mismatched_dimensions() {
    let (mut p, doc, stock) = line(MoveKind::Cut, [1., 7., -2.], [23., 7., -2.]);
    let tools = table(
        &doc,
        CutterShape::TaperedFlat {
            tip_diameter: 2.,
            half_angle: FRAC_PI_4,
            length: 4.,
        },
        4.,
        10.,
    );
    assert!(analyze_with_tools(&p, None, Policy::default(), &doc, stock, &tools).is_err());
    p.tool.diameter_mm = 10.;
    p.tool.shank_diameter_mm = Some(8.);
    assert!(analyze_with_tools(&p, None, Policy::default(), &doc, stock, &tools).is_err());
    p.tool.shank_diameter_mm = Some(10.);
    let report = analyze_with_tools(&p, None, Policy::default(), &doc, stock, &tools)
        .unwrap()
        .report;
    let row = report.at_distance(11.).unwrap();
    // Diameter rises from 2 to 6 mm over a 2 mm depth, giving 8 mm².
    assert!((row.reading.loads.unwrap().area_mm2 - 8.).abs() < 0.1);
    assert!(row.reading.suggested_feed_mm_min.is_none());
}

fn table(doc: &ToolpathDocument, shape: CutterShape, flute: f64, shank: f64) -> ToolTable {
    let assembly = Assembly::new(
        Cutter::new(shape, flute).unwrap(),
        AssemblyGeometry {
            stickout: 25.,
            shank_diameter: shank,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(doc.toolpaths[0].tool.clone(), assembly);
    tools
}

#[test]
fn barrel_sweeps_both_sides_of_its_crown_above_an_air_gap() {
    let (p, doc, mut stock) = line(MoveKind::Cut, [-3., 7., -4.], [27., 7., -4.]);
    stock.min_mm[2] = -3.5;
    stock.max_mm[2] = -0.5;
    let tools = table(
        &doc,
        CutterShape::Barrel {
            form: BarrelForm::Tangent {
                diameter: 4.,
                profile_radius: 2.5,
                corner_radius: 0.,
                crown_height: 2.,
            },
        },
        4.,
        4.,
    );
    let report = analyze_with_tools(&p, None, Policy::default(), &doc, stock, &tools)
        .unwrap()
        .report;
    let row = report.at_distance(15.).unwrap();
    let loads = row.reading.loads.expect("barrel flank");
    // Integrate twice the radius -0.5 + sqrt(2.5² - (z-2)²), z in [0.5,3.5].
    // The constant is asin(1.5 / 2.5), with sine and cosine in a 3:4:5 triangle.
    let area = 3. + 12.5 * 0.6435011087932844;
    assert!((loads.area_mm2 / area - 1.).abs() < 0.015, "{loads:?}");
    assert!((loads.centroid_from_tip_mm - 2.).abs() < 0.02);
    assert!((report.stock_removed_mm3.unwrap() / (24. * area) - 1.).abs() < 0.03);
    assert!(row.reading.suggested_feed_mm_min.is_none());
}

#[test]
fn reduced_neck_thread_head_cuts_on_the_upper_annulus() {
    // The neck clears the edge y=0 by 0.2 mm. Only the upper shoulder of
    // the thread head sweeps the lower surface of the blank during ascent.
    let (mut p, doc, mut stock) = line(MoveKind::Cut, [12., -1.2, -7.25], [12., -1.2, -5.25]);
    p.tool.flute_length_mm = Some(2.);
    p.tool.shank_diameter_mm = Some(2.);
    stock.axial_step_mm = 0.05;
    let tools = table(
        &doc,
        CutterShape::TSlot {
            diameter: 4.,
            width: 2.,
            neck_diameter: 2.,
        },
        2.,
        2.,
    );
    let report = analyze_with_tools(&p, None, Policy::default(), &doc, stock, &tools)
        .unwrap()
        .report;
    let row = report.at_distance(1.).unwrap();
    let loads = row.reading.loads.expect("upper annulus");
    // Segment of a radius-2 circle beyond a chord at 1.2 mm, entirely
    // outside the neck. Area is 4 acos(0.6) - 1.2 × 1.6.
    let area = 1.7891808720064494;
    assert!((loads.area_mm2 / area - 1.).abs() < 0.02, "{loads:?}");
    assert!((loads.centroid_from_tip_mm - 2.).abs() < 1e-9);
    assert!(loads.thrust_force_n > 0.);
    assert!(row.reading.suggested_feed_mm_min.is_none());
}
