use std::f64::consts::{FRAC_PI_2, TAU};

use chipwise_contact::{ClearanceScene, ObstacleKind, SweepOptions};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{
    Clearance, CubicSpline, CycleKind, Feed, HoleCycle, HoleTarget, MoveKind, MoveTag,
};
use chipwise_tools::ToolKind;

use super::{CHORD_FRACTION, Intent, Motion, SpanReplay, fixture, pose};
use crate::{Case, Fixture};

fn span<'a>(motion: &'a mut Motion, rpm: &'a mut Option<f64>, index: usize) -> SpanReplay<'a> {
    SpanReplay {
        motion,
        operation_index: 4,
        op_id: "finish",
        span: index,
        tool: 7,
        rpm,
    }
}

#[test]
fn analytic_arc_and_helix_remain_within_the_chord_budget() {
    let radius = 3.0;
    let tolerance = 0.05 * CHORD_FRACTION;
    let from = Point3::X * radius;
    let to = Point3::Y * radius;
    let arc = Curve3::arc_from_center(from, to, Point3::ZERO, Unit3::Z, 1e-9).unwrap();
    let helix = Curve3::helix(from, to + Point3::Z * 5.0, Point3::ZERO, Unit3::Z, 2, 1e-9).unwrap();

    for (curve, (turn, rise)) in [
        (arc, (FRAC_PI_2, 0.0)),
        (helix, (2.0 * TAU + FRAC_PI_2, 5.0)),
    ] {
        let mut motion = Motion::default();
        span(&mut motion, &mut None, 9)
            .curve(
                3,
                &curve,
                Unit3::Z,
                Intent::untagged(MoveKind::Cut, Feed::PerMinute(60.0)),
                tolerance,
            )
            .unwrap();
        assert!((motion.cycle_time_s - (radius * turn).hypot(rise)).abs() < 1e-10);
        for (index, movement) in motion.moves.iter().enumerate() {
            let origin = motion.origin(movement.line).unwrap();
            assert_eq!(
                (origin.op_id.as_str(), origin.span, origin.item),
                ("finish", 9, 3)
            );
            assert_eq!(movement.op, Some(4));
            for sample in 0..=100 {
                let fraction = sample as f64 / 100.0;
                let time = (index as f64 + fraction) / motion.moves.len() as f64;
                let (sin, cos) = (time * turn).sin_cos();
                let analytic = Point3::new(radius * cos, radius * sin, rise * time);
                assert!(
                    (analytic - origin.from.tip.lerp(origin.to.tip, fraction)).length()
                        <= tolerance + 1e-12
                );
            }
        }
        assert!(motion.origin(0).is_none());
    }
}

#[test]
fn spline_replay_reserves_clearance_margin_and_preserves_origin() {
    let curve = CubicSpline::new([
        Point3::ZERO,
        Point3::new(2.0, 2.0, 0.0),
        Point3::new(4.0, 2.0, 0.0),
        Point3::new(6.0, 0.0, 0.0),
    ])
    .unwrap();
    let tolerance = 0.01;
    let tag = MoveTag {
        pass: Some(7),
        source: vec![2],
        ..MoveTag::default()
    };
    let mut motion = Motion::default();
    span(&mut motion, &mut None, 9)
        .spline(
            &curve,
            Unit3::Z,
            Intent::new(MoveKind::Cut, Feed::PerMinute(60.0), tag.clone()),
            tolerance,
        )
        .unwrap();
    assert!((motion.cycle_time_s - curve.length()).abs() < 1e-12);
    assert_eq!(motion.origins.first().unwrap().from.tip, curve.point(0.0));
    assert_eq!(motion.origins.last().unwrap().to.tip, curve.point(1.0));
    assert!(motion.origins.len() > 1);
    for origin in &motion.origins {
        assert_eq!((origin.span, origin.item, &origin.tag), (9, 0, &tag));
        assert_eq!((origin.from.axis, origin.to.axis), (Unit3::Z, Unit3::Z));
        assert!(origin.chord_bound_mm > 0.0 && origin.chord_bound_mm <= tolerance);
    }
}

#[test]
fn peck_motion_accounts_for_return_reentry_dwell_and_feed_per_revolution() {
    let mut motion = Motion::default();
    span(&mut motion, &mut Some(600.0), 4)
        .cycle(
            Unit3::Z,
            HoleCycle {
                kind: CycleKind::Peck,
                feed: Feed::PerRevolution(0.1),
                dwell_s: None,
                peck: Some(2.0),
                reentry: Some(0.5),
                lift: None,
                shift: None,
                shift_angle: None,
                pitch: None,
            },
            &[HoleTarget {
                top: Point3::ZERO,
                depth: 5.0,
                retract: 1.0,
            }],
        )
        .unwrap();
    let heights: Vec<_> = motion
        .origins
        .iter()
        .map(|origin| origin.to.tip.z)
        .collect();
    assert_eq!(
        heights,
        [0.0, -2.0, 0.0, -1.5, -4.0, 0.0, -3.5, -5.0, 0.0, 1.0]
    );
    assert!((motion.cycle_time_s - (6.0 + 18.0 / 50.0)).abs() < 1e-12);

    let mut dwell = Motion::default();
    span(&mut dwell, &mut None, 1)
        .cycle(
            Unit3::Z,
            HoleCycle {
                kind: CycleKind::Dwell,
                feed: Feed::PerMinute(60.0),
                dwell_s: Some(3.5),
                peck: None,
                reentry: None,
                lift: None,
                shift: None,
                shift_angle: None,
                pitch: None,
            },
            &[HoleTarget {
                top: Point3::ZERO,
                depth: 4.0,
                retract: 0.0,
            }],
        )
        .unwrap();
    assert_eq!(dwell.moves.len(), 2);
    assert!((dwell.moves[1].t0 - dwell.moves[0].t1 - 3.5).abs() < 1e-12);
}

#[test]
fn radial_reposition_clears_the_surface_and_splits_a_half_turn() {
    let mut motion = Motion::default();
    span(&mut motion, &mut None, 2)
        .reposition(
            pose(Point3::Y, Unit3::Y),
            pose(Vec3::X - Vec3::Y, Unit3::NEG_Y),
            Clearance::Cylinder {
                point: Point3::ZERO,
                axis: Unit3::X,
                radius: 3.0,
            },
            0.01,
        )
        .unwrap();
    for origin in &motion.origins {
        assert!(origin.from.axis.angle_to(&origin.to.axis) < std::f64::consts::PI);
        if origin.item == 1 {
            for j in 0..=10 {
                let p = origin.from.tip.lerp(origin.to.tip, j as f64 / 10.0);
                assert!(p.y.hypot(p.z) >= 3.0 - 1e-12);
            }
        }
    }
    assert_eq!(motion.origins.first().unwrap().from.tip, Point3::Y);
    assert_eq!(motion.origins.last().unwrap().to.tip, Vec3::X - Vec3::Y);
}

#[test]
fn nearly_coplanar_reposition_retains_endpoints_after_time_has_elapsed() {
    let mut replay = Motion {
        cycle_time_s: 100.0,
        ..Motion::default()
    };
    let from = pose(Point3::new(1.0, 2.0, -1e-15), Unit3::Z);
    let to = pose(Point3::new(3.0, 4.0, -2e-15), Unit3::Z);
    span(&mut replay, &mut None, 2)
        .reposition(
            from,
            to,
            Clearance::Plane {
                point: Point3::ZERO,
                normal: Unit3::Z,
            },
            0.01,
        )
        .unwrap();
    let [origin] = replay.origins.as_slice() else {
        panic!("expected one clearance traverse");
    };
    assert_eq!((origin.from, origin.to, origin.item), (from, to, 1));
    assert!(replay.cycle_time_s > 100.0);
}

#[test]
fn fixture_sweep_resolves_the_link_to_its_canonical_span_and_item() {
    let fixture = Fixture::box_from_bounds("jaw", Point3::splat(-0.5), Point3::splat(0.5)).unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.5 }, 1.0).unwrap(),
        AssemblyGeometry {
            stickout: 2.0,
            shank_diameter: 0.5,
            neck: None,
            gauge_length: Some(2.0),
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut motion = Motion::default();
    let from = pose(Point3::new(-3.0, 0.0, 0.0), Unit3::Z);
    let to = pose(Point3::new(3.0, 0.0, 0.0), Unit3::Z);
    span(&mut motion, &mut None, 5)
        .interpolate(
            11,
            from,
            to,
            Intent::untagged(MoveKind::Link, Feed::Rapid),
            None,
        )
        .unwrap();
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh(fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
        .unwrap();
    let mut collisions = Vec::new();
    fixture::collect_collisions(
        &scene,
        &assembly,
        &motion,
        7,
        SweepOptions::default(),
        None,
        &mut collisions,
    )
    .unwrap();
    let [collision] = collisions.as_slice() else {
        panic!("expected one fixture hit");
    };
    let source = motion.origin(collision.line).unwrap();
    assert_eq!(
        (source.op_id.as_str(), source.span, source.item),
        ("finish", 5, 11)
    );
    assert_eq!(collision.fixture, "jaw");
    assert_eq!(collision.component, "cutter");
    assert!(collision.time_s > motion.moves[0].t0 && collision.time_s < motion.moves[0].t1);
    assert!(collision.point_mm.abs().max_element() <= 0.5 + 1e-7);
}

#[test]
fn finished_part_clearance_checks_the_shank_independently_of_the_cutter() {
    let min = Point3::new(-0.25, -0.25, 1.4);
    let max = Point3::new(0.25, 0.25, 1.6);
    let part = Fixture::box_from_bounds("part", min, max).unwrap().mesh;
    let mut case = Case::from_mesh(
        "test/part-clearance",
        "Part clearance",
        part,
        StockShape::Box {
            min: min.to_array(),
            max: max.to_array(),
        },
    );
    case.tools.push(crate::coupon::tool(
        "clearance-tool",
        7,
        ToolKind::FlatEndmill,
        0.5,
        1.0,
        2.0,
        None,
    ));
    let run = |tip_z| {
        let mut motion = Motion::default();
        span(&mut motion, &mut None, 0)
            .interpolate(
                0,
                pose(Point3::new(-2.0, 0.0, tip_z), Unit3::Z),
                pose(Point3::new(2.0, 0.0, tip_z), Unit3::Z),
                Intent::untagged(MoveKind::Cut, Feed::PerMinute(60.0)),
                None,
            )
            .unwrap();
        fixture::part_collisions(&case, &motion).unwrap()
    };
    let shank_hits = run(0.0);
    assert_eq!(shank_hits.len(), 1);
    assert_eq!(shank_hits[0].component, "shank");
    assert!(run(1.3).is_empty());
}

#[test]
fn swept_boxes_keep_a_collision_between_clear_rotary_endpoints() {
    use chipwise_contact::{ToolPose, clearance};

    let centre = Vec3::new(3.0, 3.0, 0.0) / 2.0_f64.sqrt();
    let min = centre - Vec3::splat(0.15);
    let max = centre + Vec3::splat(0.15);
    let obstacle = Fixture::box_from_bounds("jaw", min, max).unwrap();
    let bounds = [obstacle.mesh.bounds()];
    let mut scene = ClearanceScene::new();
    scene
        .add_mesh(obstacle.name, ObstacleKind::Fixture, &obstacle.mesh, 0.0)
        .unwrap();
    let assembly =
        crate::coupon::tool("rotary-tool", 7, ToolKind::FlatEndmill, 0.2, 1.0, 4.0, None)
            .assembly()
            .unwrap();
    let options = SweepOptions::default();
    for axis in [Unit3::X, Unit3::Y] {
        assert!(
            clearance(
                &scene,
                &assembly,
                ToolPose {
                    tip: Point3::ZERO,
                    axis,
                },
                options.tolerance
            )
            .unwrap()
            .ok
        );
    }
    let mut motion = Motion::default();
    span(&mut motion, &mut None, 5)
        .interpolate(
            11,
            pose(Point3::ZERO, Unit3::X),
            pose(Point3::ZERO, Unit3::Y),
            Intent::untagged(MoveKind::Link, Feed::Rapid),
            None,
        )
        .unwrap();
    let bands = assembly.bounding_cylinders();
    let run = |separation| {
        let mut collisions = Vec::new();
        fixture::collect_collisions(
            &scene,
            &assembly,
            &motion,
            7,
            options,
            separation,
            &mut collisions,
        )
        .unwrap();
        collisions
    };
    let exact = run(None);
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].component, "shank");
    assert_eq!(run(Some((&bounds, &bands))), exact);
}
