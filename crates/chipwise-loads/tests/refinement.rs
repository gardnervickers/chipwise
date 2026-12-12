//! Contact transitions between stock probes. The volume and force references
//! here come from swept rectangles and annuli, independent of the replay.
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_feeds::{ProfileSnapshot, physics::Motion};
use chipwise_geom::{Aabb3, Curve3, Point3};
use chipwise_loads::{Calculator, Policy, ReplayConfig, Report, analyze};
use chipwise_stockview::{CommitOptions, EngagementDensity, ToolTable, box_snapshot};
use chipwise_toolpath::{Feed, MoveKind, Span, ToolpathDocument};
use std::f64::consts::{FRAC_PI_2, PI};

const MOTION: Motion = Motion {
    rpm: 3000.,
    center_mm_min: 300.,
};
const PITCH: f64 = 0.025;

fn profile() -> ProfileSnapshot {
    let mut p: ProfileSnapshot =
        serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
    p.tool.diameter_mm = 2.;
    p.tool.flutes = 2;
    p.tool.flute_length_mm = Some(4.);
    // With wear and no chip-size adjustment, work is 1.2 J/mm³.
    p.tool.helix_angle_deg = 14.;
    p.material.unit_power_kw_per_cm3_min = 0.016;
    p.material.chip_thickness_exponent = 0.;
    p
}

fn line(kind: MoveKind, from: [f64; 3], to: [f64; 3]) -> ToolpathDocument {
    let mut doc = ToolpathDocument::from_json_str(include_str!("../examples/path.json")).unwrap();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    moves.truncate(1);
    moves[0].curve = Curve3::Line {
        from: Point3::from_array(from),
        to: Point3::from_array(to),
    };
    moves[0].feed = Feed::PerMinute(MOTION.center_mm_min);
    moves[0].kind = kind;
    doc
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} ± {tolerance}"
    );
}

fn passes(skim: f64, axial_step_mm: f64) -> Report {
    let slot = |y, z| line(MoveKind::Cut, [-1.2, y, z], [5.2, y, z]);
    let mut doc = slot(0., -1.);
    let finish = slot(0., -1. - skim);
    doc.toolpaths.extend(finish.toolpaths.clone());
    doc.toolpaths.extend(finish.toolpaths);
    doc.toolpaths.extend(slot(0.5, -1. - skim).toolpaths);
    let config = ReplayConfig {
        min_mm: [0., -2., -2.],
        max_mm: [4., 2., 0.],
        pitch_mm: PITCH,
        axial_step_mm,
        path_step_mm: 0.1,
        angular_samples: 72,
        adaptive_step_mm: None,
        rpm: Some(MOTION.rpm),
    };
    analyze(&profile(), None, Policy::default(), &doc, config)
        .unwrap()
        .report
}

#[test]
fn thin_floor_recut_and_offset_wall_distinguish_previously_cleared_sectors() {
    // The 0.08 mm skim sits below the first coarse midpoint at 0.125 mm.
    // A same-floor recut then sees air, while a 0.5 mm offset sees one wall.
    let measurements = [0.25, 0.02].map(|step| {
        let report = passes(0.08, step);
        let mut result = [0.; 4];
        for (i, area) in [(1, 2. * 0.08), (3, 0.5 * 1.08)] {
            let loads = report
                .at_move(i, 0, 0.5)
                .unwrap()
                .reading
                .loads
                .expect("supported cut");
            // F = work per turn / circumference. The tool advances 0.1 mm/rev.
            let force = 1200. * 0.1 * area / (2. * PI);
            near(loads.mean_tangential_force_n, force, 0.05 * force);
            let volume = report
                .samples
                .iter()
                .filter(|s| s.path_index == i)
                .map(|s| s.reading.loads.unwrap().area_mm2 * s.distance_mm.unwrap())
                .sum::<f64>();
            near(volume, 4. * area, 0.05 * 4. * area);
            result[i - 1] = volume;
            result[i] = loads.peak_resultant_force_n;
        }
        assert!(
            report
                .samples
                .iter()
                .filter(|s| s.path_index == 2)
                .all(|s| s.reading.coverage == "air"
                    && s.reading.loads.unwrap().peak_resultant_force_n == 0.)
        );
        let exact = 4. * 2.5 * 1.08;
        near(report.predicted_removed_mm3.unwrap(), exact, 0.1);
        near(report.stock_removed_mm3.unwrap(), exact, 0.15);
        result
    });
    for (coarse, dense) in measurements[0].into_iter().zip(measurements[1]) {
        near(coarse, dense, 0.05 * dense);
    }
}

#[test]
fn one_cell_finish_has_support_across_the_flute_from_its_base() {
    // The support distance is pitch / sqrt(2). From the midpoint of this
    // skim that distance would reach the cleared region above the floor.
    let report = passes(PITCH, PITCH);
    let skim = report.at_move(1, 0, 0.5).unwrap().reading.loads.unwrap();
    near(skim.area_mm2, 2. * PITCH, 0.001);
}

#[test]
fn unsupported_floor_sliver_is_neither_clearance_nor_verified_contact() {
    let report = passes(0.01, 0.25);
    let skim = &report.at_move(1, 0, 0.5).unwrap().reading;
    assert_eq!(skim.coverage, "unresolved");
    assert!(skim.loads.is_none());
    assert!(report.predicted_removed_mm3.is_none());
}

fn drill_breakthrough(axial_step_mm: f64) -> [f64; 2] {
    let mut p = profile();
    p.family.name = "drill".into();
    p.family.geometry = "drill".into();
    p.tool.family = p.family.name.clone();
    p.tool.included_angle_deg = Some(90.);
    let calc = Calculator::new(&p, None, Policy::default()).unwrap();
    let doc = line(MoveKind::Plunge, [0.; 3], [0., 0., -3.2]);
    let path = &doc.toolpaths[0];
    let assembly = Assembly::new(
        Cutter::new(
            CutterShape::Drill {
                diameter: 2.,
                point_angle: FRAC_PI_2,
            },
            4.,
        )
        .unwrap(),
        AssemblyGeometry {
            stickout: p.tool.stickout_mm,
            shank_diameter: 2.,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), assembly);
    let blank = box_snapshot(
        Aabb3 {
            min: Point3::new(-1.5, -1.5, -2.),
            max: Point3::new(1.5, 1.5, 0.),
        },
        PITCH,
    )
    .unwrap();
    let (cut, samples) = blank
        .commit_with_engagement(
            path,
            &tools,
            CommitOptions {
                spindle_rpm: Some(MOTION.rpm),
                ..Default::default()
            },
            EngagementDensity {
                angular_samples: 24,
                axial_step_mm,
                path_step_mm: Some(0.04),
            },
            None,
        )
        .unwrap();
    near(cut.last_commit().unwrap().removed_mm3, 2. * PI, 0.08);
    let mut volume = 0.;
    let mut exit_force_integral = 0.;
    for s in samples {
        let [start, end] = s.interval_distance_mm;
        let depth = start.midpoint(end);
        let ds = end - start;
        let strict = calc.evaluate_engagement(&s.engagement, MOTION).unwrap();
        let load = strict.loads.unwrap_or_else(|| {
            assert_eq!(strict.coverage, "unresolved");
            assert!(depth >= 2.);
            let preview = calc.preview_engagement(&s.engagement, MOTION).unwrap();
            assert!(preview.partial);
            preview.loads.unwrap()
        });
        volume += ds * load.area_mm2;
        if (2. ..3.).contains(&depth) {
            // At depth 2 + u, the remaining point cuts radii u..1. The
            // mean force falls linearly as the active lip shrinks.
            let u = depth - 2.;
            near(load.area_mm2, PI * (1. - u * u), 0.12);
            near(load.mean_tangential_force_n, 120. * (1. - u), 2.5);
            exit_force_integral += ds * load.mean_tangential_force_n;
        } else if depth > 3. {
            assert_eq!(strict.coverage, "air");
        }
    }
    near(volume, 2. * PI, 0.08);
    near(exit_force_integral, 60., 1.5);
    [volume, exit_force_integral]
}

#[test]
fn drill_lip_unloads_progressively_as_the_point_breaks_through() {
    let coarse = drill_breakthrough(0.25);
    let dense = drill_breakthrough(0.02);
    near(coarse[0], dense[0], 0.08);
    near(coarse[1], dense[1], 1.5);
}
