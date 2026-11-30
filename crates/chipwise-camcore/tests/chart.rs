use std::f64::consts::{PI, TAU};

use chipwise_camcore::chart::{Chart, ChartGeometry, CylinderChart, Metric2, PlaneChart};
use chipwise_geom::{Aabb2, Point2, Point3, Polyline2, Rigid, Unit3, Vec3, glam::DQuat};
use proptest::prelude::*;

fn vector() -> impl Strategy<Value = Vec3> {
    (-20.0..20.0, -20.0..20.0, -20.0..20.0).prop_map(|(x, y, z)| Vec3::new(x, y, z))
}

fn direction() -> impl Strategy<Value = Unit3> {
    vector().prop_filter_map("nonzero direction", Unit3::new)
}

proptest! {
    #[test]
    fn plane_round_trip_at_arbitrary_orientation(
        origin in vector(),
        axis in direction(),
        angle in -PI..PI,
        x in -40.0..40.0,
        y in -40.0..40.0,
        depth in -10.0..10.0,
    ) {
        let rotation = DQuat::from_axis_angle(axis.get(), angle);
        let plane = PlaneChart::new(Rigid::from_rotation_translation(rotation, origin).unwrap());
        let expected = origin + rotation * Point3::new(x, y, depth);
        let q = plane.to_chart(expected).unwrap();
        prop_assert!(q.distance(Point2::new(x, y)) < 1e-11);
        let lifted = plane.lift(q, depth).unwrap();
        prop_assert!(lifted.point.distance(expected) < 1e-11);
        prop_assert!(lifted.normal.get().distance(rotation * Vec3::Z) < 1e-12);
        prop_assert_eq!(lifted.metric, Metric2::IDENTITY);
        let delta = Point2::new(0.3, -0.7);
        let step = 1e-4;
        let before = plane.lift(q - delta * step, depth).unwrap().point;
        let after = plane.lift(q + delta * step, depth).unwrap().point;
        let measured = before.distance(after) / (2.0 * step);
        prop_assert!((measured - plane.metric(q, depth).unwrap().length(delta)).abs() < 1e-9);
    }

    #[test]
    fn cylinder_inverse_on_arbitrary_axes_and_metric_at_depth(
        origin in vector(),
        axis in direction(),
        radius in 0.5..30.0,
        seam in -PI..PI,
        axial in -40.0..40.0,
        angular_position in -4.0 * TAU..4.0 * TAU,
        relative_depth in -0.8..3.0,
        direction_angle in -PI..PI,
    ) {
        let depth = relative_depth * radius;
        let cylinder = CylinderChart::new(origin, axis, radius, seam).unwrap();
        let q = Point2::new(axial, angular_position * radius);
        let lifted = cylinder.lift(q, depth).unwrap();
        let inverse = cylinder.to_chart(lifted.point).unwrap();
        prop_assert!((0.0..TAU * radius).contains(&inverse.y));
        prop_assert!(cylinder.unwrap_near(inverse, q).distance(q) < 1e-10);
        prop_assert!(cylinder.lift(inverse, depth).unwrap().point.distance(lifted.point) < 1e-10);

        let relative = lifted.point - origin;
        let radial = relative - axis.get() * relative.dot(axis.get());
        prop_assert!((radial.length() - (radius + depth)).abs() < 1e-10);
        prop_assert!(lifted.normal.get().distance(radial.normalize()) < 1e-12);

        let delta = Point2::new(direction_angle.cos(), direction_angle.sin());
        let step = 1e-4;
        let before = cylinder.lift(q - delta * step, depth).unwrap().point;
        let after = cylinder.lift(q + delta * step, depth).unwrap().point;
        let measured = before.distance(after) / (2.0 * step);
        let expected = cylinder.metric(q, depth).unwrap().length(delta);
        prop_assert!((measured - expected).abs() < 4e-8);
    }
}

#[test]
fn plane_lift_preserves_vertices_and_signed_depth() {
    let rotation = DQuat::from_rotation_x(0.7);
    let plane = PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ONE).unwrap());
    let path = Polyline2::new(vec![Point2::ZERO, Point2::X, Point2::ONE]).unwrap();
    let depth = -2.0;
    let lifted = plane.lift_polyline(&path, depth, 0.0001).unwrap();
    assert_eq!(lifted.chord_bound_mm, 0.0);
    assert_eq!(lifted.vertices.len(), 3);
    for ((q, vertex), &original) in lifted.vertices.iter().zip(path.points()) {
        assert_eq!(*q, original);
        assert!(
            vertex
                .point
                .distance(Vec3::ONE + rotation * original.extend(depth))
                < 1e-12
        );
    }
}

#[test]
fn cylinder_lift_bounds_dense_samples_across_seams_and_multiple_turns() {
    let origin = Point3::new(-3.0, 2.0, 5.0);
    let radius = 6.0;
    let depth = -1.5;
    let cylinder = CylinderChart::with_seam(origin, Unit3::Y, radius, Unit3::X).unwrap();
    let period = cylinder.period().unwrap();
    let start = Point2::new(-1.0, period.y - 0.25);
    let end = cylinder.unwrap_near(Point2::new(1.0, 0.3), start);
    assert!((end.y - start.y - 0.55).abs() < 1e-12);
    assert!(end.y > period.y);
    let reverse_across_multiple_turns = Point2::new(4.0, end.y - 2.3 * period.y);
    let trace = Polyline2::new(vec![start, end, reverse_across_multiple_turns]).unwrap();

    for tolerance in [0.025, 0.003, 0.0007] {
        let lift = cylinder.lift_polyline(&trace, depth, tolerance).unwrap();
        assert!(lift.chord_bound_mm <= tolerance);
        assert_eq!(lift.vertices.first().unwrap().0, start);
        assert!(lift.vertices.iter().any(|vertex| vertex.0 == end));
        assert_eq!(
            lift.vertices.last().unwrap().0,
            reverse_across_multiple_turns
        );
        let mut observed: f64 = 0.0;
        for pair in lift.vertices.windows(2) {
            for i in 0..=80 {
                let fraction = f64::from(i) / 80.0;
                let q = pair[0].0.lerp(pair[1].0, fraction);
                let (sin, cos) = (q.y / radius).sin_cos();
                let expected =
                    origin + Vec3::new((radius + depth) * cos, q.x, -(radius + depth) * sin);
                let chord = pair[0].1.point.lerp(pair[1].1.point, fraction);
                observed = observed.max(chord.distance(expected));
            }
        }
        assert!(
            observed > tolerance / 2.0,
            "{observed} mm for {tolerance} mm"
        );
        assert!(observed <= lift.chord_bound_mm + 1e-12);
    }
}

#[test]
fn charts_reject_unrepresentable_geometry() {
    let cylinder = CylinderChart::new(Point3::ZERO, Unit3::Y, 2.0, 0.0).unwrap();
    assert_eq!(cylinder.to_chart(Point3::ZERO).unwrap(), Point2::ZERO);
    assert!(cylinder.lift(Point2::ZERO, -2.0).is_err());
    assert!(cylinder.lift(Point2::new(0.0, f64::INFINITY), 0.0).is_err());
    assert!(cylinder.to_chart(Point3::NAN).is_err());
    assert!(cylinder.with_domain(Aabb2::empty()).is_err());
    assert!(CylinderChart::new(Point3::ZERO, Unit3::Y, 0.0, 0.0).is_err());
    assert!(CylinderChart::with_seam(Point3::ZERO, Unit3::Y, 2.0, Unit3::Y).is_err());
    let trace = Polyline2::new(vec![Point2::ZERO, Point2::Y]).unwrap();
    assert!(cylinder.lift_polyline(&trace, 0.0, 0.0).is_err());
    assert!(cylinder.lift_polyline(&trace, 0.0, 1e-50).is_err());
}
