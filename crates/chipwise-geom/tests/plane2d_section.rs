use chipwise_geom::glam::DQuat;
use chipwise_geom::plane2d::{
    Containment, Plane2dError, SectionOptions, Seg2, region_from_section, section_region,
};
use chipwise_geom::{
    Bvh, Chart, FaceId, Part, Point2, Point3, PointIn, Polyline3, Rigid, SectionLoop, Unit3, Vec3,
};
use proptest::prelude::*;
use std::f64::consts::{PI, TAU};

#[path = "mesh_queries/coupons.rs"]
mod coupons;

fn frame(origin: Point3, normal: Unit3) -> Rigid<Chart, Part> {
    let (x, y) = normal.any_orthonormal_pair();
    Rigid::from_axes(origin, x, y, 1e-12).unwrap()
}

fn chart_loop(chart: &Rigid<Chart, Part>, xy: &[[f64; 2]]) -> SectionLoop {
    let points = xy
        .iter()
        .chain(xy.first())
        .map(|&[x, y]| {
            chart
                .apply_point(PointIn::new(Point3::new(x, y, 0.0)))
                .into_inner()
        })
        .collect();
    SectionLoop {
        polyline: Polyline3::new(points).unwrap(),
        closed: true,
        faces: vec![FaceId(0); xy.len()],
    }
}

#[test]
fn section_orients_outer_holes_and_nested_islands() {
    let chart = frame(
        Point3::new(15.0, -7.0, 3.0),
        Unit3::new(Vec3::new(1.0, 2.0, -3.0)).unwrap(),
    );
    let outer = chart_loop(
        &chart,
        &[[-5.0, -5.0], [-5.0, 5.0], [5.0, 5.0], [5.0, -5.0]],
    );
    let hole = chart_loop(
        &chart,
        &[[-3.0, -3.0], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0]],
    );
    let island = chart_loop(
        &chart,
        &[[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]],
    );
    let region =
        region_from_section(&[island, outer, hole], &chart, SectionOptions::default()).unwrap();
    assert_eq!(region.components().len(), 2);
    assert_eq!(region.components()[0].holes.len(), 1);
    assert!(region.components()[0].outer.is_ccw());
    assert!(!region.components()[0].holes[0].is_ccw());
    assert!(region.components()[1].outer.is_ccw());
    assert!((region.area() - 68.0).abs() < 1e-12);
    assert_eq!(region.contains(Point2::ZERO, 1e-10), Containment::Inside);
    assert_eq!(
        region.contains(Point2::new(2.0, 0.0), 1e-10),
        Containment::Outside
    );
}

#[test]
fn section_prunes_long_thin_components_and_small_empty_holes() {
    let chart = frame(Point3::ZERO, Unit3::Z);
    let outer = chart_loop(&chart, &[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [0.0, 4.0]]);
    let hole = chart_loop(&chart, &[[1.0, 1.0], [9.0, 1.0], [9.0, 1.01], [1.0, 1.01]]);
    let sliver = chart_loop(
        &chart,
        &[[0.0, -2.0], [10.0, -2.0], [10.0, -1.99], [0.0, -1.99]],
    );
    let raw = [outer, hole, sliver];
    let exact = region_from_section(&raw, &chart, SectionOptions::default()).unwrap();
    assert_eq!(exact.components().len(), 2);
    assert_eq!(
        exact
            .components()
            .iter()
            .map(|c| c.holes.len())
            .sum::<usize>(),
        1
    );

    let options = SectionOptions {
        min_feature_mm: 0.02,
        ..SectionOptions::default()
    };
    let cleaned = region_from_section(&raw, &chart, options).unwrap();
    assert_eq!(cleaned.components().len(), 1);
    assert!(cleaned.components()[0].holes.is_empty());
    assert!((cleaned.area() - 40.0).abs() < 1e-12);
}

#[test]
fn an_axial_section_recovers_certified_arcs_on_a_rotated_cylinder() {
    let radius = 2.0;
    let transform = coupons::tilted_cube_transform();
    let mesh = coupons::cylinder(radius, 4.0, 64)
        .transformed(&transform)
        .unwrap();
    let chart = frame(Point3::ZERO, Unit3::Z).then(transform);
    let options = SectionOptions {
        weld_tolerance_mm: 1e-10,
        fit_tolerance_mm: 0.006,
        min_feature_mm: 0.01,
    };
    let region = section_region(&Bvh::new(&mesh), &chart, options).unwrap();
    assert_eq!(region.components().len(), 1);
    let boundary = &region.components()[0].outer;
    assert!(
        boundary
            .segments()
            .iter()
            .all(|seg| matches!(seg, Seg2::Arc { .. })),
        "{} arcs of {} segments and {:?}",
        boundary
            .segments()
            .iter()
            .filter(|seg| matches!(seg, Seg2::Arc { .. }))
            .count(),
        boundary.segments().len(),
        region.approximation(),
    );
    assert!(region.approximation().normalization_error_mm > 0.0);
    assert!(region.approximation().normalization_error_mm <= options.fit_tolerance_mm + 1e-10);
    assert!((region.area() - PI * radius * radius).abs() < 0.03);
}

#[test]
fn section_rejects_open_or_off_plane_input() {
    let chart = frame(Point3::ZERO, Unit3::Z);
    let mut raw = chart_loop(&chart, &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    raw.closed = false;
    assert!(matches!(
        region_from_section(&[raw.clone()], &chart, SectionOptions::default()),
        Err(Plane2dError::Topology(_))
    ));
    raw.closed = true;
    let wrong_chart = frame(Point3::Z, Unit3::Z);
    assert!(matches!(
        region_from_section(&[raw], &wrong_chart, SectionOptions::default()),
        Err(Plane2dError::Geometry(_))
    ));
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_chart_sections_match_analytic_box_and_cylinder_areas(
        rotations in (-PI..PI, -PI..PI, -PI..PI),
        translation in (-10.0..10.0, -10.0..10.0, -10.0..10.0),
        slopes in (-0.35..0.35, -0.35..0.35),
        level in -0.25..0.25,
    ) {
        let (rx, ry, rz) = rotations;
        let transform = Rigid::<Part, Part>::from_rotation_translation(
            DQuat::from_rotation_z(rz) * DQuat::from_rotation_y(ry) * DQuat::from_rotation_x(rx),
            Vec3::from(translation),
        ).unwrap();
        let normal = Unit3::new(Vec3::new(slopes.0, slopes.1, 1.0)).unwrap();
        let chart = frame(Point3::Z * level, normal).then(transform);
        let options = SectionOptions { weld_tolerance_mm: 1e-10, ..SectionOptions::default() };

        // The generated planes intersect the sidewalls only. Their areas are
        // the XY footprint areas multiplied by the inclined-plane Jacobian.
        let projection = normal.get().z;
        let cube = coupons::cube().transformed(&transform).unwrap();
        let square = section_region(&Bvh::new(&cube), &chart, options).unwrap();
        prop_assert!((square.area() - 4.0 / projection).abs() < 1e-11);

        let radius = 2.0;
        let slices = 48;
        let cylinder = coupons::cylinder(radius, 4.0, slices).transformed(&transform).unwrap();
        let ellipse = section_region(&Bvh::new(&cylinder), &chart, options).unwrap();
        let polygon_area = 0.5 * slices as f64 * radius * radius * (TAU / slices as f64).sin();
        let ideal_area = PI * radius * radius / projection;
        let tessellation_deficit = ideal_area - polygon_area / projection;
        prop_assert!((ellipse.area() - polygon_area / projection).abs() < 1e-11);
        prop_assert!((ellipse.area() - ideal_area).abs() <= tessellation_deficit + 1e-11);
    }
}
