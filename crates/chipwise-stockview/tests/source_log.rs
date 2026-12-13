//! A logged stock source records every question it is asked and its exact
//! answer, without changing the answer, and replays the record on another
//! snapshot.

mod support;

use chipwise_contact::{
    BoundaryTriangle, ContactBackend, DistanceSource, ToolPose, clearance_batch,
};
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_stockview::{AnalyticStock, DexelStock, SourceLog, StockBlank, StockView};
use support::*;

/// An 8 x 8 x 4 block with a slot along Y = 4, so its boundary is no box.
fn slotted() -> DexelStock {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(8.0, 8.0, 4.0))),
        settings(0.25),
    )
    .unwrap();
    let slot = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(2.0, 4.0, 2.0), p(6.0, 4.0, 2.0)])],
    );
    commit(&blank, &slot, &table(&[("flat", flat(1.0, 3.0))]))
}

/// The slotted block with a hole drilled near one corner.
fn slotted_and_drilled() -> DexelStock {
    let hole = path(
        "hole",
        "drill",
        vec![lines(Unit3::Z, &[p(1.0, 1.0, 5.0), p(1.0, 1.0, 1.0)])],
    );
    commit(&slotted(), &hole, &table(&[("drill", flat(0.5, 4.0))]))
}

fn triangles(source: &dyn DistanceSource, query: chipwise_geom::Aabb3) -> Vec<BoundaryTriangle> {
    let mut seen = Vec::new();
    source
        .boundary_candidates(&query, &mut |triangle| seen.push(triangle))
        .unwrap();
    seen
}

#[test]
fn a_logged_source_answers_as_before_and_records_every_question() {
    let stock = slotted();
    let plain = stock.distance_source().unwrap();
    let log = SourceLog::default();
    let logged = stock.logged_distance_source(log.clone()).unwrap();
    let inside = p(4.0, 1.0, 3.0);
    let air = p(4.0, 4.0, 3.5);
    let points = [inside, air, p(9.0, 9.0, 9.0)];
    let query = bounds(p(1.0, 3.0, 1.0), p(7.0, 5.0, 4.5));

    assert_eq!(plain.bounds(), logged.bounds());
    assert_eq!(
        plain.nearest_boundary(air).map(|hit| hit.point),
        logged.nearest_boundary(air).map(|hit| hit.point)
    );
    let batch = |source: &dyn DistanceSource| -> Vec<_> {
        source
            .nearest_boundary_batch(&points)
            .into_iter()
            .map(|hit| hit.map(|hit| hit.point))
            .collect()
    };
    assert_eq!(batch(&plain), batch(&logged));
    let vertices = |seen: Vec<BoundaryTriangle>| -> Vec<_> {
        seen.into_iter().map(|triangle| triangle.vertices).collect()
    };
    assert_eq!(
        vertices(triangles(&plain, query)),
        vertices(triangles(&logged, query))
    );
    assert_eq!(plain.contains(inside), logged.contains(inside));
    assert!(logged.contains(inside));
    assert_eq!(
        plain.contains_batch(&points),
        logged.contains_batch(&points)
    );
    assert_eq!(
        plain.outside_radius(air, 0.5).to_bits(),
        logged.outside_radius(air, 0.5).to_bits()
    );
    assert_eq!(
        plain.cylinder_support(air, Unit3::Z),
        logged.cylinder_support(air, Unit3::Z)
    );
    // Nine questions: `contains` was asked twice.
    assert_eq!(log.reads().len(), 9);
    // The same snapshot gives the same answers.
    assert!(log.holds(&stock.distance_source().unwrap()));
    // Replaying does not add to the record.
    assert_eq!(log.reads().len(), 9);
}

/// A logged exact bar answers as the plain one, with the bar's clearance
/// contract: a point just off its side, at any phase of the tessellation,
/// is never further from the boundary than from the bar, and a point just
/// inside it is held. The record replays on the same bar and not on one
/// tessellated more finely.
#[test]
fn a_logged_analytic_bar_answers_as_before_and_replays_on_its_own_snapshot() {
    let (start, end, radius) = (p(1.0, -2.0, 0.5), p(3.0, 1.0, 9.0), 4.0);
    let bar = |tolerance| {
        AnalyticStock::new(StockBlank::Cylinder { start, end, radius }, tolerance).unwrap()
    };
    let (coarse, fine) = (bar(0.1), bar(0.01));
    let axis = (end - start).normalize();
    let u = axis.any_orthonormal_vector();
    let v = axis.cross(u);
    let middle = start.midpoint(end);
    let log = SourceLog::default();
    let plain = coarse.distance_source().unwrap();
    let logged = coarse.logged_distance_source(log.clone()).unwrap();
    let mut points = Vec::new();
    for i in 0..48 {
        let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / 48.0 + 0.01).sin_cos();
        let across: Vec3 = u * cos + v * sin;
        for out in [0.01, -0.01] {
            let point = middle + across * (radius + out);
            points.push(point);
            let inside = logged.contains(point);
            assert_eq!(inside, plain.contains(point));
            assert!(out > 0.0 || inside, "the bar's own material at {point:?}");
            let hit = logged.nearest_boundary(point).unwrap().point;
            assert_eq!(Some(hit), plain.nearest_boundary(point).map(|h| h.point));
            if !inside {
                let gap = point.distance(hit);
                assert!(
                    gap <= out + 1e-9,
                    "{point:?} is {gap} from the boundary, {out} from the bar"
                );
                assert_eq!(
                    logged.outside_radius(point, gap).to_bits(),
                    plain.outside_radius(point, gap).to_bits()
                );
            }
        }
    }
    assert_eq!(
        logged.contains_batch(&points),
        plain.contains_batch(&points)
    );
    assert_eq!(logged.round_enclosure(), plain.round_enclosure());
    assert_eq!(
        logged.cylinder_support(middle, Unit3::Z),
        plain.cylinder_support(middle, Unit3::Z)
    );
    assert!(log.holds(&coarse.distance_source().unwrap()));
    assert!(!log.holds(&fine.distance_source().unwrap()));
}

#[test]
fn a_record_holds_on_a_snapshot_cut_only_where_it_did_not_ask() {
    let before = slotted();
    let after = slotted_and_drilled();

    let far = SourceLog::default();
    let source = before.logged_distance_source(far.clone()).unwrap();
    assert!(source.contains(p(6.0, 6.0, 3.0)));
    assert!(!source.contains(p(4.0, 4.0, 3.5)));
    assert!(source.outside_radius(p(4.0, 4.0, 3.5), 0.4) > 0.0);
    assert!(far.holds(&after.distance_source().unwrap()));

    let near = SourceLog::default();
    let source = before.logged_distance_source(near.clone()).unwrap();
    assert!(source.contains(p(1.0, 1.0, 3.0)));
    assert!(near.holds(&before.distance_source().unwrap()));
    assert!(!near.holds(&after.distance_source().unwrap()));

    // Boundary triangles inside the drilled corner change.
    let corner = SourceLog::default();
    let source = before.logged_distance_source(corner.clone()).unwrap();
    triangles(&source, bounds(p(0.0, 0.0, 0.0), p(2.0, 2.0, 4.5)));
    assert!(!corner.holds(&after.distance_source().unwrap()));
}

#[test]
fn logged_scenes_record_the_questions_their_clearance_queries_ask() {
    let stock = slotted();
    let log = SourceLog::default();
    let scenes = stock
        .logged_clearance_scenes(ContactBackend::Simd, log.clone())
        .unwrap();
    let shared = stock.clearance_scenes(ContactBackend::Simd).unwrap();
    let tool = flat(0.5, 2.0);
    let poses = [
        ToolPose {
            tip: p(4.0, 4.0, 3.0),
            axis: Unit3::Z,
        },
        ToolPose {
            tip: p(4.0, 1.0, 3.0),
            axis: Unit3::Z,
        },
    ];
    let logged: Vec<_> = clearance_batch(&scenes.solid, &tool, &poses, 0.02)
        .into_iter()
        .map(|report| format!("{report:?}"))
        .collect();
    let plain: Vec<_> = clearance_batch(&shared.solid, &tool, &poses, 0.02)
        .into_iter()
        .map(|report| format!("{report:?}"))
        .collect();
    assert_eq!(logged, plain);
    assert!(!log.reads().is_empty());
    assert!(log.holds(&stock.distance_source().unwrap()));
}

#[test]
fn stationary_sweep_records_one_pose_and_refuses_a_filled_hole() {
    use chipwise_contact::{LinearMove, SweepOptions, SweepStatus, swept_clearance_status};

    let stock = slotted_and_drilled();
    let tool = flat(0.1, 3.0);
    let pose = ToolPose {
        tip: p(1.0, 1.0, 3.0),
        axis: Unit3::Z,
    };
    let path = LinearMove::new(pose, pose, &tool).unwrap();
    let query = |max_evaluations| {
        let log = SourceLog::default();
        let scenes = stock
            .logged_clearance_scenes(ContactBackend::Simd, log.clone())
            .unwrap();
        let options = SweepOptions {
            max_evaluations,
            ..SweepOptions::default()
        };
        let report = swept_clearance_status(&scenes.solid, &tool, &path, options).unwrap();
        (report.status, log)
    };
    let (limited, first) = query(1);
    assert!(matches!(limited, SweepStatus::Unknown { .. }));
    let (status, complete) = query(2);
    assert!(matches!(status, SweepStatus::Clear));
    assert!(!complete.reads().is_empty());
    assert_eq!(complete.reads(), first.reads());
    assert!(complete.holds(&stock.distance_source().unwrap()));
    assert!(!complete.holds(&slotted().distance_source().unwrap()));
}
