#[path = "contour/coupons.rs"]
mod coupons;
#[path = "contour/oracle.rs"]
mod oracle;
#[path = "contour/stock.rs"]
mod stock;

use std::collections::BTreeSet;

use chipwise_camcheck::Tier;
use chipwise_camcore::{
    axis::{ChartNormal, Fixed, TowardPoint},
    chart::CylinderChart,
    link::EntryStyle,
    pipeline::{PlanErrorKind, Stage},
};
use chipwise_geom::{
    Curve3, Point2, Point3, PointIn, Rigid, Unit3, Vec3,
    plane2d::{Contour2, Seg2, TabPlacement, TabShape},
};
use chipwise_ops_prismatic::contour::{Compensation, Lead, Side, Tabs};
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use coupons::{boss, compound_mount, groove, inside_pocket, lead_plate, tab_coupon};
use oracle::{Run, cuts, plan, plan_timed, verify};

#[test]
fn exterior_mixed_wall_and_even_stepdowns() {
    let (mut case, contour) = boss();
    let run = Run::xyz();
    let (path, elapsed) =
        plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    let levels: BTreeSet<_> = cuts(&path)
        .map(|movement| (movement.curve.start().z * 1e6).round() as i32)
        .collect();
    assert_eq!(levels, BTreeSet::from([-900_000, -600_000, -300_000]));
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    for edge in [0, 1, 5] {
        let wall = contour.boundaries[0].contour.segments()[edge].point_at(0.5);
        let center_distance = cuts(&path)
            .flat_map(|movement| {
                let samples = movement.curve.flatten(0.001);
                samples
                    .windows(2)
                    .map(|pair| {
                        let from = pair[0].truncate();
                        let step = pair[1].truncate() - from;
                        let fraction =
                            ((wall - from).dot(step) / step.length_squared()).clamp(0.0, 1.0);
                        wall.distance(from + fraction * step)
                    })
                    .collect::<Vec<_>>()
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            (center_distance - cutter_radius).abs() <= 0.01,
            "{wall}: {center_distance}"
        );
    }
    let report = verify(
        &mut case,
        path,
        &run,
        &["straight", "convex", "concave"],
        Tier::Fast,
        elapsed,
    );
    assert_arcs(&case, &run, 4);
    oracle::baseline("mixed-boss", &report);

    // Leave one full level of stock below the swept tool centre.
    let mut missing_floor = contour;
    missing_floor.floor += 0.30;
    let candidate = plan(
        &case,
        &missing_floor,
        &run,
        &Fixed(Unit3::Z),
        &oracle::plane(),
    )
    .unwrap();
    oracle::fails(&case, candidate, &run, "floor-through-cut");
}

#[test]
fn circular_outside_boss_posts_as_arcs() {
    let (mut case, contour) = coupons::circular_boss();
    let run = Run::xyz();
    let (path, elapsed) =
        plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    let report = verify(&mut case, path, &run, &["wall"], Tier::Fast, elapsed);
    assert_arcs(&case, &run, 2);
    oracle::baseline("round-boss", &report);
}

#[test]
fn circular_inside_wall_posts_as_arcs_and_reaches_the_floor() {
    let (mut case, contour) = inside_pocket();
    let run = Run::xyz();
    let (path, elapsed) =
        plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    let report = verify(
        &mut case,
        path,
        &run,
        &["pocket-wall", "floor"],
        Tier::Fast,
        elapsed,
    );
    assert_arcs(&case, &run, 2);
    oracle::baseline("round-pocket", &report);

    // Tessellate the CUT arcs within 0.1 micrometre so only the arc gate
    // should detect the regression. Keep linker motion and provenance intact.
    let mut flattened = case.operations[0].path.clone();
    for span in &mut flattened.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            *moves = moves
                .iter()
                .flat_map(|movement| {
                    let Curve3::Arc { .. } = movement.curve else {
                        return vec![movement.clone()];
                    };
                    if movement.kind != MoveKind::Cut {
                        return vec![movement.clone()];
                    }
                    movement
                        .curve
                        .flatten(0.0001)
                        .windows(2)
                        .map(|pair| {
                            let mut line = movement.clone();
                            line.curve = Curve3::line(pair[0], pair[1]).unwrap();
                            line
                        })
                        .collect()
                })
                .collect();
        }
    }
    case.operations[0].path = flattened;
    assert!(oracle::arc_gate(&case, &run, 2).is_err());
}

#[test]
fn wrong_side_and_missing_radius_gouge_in_replay() {
    let (mut case, mut contour) = inside_pocket();
    let mut run = Run::xyz();
    let (path, elapsed) =
        plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    verify(&mut case, path, &run, &["pocket-wall"], Tier::Fast, elapsed);

    // Let the deliberately wrong geometry reach the independent stock
    // oracle. The production planning path also checks against the part.
    run.protect_part = false;
    for side in [Side::Outside, Side::On] {
        contour.boundaries[0].side = side;
        let path = plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
        oracle::fails(&case, path, &run, "gouge/tolerance");
    }
}

#[test]
fn nominal_radius_in_wear_mode() {
    let (case, mut contour) = inside_pocket();
    let run = Run::xyz();
    let chart = oracle::plane();
    let computer = plan(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
    contour.compensation = Compensation::Wear;
    let wear = plan(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
    assert_eq!(
        cuts(&computer)
            .map(|movement| movement.curve.clone())
            .collect::<Vec<_>>(),
        cuts(&wear)
            .map(|movement| movement.curve.clone())
            .collect::<Vec<_>>(),
    );
    let tool_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    let nominal_radius = coupons::POCKET_RADIUS - tool_radius;
    assert!(cuts(&wear).all(|movement| {
        (movement.curve.start().truncate().length() - nominal_radius).abs() < 1e-8
    }));
}

#[test]
#[ignore = "TCP posting does not interpret canonical cutter compensation"]
fn wear_compensation_is_enabled_and_cancelled_in_nc() {
    let (mut case, mut contour) = inside_pocket();
    let run = Run::xyz();
    contour.compensation = Compensation::Wear;
    let path = plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    oracle::assign(&mut case, path, &["pocket-wall"]);
    let nc = oracle::post(&case, &run);
    let lines: Vec<_> = nc.lines().collect();
    let on = lines.iter().position(|line| {
        line.split_whitespace()
            .any(|word| matches!(word, "G41" | "G42"))
    });
    let on = on.expect("enable wear compensation on the lead");
    assert!(
        lines[on + 1..]
            .iter()
            .any(|line| line.split_whitespace().any(|word| word == "G40"))
    );
}

#[test]
fn holding_tab_retains_width_and_height() {
    let (mut case, mut contour) = tab_coupon();
    contour.tabs = Some(Tabs {
        placement: TabPlacement::Positions(vec![Point2::new(2.25, 0.0)]),
        shape: TabShape::Trapezoid { rise_per_mm: 1.0 },
        width: coupons::TAB_WIDTH,
        height: coupons::TAB_HEIGHT,
        corner_clearance: 0.1,
        on_finishing: false,
    });
    let run = Run::xyz();
    let chart = oracle::plane();
    let (path, elapsed) = plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
    let plateau = cuts(&path)
        .filter(|movement| {
            (movement.curve.start().z - (contour.floor + coupons::TAB_HEIGHT)).abs() < 1e-8
        })
        .max_by(|a, b| a.curve.length().total_cmp(&b.curve.length()))
        .expect("full-height cutting plateau")
        .curve;
    coupons::add_tab_probes(&mut case, plateau, contour.floor);
    let report = verify(&mut case, path, &run, &["top"], Tier::Fast, elapsed);
    oracle::baseline("holding-tab", &report);

    contour.tabs = None;
    let path = plan(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
    oracle::fails(&case, path, &run, "tab-height");
}

#[test]
fn lead_starts_in_air_and_rejects_plunge_into_stock() {
    let (mut case, mut contour) = lead_plate();
    let mut run = Run::xyz();
    run.entry.clear();
    run.lead_in = Lead::Arc(0.3);
    let chart = oracle::plane();
    let (path, elapsed) = plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
    let lead = path.spans.iter().find_map(|span| match span {
        Span::ConstantAxis { moves, .. } => {
            moves.iter().find(|motion| motion.kind == MoveKind::Lead)
        }
        _ => None,
    });
    let start = lead.expect("an air lead was selected").curve.start();
    assert!(start.x < -1.4, "{start}");
    assert!(path.spans.iter().all(|span| {
        match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .all(|motion| motion.kind != MoveKind::Plunge || motion.curve.end().x < -1.4),
            _ => true,
        }
    }));

    let guide = Point2::new(-0.8, 0.0);
    contour.boundaries[0].contour = Contour2::new(
        vec![Seg2::Line {
            from: guide,
            to: Point2::new(1.7, 0.0),
        }],
        false,
        1e-9,
    )
    .unwrap();
    let error = plan(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap_err();
    assert_eq!(error.stage, Stage::Linking, "{error}");
    assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry, "{error}");
    assert!(
        error
            .location
            .unwrap()
            .distance(guide.extend(contour.floor))
            < 1e-9
    );
    let report = verify(&mut case, path, &run, &[], Tier::Fast, elapsed);
    oracle::baseline("stock-entry", &report);
}

#[test]
fn compound_tilt_is_rigidly_equivalent_and_deterministic() {
    let (mut case, mut contour) = boss();
    contour.stepdown = 1.0;
    let run = Run::xyz();
    let reference = plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    oracle::assign(
        &mut case,
        reference.clone(),
        &["straight", "convex", "concave"],
    );
    let bytes: Vec<_> = [1, 4]
        .map(|threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    let mut copy = case.clone();
                    let path =
                        plan(&copy, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
                    oracle::assign(&mut copy, path, &["straight", "convex", "concave"]);
                    oracle::post(&copy, &run)
                })
        })
        .into();
    assert_eq!(bytes[0], bytes[1]);

    let tilt = compound_mount();
    let (mut tilted_case, _) = boss();
    tilted_case = tilted_case.transformed(&tilt).unwrap();
    tilted_case.id = "contour/compound-tilt".into();
    let chart = chipwise_camcore::chart::PlaneChart::new(
        Rigid::from_rotation_translation(coupons::compound_rotation(), Vec3::ZERO).unwrap(),
    );
    let axis = Unit3::new(coupons::compound_rotation() * Vec3::Z).unwrap();
    let mut run = Run::xyz();
    run.mounting = Some(tilt.inverse());
    let (tilted, elapsed) = plan_timed(&tilted_case, &contour, &run, &Fixed(axis), &chart).unwrap();
    let expected = cuts(&reference).collect::<Vec<_>>();
    let actual = cuts(&tilted).collect::<Vec<_>>();
    assert_eq!(expected.len(), actual.len());
    for (source, mapped) in expected.into_iter().zip(actual) {
        for fraction in [0.0, 0.5, 1.0] {
            let original = source.curve.point_at(source.curve.length() * fraction);
            let projected = mapped.curve.point_at(mapped.curve.length() * fraction);
            let back = tilt
                .inverse()
                .apply_point(PointIn::new(projected))
                .into_inner();
            assert!(original.distance(back) <= 1e-8);
        }
    }
    let report = verify(
        &mut tilted_case,
        tilted,
        &run,
        &["straight", "convex", "concave"],
        Tier::Fast,
        elapsed,
    );
    oracle::baseline("compound-tilt", &report);
}

#[test]
fn wrapped_contour_crosses_the_cylinder_seam() {
    let (mut case, contour, chart): (_, _, CylinderChart) = groove();
    let mut run = Run::xyz();
    run.machine = "xyza-table";
    run.spacing = 0.18;
    run.entry = vec![
        EntryStyle::RampAlongPass {
            ramp_angle: 35.0_f64.to_radians(),
        },
        EntryStyle::RampZigzag {
            ramp_angle: 35.0_f64.to_radians(),
        },
        EntryStyle::FromOutsideStock { max_distance: 24.0 },
    ];
    let (path, elapsed) = plan_timed(&case, &contour, &run, &ChartNormal, &chart).unwrap();
    let samples = oracle::simultaneous_cuts(&path).collect::<Vec<_>>();
    let [first, last] = [samples.first().unwrap(), samples.last().unwrap()];
    assert!((first.tip.x - coupons::GROOVE_START).abs() < 1e-8);
    assert!((last.tip.x - coupons::GROOVE_END).abs() < 1e-8);
    let rotation = samples
        .windows(2)
        .map(|pair| {
            let [a, b] = [pair[0].axis.get(), pair[1].axis.get()];
            a.cross(b).x.atan2(a.dot(b))
        })
        .sum::<f64>();
    assert!(
        (rotation - (coupons::GROOVE_END - coupons::GROOVE_START) * std::f64::consts::TAU / 10.0)
            .abs()
            < 1e-6
    );
    let report = verify(&mut case, path, &run, &["groove"], Tier::Fast, elapsed);
    oracle::baseline("cylinder-seam", &report);
}

#[test]
fn tool_axis_policy_drives_five_axis_contour() {
    let (mut case, contour) = coupons::tilted_ring();
    let mut run = Run::xyz();
    run.machine = "xyzac-table-table";
    let policy = TowardPoint(Point3::new(0.0, 0.0, 5.0));
    let (path, elapsed) = plan_timed(&case, &contour, &run, &policy, &oracle::plane()).unwrap();
    let samples: Vec<_> = oracle::simultaneous_cuts(&path).collect();
    assert!(samples.len() > 16);
    assert!(
        samples
            .iter()
            .all(|sample| sample.axis.angle_to(&Unit3::Z) > 0.05)
    );
    assert!(
        samples
            .iter()
            .any(|sample| sample.axis.angle_to(&samples[0].axis) > 0.1)
    );
    let report = verify(&mut case, path, &run, &["top"], Tier::Fast, elapsed);
    oracle::baseline("five-axis-ring", &report);
}

#[test]
#[ignore = "fine-pitch posted stock replay"]
fn fine_pitch_planar_wall_baselines() {
    let mut run = Run::xyz();
    run.spacing = 0.035;
    let chart = oracle::plane();
    for (name, (mut case, contour), targets) in [
        ("mixed-boss", boss(), &["straight", "convex", "concave"][..]),
        (
            "round-pocket",
            inside_pocket(),
            &["pocket-wall", "floor"][..],
        ),
    ] {
        let (path, elapsed) = plan_timed(&case, &contour, &run, &Fixed(Unit3::Z), &chart).unwrap();
        let report = verify(&mut case, path, &run, targets, Tier::Full, elapsed);
        oracle::baseline(name, &report);
    }
}

fn assert_arcs(case: &chipwise_camcheck::Case, run: &Run, minimum: usize) {
    let path: &Toolpath = &case.operations[0].path;
    assert!(
        cuts(path)
            .filter(|movement| matches!(movement.curve, Curve3::Arc { .. }))
            .count()
            >= minimum
    );
    oracle::arc_gate(case, run, minimum).unwrap();
}
