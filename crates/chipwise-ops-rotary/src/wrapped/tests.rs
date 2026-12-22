use std::f64::consts::TAU;

use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{Setup, profiles};

use super::*;

fn radial(theta: f64) -> Vec3 {
    Vec3::new(0.0, chipwise_trig::cos(theta), chipwise_trig::sin(theta))
}

#[test]
fn part_rotary_defines_the_wrap_axis_on_each_table_machine() {
    for (name, axis) in [("xyza-table", Unit3::X), ("xyzac-table-table", Unit3::Z)] {
        let machine = profiles::named(name).unwrap();
        let frame = WrapFrame::about_part_rotary(
            &machine,
            &Setup::default(),
            10.0,
            axis.any_orthonormal_pair().0,
        )
        .unwrap();
        assert!(frame.axis().angle_to(&axis) < 1e-12, "{name}");
    }
    for name in ["xyz", "xyzbc-head-head"] {
        let machine = profiles::named(name).unwrap();
        assert!(matches!(
            WrapFrame::about_part_rotary(&machine, &Setup::default(), 10.0, Unit3::Y),
            Err(WrapError::NoPartRotary)
        ));
    }
}

#[test]
fn reachability_follows_the_machine_orientation_set() {
    let setup = Setup::default();
    let about_x = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10.0, Unit3::Y).unwrap();
    let about_y = WrapFrame::on_cylinder(Point3::ZERO, Unit3::Y, 10.0, Unit3::Z).unwrap();
    let turn = 0.0..=TAU * 10.0;
    let single = profiles::named("xyza-table").unwrap();
    about_x
        .check_reachable(&single, &setup, turn.clone(), 1e-9)
        .unwrap();
    assert!(matches!(
        about_y.check_reachable(&single, &setup, turn.clone(), 1e-9),
        Err(WrapError::Unreachable { .. })
    ));
    // A machine with no rotary reaches only the one radial direction along its spindle.
    let fixed = profiles::named("xyz").unwrap();
    assert!(
        about_x
            .check_reachable(&fixed, &setup, turn.clone(), 1e-9)
            .is_err()
    );
    // Two rotaries reach every radial direction of either cylinder that their travel allows.
    let head = profiles::named("xyzbc-head-head").unwrap();
    let quarter = 0.0..=0.2 * TAU * 10.0;
    about_y
        .check_reachable(&head, &setup, quarter, 1e-9)
        .unwrap();
}

#[test]
fn unroll_keeps_every_turn_and_refuses_points_off_the_cylinder() {
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10.0, Unit3::Y).unwrap();
    // Two and a half turns of a helix, sampled a quarter turn apart.
    let points: Vec<_> = (0..=10)
        .map(|i| {
            let theta = TAU * f64::from(i) / 4.0 + 5.5;
            Vec3::new(f64::from(i), 0.0, 0.0) + 10.0 * radial(theta)
        })
        .collect();
    let path = frame.unroll(&points, 1e-6).unwrap();
    let travel = path.points().last().unwrap().y - path.points()[0].y;
    assert!((travel - 2.5 * TAU * 10.0).abs() < 1e-9, "{travel}");
    assert!(
        path.points()
            .windows(2)
            .all(|pair| (pair[1].y - pair[0].y - 0.25 * TAU * 10.0).abs() < 1e-9)
    );
    let off = [points[0], Vec3::new(1.0, 0.0, 0.0) + 10.2 * radial(0.3)];
    assert!(matches!(
        frame.unroll(&off, 0.01),
        Err(WrapError::OffCylinder { deviation_mm, .. }) if (deviation_mm - 0.2).abs() < 1e-9
    ));
}

mod pocket {
    use chipwise_camcore::{
        chart::CylinderChart,
        pattern::{Pass, Pattern, PatternCtx},
    };
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point2, Point3, Unit3, plane2d::Region2, tolerance::ToleranceBudget};
    use chipwise_toolpath::{MoveKind, OpId, PoseSample};

    use crate::wrapped::WrappedPocket;

    const RADIUS: f64 = 10.0;
    const CUTTER: f64 = 1.5;
    const HALF: f64 = 5.0;

    fn generate(
        pocket: &WrappedPocket,
        radius: f64,
        diameter: f64,
        tolerance: &ToleranceBudget,
    ) -> Vec<Pass> {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, radius, Unit3::Y).unwrap();
        let cutter = Cutter::new(CutterShape::Flat { diameter }, 12.).unwrap();
        pocket
            .generate(&PatternCtx {
                op: &OpId("pocket".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance,
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            })
            .unwrap()
    }

    /// Each level's depth, its ramp and rows up to the wall lead point, and its wall loop.
    fn passes(pocket: &WrappedPocket) -> Vec<(f64, Vec<PoseSample>, Vec<PoseSample>)> {
        let generated = generate(pocket, RADIUS, 2. * CUTTER, &ToleranceBudget::finishing());
        // The whole pocket is one continuous pass. Each level ends with its
        // wall loop, bracketed by the two lead moves.
        let [Pass::Poses { info, samples }] = generated.as_slice() else {
            panic!("expected one pose pass, got {}", generated.len());
        };
        assert!(info.prepared_entry);
        let mut levels = Vec::new();
        let mut rest = samples.as_slice();
        let mut depth = pocket.start_level;
        let lead = |s: &PoseSample| s.kind == MoveKind::Lead;
        while !rest.is_empty() {
            // Leads turn the tool onto the wall's ruling and translate it on;
            // the loop is the cut between them; then the leads reverse.
            let on = rest.iter().position(lead).unwrap();
            let first = on + rest[on..].iter().position(|s| !lead(s)).unwrap();
            let off = first + rest[first..].iter().position(lead).unwrap();
            let end = off
                + rest[off..]
                    .iter()
                    .position(|s| !lead(s))
                    .unwrap_or(rest.len() - off);
            assert_eq!(rest[end - 1].tip, rest[on - 1].tip);
            assert_eq!(
                rest[off].axis,
                rest[first - 1].axis,
                "the lead off is a translation"
            );
            depth -= pocket.stepdown;
            levels.push((depth, rest[..on].to_vec(), rest[first - 1..off].to_vec()));
            rest = &rest[end..];
        }
        levels
    }

    fn pocket() -> WrappedPocket {
        WrappedPocket {
            region: Region2::rectangle(Point2::new(6.0, -HALF), Point2::new(18.0, HALF)).unwrap(),
            start_level: 0.0,
            final_level: -2.0,
            stepdown: 1.0,
            stepover: 1.8,
            wall_allowance: 0.0,
            ramp_angle: 5.0_f64.to_radians(),
            wall_pass: true,
            cut_feed_mm_min: 240.0,
            slot_ends: None,
            around: false,
        }
    }

    fn polar(sample: &PoseSample) -> (f64, f64) {
        (
            chipwise_trig::hypot(sample.tip.y, sample.tip.z),
            chipwise_trig::atan2(sample.tip.z, sample.tip.y),
        )
    }

    #[test]
    fn staggered_ports_keep_the_radial_tool_inside_the_periodic_footprint() {
        use super::{WrapFrame, radial, staggered};
        let mut loops = staggered();
        for seam in [0.0_f64, 0.93, -1.21] {
            let frame = WrapFrame::on_cylinder(
                Point3::ZERO,
                Unit3::X,
                RADIUS,
                Unit3::new(radial(seam)).unwrap(),
            )
            .unwrap();
            let floor = frame.floor_loops(&loops, 1e-9).unwrap();
            let cut = WrappedPocket {
                region: floor.region,
                around: floor.around,
                final_level: floor.level,
                wall_pass: false,
                ..pocket()
            };
            let mut full = [false; 36];
            let mut lands = [false; 2];
            for pass in generate(&cut, RADIUS, 2. * CUTTER, &ToleranceBudget::finishing()) {
                let Pass::Poses { samples, .. } = pass else {
                    panic!()
                };
                for sample in &samples {
                    let (r, t) = polar(sample);
                    if r > RADIUS + 1e-7 {
                        continue;
                    }
                    let x = sample.tip.x;
                    let theta = (t + seam).to_degrees().rem_euclid(360.);
                    if r < 8.01 && x > 9.5 && x < 12.5 {
                        full[(theta / 10.).floor() as usize] = true;
                    }
                    for (i, (lo, angle)) in [(5., 0.), (14., 180.)].into_iter().enumerate() {
                        // Exact distance on the flat radial end of the tool.
                        // Axis-parallel distance and distance along its tangent
                        // to the nearest radial plane of the protected sector.
                        let dx = (x - x.clamp(lo, lo + 3.)).abs();
                        let a = (theta - angle).rem_euclid(360.);
                        let d = (a - 210.).max(0.).min(360. - a).to_radians();
                        if dx == 0. && r < 8.01 {
                            lands[i] = true;
                        }
                        if d < std::f64::consts::FRAC_PI_2 {
                            assert!(
                                chipwise_trig::hypot(dx, r * chipwise_trig::tan(d))
                                    >= CUTTER - 1e-5,
                                "x={x} r={r} angle={theta} {i}"
                            );
                        }
                    }
                }
            }
            assert!(full.into_iter().all(|cut| cut));
            assert_eq!(lands, [true, true]);
            loops.reverse();
            for path in &mut loops {
                path.reverse();
            }
        }
    }
    #[test]
    fn joining_copies_does_not_fill_a_thin_physical_exclusion() {
        let half = std::f64::consts::PI * RADIUS;
        let band = Region2::rectangle(Point2::new(0., -half), Point2::new(22., half)).unwrap();
        let stop = Region2::rectangle(Point2::new(10.9995, -2.), Point2::new(11.0005, 2.)).unwrap();
        let cut = WrappedPocket {
            region: band
                .boolean(
                    &stop,
                    chipwise_geom::BooleanOp::Difference,
                    Default::default(),
                )
                .unwrap()
                .region,
            around: true,
            wall_pass: false,
            ..pocket()
        };
        let mut reached = false;
        for pass in generate(&cut, RADIUS, 2. * CUTTER, &ToleranceBudget::finishing()) {
            let Pass::Poses { samples, .. } = pass else {
                panic!()
            };
            for sample in &samples {
                let (r, a) = polar(sample);
                if r <= RADIUS && (a * RADIUS).abs() < 1.9 {
                    assert!((sample.tip.x - 11.).abs() >= CUTTER + 0.0005 - 1e-6);
                    reached = true;
                }
            }
        }
        assert!(reached);
    }
    #[test]
    fn rows_ramp_in_and_keep_the_radial_footprint_inside_the_walls() {
        let passes = passes(&pocket());
        assert_eq!(passes.len(), 2);
        for (level, (depth, samples, _)) in passes.iter().enumerate() {
            let radius = RADIUS + depth;
            // The ramp starts above the previous level and never goes below
            // this one. The first starts higher above the material surface.
            let clearance = if level == 0 { 1.0 } else { 0.2 };
            let ramp = samples
                .iter()
                .position(|s| s.kind == MoveKind::Ramp)
                .unwrap();
            let (first, _) = polar(&samples[ramp - 1]);
            assert!((first - (radius + 1.0 + clearance)).abs() < 0.01, "{first}");
            let limit = HALF / RADIUS - chipwise_trig::atan(CUTTER / radius);
            for sample in samples {
                let (r, theta) = polar(sample);
                assert!(r > radius - 1e-9);
                assert!(sample.axis.get().distance(sample.tip.with_x(0.0) / r) < 1e-9);
                assert!(theta.abs() <= limit + 1e-9, "{theta} beyond {limit}");
                assert!((6.0 + CUTTER..=18.0 - CUTTER).contains(&sample.tip.x));
            }
            let step = samples
                .windows(2)
                .map(|pair| pair[0].axis.angle_to(&pair[1].axis))
                .fold(0.0, f64::max);
            assert!(step < 0.05, "a chord turns {step} rad");
            let reach = samples
                .iter()
                .filter(|sample| sample.kind == MoveKind::Cut)
                .map(|sample| polar(sample).1.abs())
                .fold(0.0, f64::max);
            assert!(
                limit - reach < 0.01 / radius,
                "rows stop {reach} short of {limit}"
            );
            let ramps: Vec<_> = samples
                .windows(2)
                .filter(|pair| pair[1].kind == MoveKind::Ramp)
                .collect();
            assert!(!ramps.is_empty());
            for pair in ramps {
                let [(r0, t0), (r1, t1)] = [polar(&pair[0]), polar(&pair[1])];
                let slope = (r0 - r1) / ((t1 - t0).abs() * r1);
                assert!(
                    slope <= chipwise_trig::tan(5.0_f64.to_radians()) * 1.02 + 1e-9,
                    "{slope}"
                );
            }
        }
    }

    #[test]
    fn wall_passes_put_the_flank_on_radial_walls() {
        for (depth, _, cut) in &passes(&pocket()) {
            let radius = RADIUS + depth;
            assert_eq!(cut.first().unwrap().tip, cut.last().unwrap().tip);
            let mut on_axial_wall = 0;
            for sample in cut {
                let axis = sample.axis.get();
                // The end face is at the floor radius measured along the tool
                // axis, raised only by the circumscribing allowance.
                let height = sample.tip.dot(axis) - radius;
                assert!((0.0..0.01).contains(&height), "{height}");
                let ruling = chipwise_trig::atan2(axis.z, axis.y);
                if (ruling.abs() - HALF / RADIUS).abs() < 1e-9 {
                    // On a wall along the axis the tool axis is the wall's ruling
                    // and the tool centre is one cutter radius inside it.
                    let inward = -ruling.signum()
                        * Point3::new(0.0, -chipwise_trig::sin(ruling), chipwise_trig::cos(ruling));
                    assert!((sample.tip.dot(inward) - CUTTER).abs() < 0.002);
                    on_axial_wall += 1;
                } else if ruling.abs() < HALF / RADIUS - 0.2 {
                    // On a wall around the part the tool is radial and one radius inside.
                    let inset = (sample.tip.x - 6.0).min(18.0 - sample.tip.x);
                    assert!((inset - CUTTER).abs() < 0.002, "{inset}");
                    assert!((polar(sample).0 - radius).abs() < 0.01);
                }
            }
            assert!(on_axial_wall >= 4);
        }
    }

    #[test]
    fn wall_leads_keep_both_flanks_within_the_requested_axial_allowance() {
        let tolerance = ToleranceBudget::new(0.1, [0.03, 0.03, 0.02, 0.01, 0.01]).unwrap();
        for (radius, lo, width, diameter, depth, leave, around) in [
            (26., 24., 8., 6., 4.5, 0., false),
            (25., 17., 10., 8., 4., 0., false),
            (26., 24., 8., 6., 4.5, 0.3, true),
            (26., 24., 8., 4., 4.5, 0., false),
        ] {
            let arc = if around {
                std::f64::consts::TAU * radius
            } else {
                2.5 * radius
            };
            let groove = WrappedPocket {
                region: Region2::rectangle(Point2::new(lo, -arc), Point2::new(lo + width, 0.))
                    .unwrap(),
                final_level: -depth,
                stepdown: depth / 2.,
                wall_allowance: leave,
                around,
                ..pocket()
            };
            let passes = generate(&groove, radius, diameter, &tolerance);
            let mut leads = 0;
            for pass in passes {
                let Pass::Poses { samples, .. } = pass else {
                    panic!()
                };
                for pair in samples.windows(2).filter(|p| p[1].kind == MoveKind::Lead) {
                    leads += 1;
                    // All axes are normal to X. Linear interpolation keeps the
                    // whole sweep between the endpoint extremes in X.
                    for sample in pair {
                        let x = sample.tip.x;
                        assert_eq!(sample.axis.get().x, 0.);
                        let gap = (x - lo).min(lo + width - x) - diameter * 0.5;
                        assert!(gap >= leave, "Ø{diameter} at X{x} leaves {gap} mm");
                    }
                }
            }
            assert!(leads >= if around { 8 } else { 4 });
        }
    }

    #[test]
    fn separate_row_pieces_still_ramp_from_above_the_bar_at_each_level() {
        let contours = [0., 10.].map(|x| {
            Region2::rectangle(Point2::new(x, -HALF), Point2::new(x + 4., HALF))
                .unwrap()
                .components()[0]
                .outer
                .clone()
        });
        let grooves = WrappedPocket {
            region: Region2::from_contours(contours.into(), 1e-9).unwrap(),
            stepover: 0.5,
            ..pocket()
        };
        let passes = generate(&grooves, RADIUS, 2. * CUTTER, &ToleranceBudget::finishing());
        let mut pieces = 0;
        for pass in passes {
            let Pass::Poses { samples, .. } = pass else {
                panic!()
            };
            if samples[1].kind == MoveKind::Ramp {
                pieces += 1;
                assert!(polar(&samples[0]).0 > RADIUS);
            }
        }
        assert_eq!(pieces, 4, "two separated grooves, two levels each");
    }

    #[test]
    fn pockets_the_cutter_cannot_enter_are_refused() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Y).unwrap();
        let cutter = Cutter::new(
            CutterShape::Flat {
                diameter: 2.0 * CUTTER,
            },
            6.0,
        )
        .unwrap();
        let attempt = |pocket: WrappedPocket| {
            pocket
                .generate(&PatternCtx {
                    op: &OpId("pocket".into()),
                    chart: &chart,
                    region: None,
                    cutter: &cutter,
                    tolerance: &ToleranceBudget::finishing(),
                    stock: None,
                    depth: 0.0,
                    cancellation: &Default::default(),
                })
                .map(|passes| passes.len())
        };
        let narrow = WrappedPocket {
            region: Region2::rectangle(Point2::new(6.0, -1.4), Point2::new(18.0, 1.4)).unwrap(),
            ..pocket()
        };
        assert!(attempt(narrow).is_err());
        let near_axis = WrappedPocket {
            final_level: -7.5,
            ..pocket()
        };
        assert!(
            attempt(near_axis)
                .unwrap_err()
                .to_string()
                .contains("at most")
        );
        let band = WrappedPocket {
            region: Region2::rectangle(Point2::new(6.0, 0.0), Point2::new(18.0, 62.0)).unwrap(),
            ..pocket()
        };
        assert!(attempt(band).unwrap_err().to_string().contains("one turn"));
    }

    /// A helical groove, 4 mm wide and 14 mm in lead, winding 1.2 turns:
    /// its rows run along it with the table turning on past a full turn.
    /// One whose turns come within the cutter of each other is refused
    /// (#354).
    #[test]
    fn a_helical_groove_winds_past_one_turn() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Y).unwrap();
        let cutter = Cutter::new(
            CutterShape::Flat {
                diameter: 2.0 * CUTTER,
            },
            6.0,
        )
        .unwrap();
        let period = std::f64::consts::TAU * RADIUS;
        let groove = |lead: f64, width: f64, wall_allowance: f64| {
            let turns = 1.2;
            let rise = lead * turns;
            let loops = vec![vec![
                Point2::new(6.0, 0.0),
                Point2::new(6.0 + width, 0.0),
                Point2::new(6.0 + width + rise, turns * period),
                Point2::new(6.0 + rise, turns * period),
            ]];
            let contours = loops
                .into_iter()
                .map(|points| {
                    let segments = (0..points.len())
                        .map(|i| chipwise_geom::plane2d::Seg2::Line {
                            from: points[i],
                            to: points[(i + 1) % points.len()],
                        })
                        .collect();
                    chipwise_geom::plane2d::Contour2::new(segments, true, 1e-9).unwrap()
                })
                .collect();
            WrappedPocket {
                region: Region2::from_contours(contours, 1e-9).unwrap(),
                wall_allowance,
                ..pocket()
            }
            .generate(&PatternCtx {
                op: &OpId("groove".into()),
                chart: &chart,
                region: None,
                cutter: &cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: 0.0,
                cancellation: &Default::default(),
            })
        };
        let helix = |lead: f64| groove(lead, 4.0, 0.);
        let passes = helix(14.0).unwrap();
        // The lead stays inside this narrow helix, so the next level can
        // ramp from the previous cut without returning above the bar.
        let [Pass::Poses { samples, .. }] = passes.as_slice() else {
            panic!("expected one continuous pass, got {}", passes.len());
        };
        let ramps: Vec<_> = samples
            .windows(2)
            .filter(|p| p[0].kind != MoveKind::Ramp && p[1].kind == MoveKind::Ramp)
            .map(|p| polar(&p[0]).0)
            .collect();
        assert_eq!(ramps.len(), 2);
        assert!(ramps[0] > RADIUS);
        assert!((RADIUS - 1.0..RADIUS).contains(&ramps[1]));
        // The table turns on past a whole turn without unwinding.
        let mut turned = 0.0_f64;
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for pair in samples.windows(2) {
            let step = polar(&pair[1]).1 - polar(&pair[0]).1;
            turned += (step + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                - std::f64::consts::PI;
            (low, high) = (low.min(turned), high.max(turned));
        }
        assert!(high - low > std::f64::consts::TAU, "{}", high - low);
        // Cuts run along the groove: the tool moves along the axis as it turns.
        let along = samples
            .windows(2)
            .filter(|pair| pair[1].kind == MoveKind::Cut)
            .filter(|pair| (pair[1].tip.x - pair[0].tip.x).abs() > 1e-6)
            .count();
        assert!(along > 10, "{along}");
        let tight = helix(5.0).unwrap_err().to_string();
        assert!(tight.contains("one turn"), "{tight}");
        // A groove as wide as the cutter is cut as a slot: one row down its
        // middle at each level, the same distance from both walls (#364).
        // Across its slant it is as wide as the cutter.
        let width = 2.0 * CUTTER / 0.97;
        let too_tight = groove(14., width, 0.1).unwrap_err();
        assert!(too_tight.to_string().contains("each wall"));
        assert!(groove(14., width + 1., 0.1).is_ok());
        let slot = groove(14.0, width, 0.).unwrap();
        let cuts: Vec<&PoseSample> = slot
            .iter()
            .flat_map(|pass| match pass {
                Pass::Poses { samples, .. } => samples.iter(),
                _ => panic!("expected pose passes"),
            })
            .filter(|sample| sample.kind == MoveKind::Cut)
            .collect();
        assert!(cuts.len() > 10);
        // The rows at the floor; moves between levels run elsewhere.
        let floor = cuts
            .iter()
            .map(|sample| polar(sample).0)
            .fold(f64::INFINITY, f64::min);
        for sample in cuts
            .into_iter()
            .filter(|sample| polar(sample).0 < floor + 0.02)
        {
            // The groove's middle, half its width in from its lower edge,
            // which climbs 14 mm a turn.
            let (_, angle) = polar(sample);
            let turn = angle.rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
            // The chart may turn either way about the axis.
            let off = |turn: f64| {
                let offset = (sample.tip.x - 6.0 - 0.5 * width - 14.0 * turn).rem_euclid(14.0);
                offset.min(14.0 - offset)
            };
            let offset = off(turn).min(off(1.0 - turn));
            assert!(offset < 0.1, "{offset} at {:?}", sample.tip);
        }
        assert!(groove(14.0, 2.0 * CUTTER - 0.3, 0.).is_err());
    }
}

#[test]
fn a_cylindrical_floor_face_gives_the_pocket_region_and_floor() {
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
    // A floor patch at radius 8, x 6..18, angles -0.5..0.5 from +Y, as a grid.
    let (rows, columns) = (6, 10);
    let mut vertices = Vec::new();
    for i in 0..=rows {
        for j in 0..=columns {
            let x = 6.0 + 12.0 * f64::from(i) / f64::from(rows);
            let theta = -0.5 + f64::from(j) / f64::from(columns);
            vertices.push(Vec3::new(x, 0.0, 0.0) + 8.0 * radial(theta));
        }
    }
    let at = |i: u32, j: u32| i * (columns + 1) + j;
    let mut triangles = Vec::new();
    for i in 0..rows {
        for j in 0..columns {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    let count = triangles.len();
    let mesh = TriMesh::new(
        vertices,
        triangles,
        vec![FaceId(7); count],
        vec![FaceInfo {
            id: FaceId(7),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10.0, Unit3::Y).unwrap();
    let super::WrappedFloor {
        region,
        level: floor,
        around,
    } = frame.floor_face(&mesh, FaceId(7), 1e-6).unwrap();
    assert!(!around);
    assert!((floor + 2.0).abs() < 1e-9, "{floor}");
    let bounds = region.bounds();
    assert!((bounds.min.x - 6.0).abs() < 1e-9 && (bounds.max.x - 18.0).abs() < 1e-9);
    // Arc lengths at the reference radius: half a radian is 5 mm at r = 10.
    assert!((bounds.min.y.abs() - 5.0).abs() < 1e-9 && (bounds.max.y.abs() - 5.0).abs() < 1e-9);
    assert!(
        (region.area() - 12.0 * 10.0).abs() < 1e-6,
        "{}",
        region.area()
    );
    // A face off the axis is refused.
    let offset =
        WrapFrame::on_cylinder(Point3::new(0.0, 0.5, 0.0), Unit3::X, 10.0, Unit3::Y).unwrap();
    assert!(matches!(
        offset.floor_face(&mesh, FaceId(7), 0.01),
        Err(WrapError::OffCylinder { .. })
    ));
}

#[test]
fn a_floor_around_the_part_gives_one_turn_of_a_band() {
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
    // A groove floor at radius 8 between x 8 and 16, all the way around.
    let (rows, columns) = (4, 48);
    let mut vertices = Vec::new();
    for i in 0..=rows {
        for j in 0..columns {
            let x = 8.0 + 8.0 * f64::from(i) / f64::from(rows);
            let theta = std::f64::consts::TAU * f64::from(j) / f64::from(columns);
            vertices.push(Vec3::new(x, 0.0, 0.0) + 8.0 * radial(theta));
        }
    }
    let at = |i: u32, j: u32| i * columns + j % columns;
    let mut triangles = Vec::new();
    for i in 0..rows {
        for j in 0..columns {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    let count = triangles.len();
    let mesh = TriMesh::new(
        vertices,
        triangles,
        vec![FaceId(7); count],
        vec![FaceInfo {
            id: FaceId(7),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10.0, Unit3::Y).unwrap();
    let floor = frame.floor_face(&mesh, FaceId(7), 1e-6).unwrap();
    assert!(floor.around);
    assert!((floor.level + 2.0).abs() < 1e-9, "{}", floor.level);
    let bounds = floor.region.bounds();
    let half = std::f64::consts::PI * 10.0;
    assert!((bounds.min.x - 8.0).abs() < 1e-9 && (bounds.max.x - 16.0).abs() < 1e-9);
    assert!((bounds.min.y + half).abs() < 1e-9 && (bounds.max.y - half).abs() < 1e-9);
    assert!((floor.region.area() - 8.0 * 2.0 * half).abs() < 1e-6);
}

#[test]
fn a_manual_sector_loop_at_the_chart_seam_is_local_and_radial() {
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 12.0, Unit3::Y).unwrap();
    let point = |x, angle| Vec3::new(x, 0., 0.) + radial(angle) * 10.;
    // Cross the atan2 branch on the side opposite the reference normal.
    let a = std::f64::consts::PI - 0.18;
    let b = std::f64::consts::PI + 0.18;
    let path = vec![
        point(2., a),
        point(5., a),
        point(5., b),
        point(2., b),
        point(2., a),
    ];
    let floor = frame
        .floor_loops(std::slice::from_ref(&path), 1e-8)
        .unwrap();
    let extent = floor.region.bounds().extent();
    assert!(!floor.around);
    assert!((floor.level + 2.).abs() < 1e-8);
    assert!((extent.x - 3.).abs() < 1e-8 && (extent.y - 12. * 0.36).abs() < 1e-8);
    let mut reverse = path;
    reverse.reverse();
    let floor_rev = frame.floor_loops(&[reverse], 1e-8).unwrap();
    assert!((floor_rev.region.area() - floor.region.area()).abs() < 1e-8);
}

#[test]
fn long_track_keeps_its_far_inner_wire_across_the_seam() {
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10., Unit3::Y).unwrap();
    let point = |x, a: f64| Point3::X * x + radial(a.to_radians()) * 8.;
    let track = vec![
        point(0., 100.),
        point(0., 220.),
        point(0., 350.),
        point(6., 350.),
        point(6., 220.),
        point(6., 100.),
        point(0., 100.),
    ];
    let hole = |begin| {
        vec![
            point(2., begin),
            point(2., begin + 15.),
            point(4., begin + 15.),
            point(4., begin),
            point(2., begin),
        ]
    };
    let mut loops = [track, hole(110.), hole(310.)];
    for _ in 0..3 {
        let floor = frame.floor_loops(&loops, 0.01).unwrap();
        let [component] = floor.region.components() else {
            panic!("hole became a separate pocket")
        };
        assert_eq!(component.holes.len(), 2);
        assert!((floor.region.area() - 10. * (6. * 250. - 4. * 15.) * TAU / 360.).abs() < 1e-8);
        loops.rotate_left(1);
        for path in &mut loops {
            path.reverse();
        }
    }
}

#[test]
fn physical_ports_do_not_turn_into_exterior_trims_at_the_chart_cut() {
    let point = |x, angle: f64| Point3::X * x + radial(angle.to_radians()) * 8.;
    let rim = |x| {
        (0..=8)
            .map(|i| point(x, 45. * i as f64))
            .collect::<Vec<_>>()
    };
    let port = |x, a| {
        vec![
            point(x, a - 5.),
            point(x + 1., a - 5.),
            point(x + 1., a + 5.),
            point(x, a + 5.),
            point(x, a - 5.),
        ]
    };
    let mut loops = [rim(0.), rim(10.), port(1., 180.), port(7., 32.)];
    for angle in [0., 32., -148., 179., 90.] {
        let frame = WrapFrame::on_cylinder(
            Point3::ZERO,
            Unit3::X,
            10.,
            Unit3::new(radial(f64::to_radians(angle))).unwrap(),
        )
        .unwrap();
        let floor = frame.floor_loops(&loops, 1e-9).unwrap();
        assert!(floor.around);
        assert!((floor.region.area() - (10. * 360. - 20.) * TAU * 10. / 360.).abs() < 1e-7);
        assert_eq!(floor.region.components()[0].holes.len(), 2);
        loops.rotate_left(1);
        for path in &mut loops {
            path.reverse();
        }
    }
}

#[test]
fn unresolved_half_turn_does_not_choose_a_side_by_rounding() {
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10., Unit3::Y).unwrap();
    let a = Point3::Y * 8.;
    let b = -a;
    for path in [
        vec![a, b, b + Point3::X, a + Point3::X, a],
        vec![a, Point3::Z * 8., b],
    ] {
        assert!(matches!(
            frame.project_loops(&[path]),
            Err(WrapError::AmbiguousTurn)
        ));
    }
    assert!(matches!(
        frame.unroll(&[a, b], 2.1),
        Err(WrapError::AmbiguousTurn)
    ));
    assert!(frame.unroll(&[a, Point3::Z * 8., b], 2.1).is_ok());
}

fn staggered() -> Vec<Vec<Point3>> {
    let point = |x, a: f64| Point3::X * x + radial(a.to_radians()) * 8.;
    let rim = |x| (0..=8).map(|i| point(x, 45. * i as f64)).collect();
    let port = |x, a| {
        vec![
            point(x, a),
            point(x + 3., a),
            point(x + 3., a + 105.),
            point(x + 3., a + 210.),
            point(x, a + 210.),
            point(x, a + 105.),
            point(x, a),
        ]
    };
    vec![rim(0.), rim(22.), port(5., 0.), port(14., 180.)]
}

#[test]
fn staggered_ports_can_cover_every_possible_angular_cut() {
    let mut loops = staggered();
    for angle in [0., 37., -149., 93., 180.] {
        let frame = WrapFrame::on_cylinder(
            Point3::ZERO,
            Unit3::X,
            10.,
            Unit3::new(radial(f64::to_radians(angle))).unwrap(),
        )
        .unwrap();
        let floor = frame.floor_loops(&loops, 1e-9).unwrap();
        assert!(floor.around);
        let period = TAU * 10.;
        assert!((floor.region.area() - (22. - 6. * 210. / 360.) * period).abs() < 1e-5);
        let start = floor.region.bounds().min.y;
        for i in 0..360 {
            let theta = i as f64 + 0.5;
            let arc = ((theta - angle).to_radians() * 10. - start).rem_euclid(period) + start;
            for (x, excluded) in [
                (6., theta < 210.),
                (15., theta > 180. || theta < 30.),
                (11., false),
            ] {
                let gap = floor.region.signed_clearance(Point2::new(x, arc));
                assert_eq!(gap < 0., excluded, "x={x} angle={theta} seam={angle}");
            }
        }
        loops.rotate_left(1);
        for path in &mut loops {
            path.reverse();
        }
    }
}

#[test]
fn staggered_ports_need_a_real_band_and_disjoint_physical_trims() {
    let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10., Unit3::Y).unwrap();
    let mut loops = staggered();
    assert!(frame.project_loops(&loops[1..]).is_err());
    // Angular overlap with a physical gap was valid. Collapse the axial
    // gap and these same two trims intersect, including on the next turn.
    for p in &mut loops[3] {
        p.x -= 8.;
    }
    assert!(frame.project_loops(&loops).is_err());
    for p in &mut loops[3] {
        p.x += 14.;
    }
    assert!(frame.project_loops(&loops).is_err());
}
