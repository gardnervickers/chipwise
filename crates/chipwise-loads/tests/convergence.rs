//! Through cuts with independently known cross sections. The path starts and
//! ends clear of the blank, so volume includes both entry and exit transients.
use chipwise_feeds::ProfileSnapshot;
use chipwise_geom::{Curve3, Point3};
use chipwise_loads::{Policy, ReplayConfig, analyze};
use chipwise_toolpath::{Feed, Span, ToolpathDocument};

const LENGTH: f64 = 12.;
const HALF_WIDTH: f64 = 2.2;
const DEPTH: f64 = 1.31;
const FEED: f64 = 360.;

fn profile() -> ProfileSnapshot {
    let mut p: ProfileSnapshot =
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    p.tool.flute_length_mm = Some(4.);
    // Neutral helix and chip-size corrections. With the 25% wear allowance,
    // 0.016 kW/(cm³/min) gives 1.2 joules per cubic millimetre.
    p.tool.helix_angle_deg = 14.;
    p.material.chip_thickness_exponent = 0.;
    p.material.unit_power_kw_per_cm3_min = 0.016;
    p
}

fn check_cut(p: ProfileSnapshot, area_mm2: f64) {
    let mut doc = ToolpathDocument::from_json_str(include_str!("../examples/path.json")).unwrap();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    moves[0].curve = Curve3::Line {
        from: Point3::new(-4., 0., -DEPTH),
        to: Point3::new(LENGTH + 4., 0., -DEPTH),
    };
    moves[0].feed = Feed::PerMinute(FEED);

    let volume = LENGTH * area_mm2;
    let power_kw = 1.2 * area_mm2 * FEED / 60_000.;
    // A ring midpoint can land either side of the stock surface as the grid
    // changes. Bound the error at each pitch and compare the two extremes
    // without requiring strict monotonicity for intermediate grids.
    let errors = [0.2, 0.1, 0.05].map(|pitch| {
        let config = ReplayConfig {
            min_mm: [0., -HALF_WIDTH, -4.],
            max_mm: [LENGTH, HALF_WIDTH, 0.],
            pitch_mm: pitch,
            axial_step_mm: pitch,
            path_step_mm: pitch,
            adaptive_step_mm: None,
            angular_samples: 72,
            rpm: Some(3000.),
        };
        let report = analyze(&p, None, Policy::default(), &doc, config)
            .unwrap()
            .report;
        let steady = report.at_move(0, 0, 0.5).unwrap().reading.loads.unwrap();
        let predicted = if p.family.geometry == "face" {
            // When the widening flank exits the stock, its support probe
            // may leave the blank. Keep the strict report conservative and
            // validate the display estimate independently over the full pass.
            let preview = face_preview(&p, &doc, config);
            if let Some(volume) = report.predicted_removed_mm3 {
                assert!((volume - preview).abs() < 1e-8);
            } else {
                assert!(report.summary().unknown_s > 0.);
                assert!(report.peak_force_n().is_none());
                for s in report.samples.iter().filter(|s| s.reading.loads.is_none()) {
                    assert_eq!(s.reading.coverage, "unresolved");
                    assert!(s.tip_mm[0] >= LENGTH - p.tool.diameter_mm / 2.);
                }
            }
            preview
        } else {
            report.predicted_removed_mm3.unwrap()
        };
        let simulated = report.stock_removed_mm3.unwrap();
        let check = |metric: &str, measured: f64, expected: f64, tolerance: f64| {
            let error = (measured / expected - 1.).abs();
            assert!(
                error <= tolerance,
                "pitch {pitch} mm, {metric}: {measured} vs {expected}, relative error {error} exceeds {tolerance}"
            );
            error
        };
        [
            check("stock loss (mm³)", simulated, volume, 0.6 * pitch / DEPTH),
            check("power (kW)", steady.power_kw, power_kw, pitch / DEPTH),
            check("integrated volume (mm³)", predicted, volume, pitch / DEPTH),
        ]
    });
    for (fine, coarse) in errors[2].into_iter().zip(errors[0]) {
        assert!(
            fine < coarse * 0.45,
            "coarse to fine errors [stock loss, power, integrated volume]: {errors:?}"
        );
    }
}

#[test]
fn full_slot_converges_to_rectangular_section() {
    let mut p = profile();
    p.tool.diameter_mm = 4.;
    check_cut(p, 4. * DEPTH);
}

#[test]
fn facing_converges_to_bevel_clipped_at_both_blank_edges() {
    let mut p = profile();
    p.family.name = "face_mill".into();
    p.tool.family = p.family.name.clone();
    p.family.geometry = "face".into();
    p.tool.diameter_mm = 6.75;
    p.tool.tip_diameter_mm = Some(2.);
    p.tool.included_angle_deg = Some(90.);
    // The 45° edge sweeps beyond both sides at the top of the blank.
    // Two right triangles remain below it, outside the 1 mm tip radius.
    check_cut(p, 2. * HALF_WIDTH * DEPTH - (HALF_WIDTH - 1.).powi(2));
}

// Integrate the same public display predictions as the workbench. Every
// interval must have a reading, even where the strict model withholds one.
fn face_preview(p: &ProfileSnapshot, doc: &ToolpathDocument, config: ReplayConfig) -> f64 {
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_feeds::physics::Motion;
    use chipwise_geom::Aabb3;
    use chipwise_loads::Calculator;
    use chipwise_stockview::{CommitOptions, EngagementDensity, ToolTable, box_snapshot};
    let diameter = p.tool.diameter_mm;
    let cutter = Cutter::new(
        CutterShape::Chamfer {
            diameter,
            tip_diameter: 2.,
            half_angle: std::f64::consts::FRAC_PI_4,
        },
        4.,
    )
    .unwrap();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: p.tool.stickout_mm,
            shank_diameter: diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let path = &doc.toolpaths[0];
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), assembly);
    let stock = box_snapshot(
        Aabb3 {
            min: Point3::from_array(config.min_mm),
            max: Point3::from_array(config.max_mm),
        },
        config.pitch_mm,
    )
    .unwrap();
    let (_, samples) = stock
        .commit_with_engagement(
            path,
            &tools,
            CommitOptions {
                spindle_rpm: config.rpm,
                ..Default::default()
            },
            EngagementDensity {
                angular_samples: config.angular_samples,
                axial_step_mm: config.axial_step_mm,
                path_step_mm: Some(config.path_step_mm),
            },
            None,
        )
        .unwrap();
    let calc = Calculator::new(p, None, Policy::default()).unwrap();
    let motion = Motion {
        rpm: config.rpm.unwrap(),
        center_mm_min: FEED,
    };
    samples
        .iter()
        .map(|s| {
            let preview = calc.preview_engagement(&s.engagement, motion).unwrap();
            let [start, end] = s.interval_distance_mm;
            preview.loads.unwrap().area_mm2 * (end - start)
        })
        .sum()
}
