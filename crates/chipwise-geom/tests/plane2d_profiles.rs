use chipwise_geom::Point2;
use chipwise_geom::plane2d::{
    BooleanOp, Contour2, OffsetOptions, ProfileBoundary, ProfileOffsetRequest, ProfileSide,
    ProfileTopology, Region2, Seg2,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::f64::consts::{PI, TAU};

fn polygon(points: &[[f64; 2]]) -> Contour2 {
    let vertices: Vec<_> = points.iter().map(|&[x, y]| [x, y, 0.0]).collect();
    Contour2::from_bulges(&vertices, true, 1e-8).unwrap()
}

fn circle(x: f64, y: f64, radius: f64) -> Contour2 {
    Region2::circle(Point2::new(x, y), radius)
        .unwrap()
        .components()[0]
        .outer
        .clone()
}

fn request(hole: Option<usize>, side: ProfileSide, distance_mm: f64) -> ProfileOffsetRequest {
    ProfileOffsetRequest {
        boundary: ProfileBoundary { component: 0, hole },
        side,
        distance_mm,
    }
}

#[test]
fn annular_profiles_keep_arcs_direction_and_repeated_distances() {
    // Adapted from camlib's annular contour test. The radius and traversal
    // assertions apply to geometry alone.
    let source =
        Region2::from_contours(vec![circle(20.0, 20.0, 8.0), circle(20.0, 20.0, 4.0)], 1e-8)
            .unwrap();
    let requests = [
        request(None, ProfileSide::Outside, 2.25),
        request(Some(0), ProfileSide::Inside, 2.25),
        request(None, ProfileSide::Outside, 2.0),
        request(None, ProfileSide::Outside, 2.0),
        request(Some(0), ProfileSide::On, 0.0),
    ];
    let result = source
        .offset_profiles(&requests, OffsetOptions::default())
        .unwrap();
    assert_eq!(result[2], result[3]);
    assert_eq!(result[4].rings[0], source.components()[0].holes[0]);
    for (output, signed_radius) in result.iter().zip([10.25, -1.75, 10.0, 10.0, -4.0_f64]) {
        assert_eq!(output.topology, ProfileTopology::Single);
        assert_eq!(output.approximation.total_error_mm(), 0.0);
        assert!(output.lost_source_mm.is_empty());
        let [
            Seg2::Arc {
                from,
                to,
                center,
                ccw,
            },
        ] = output.rings[0].segments()
        else {
            panic!("expected a full circle: {output:?}");
        };
        assert_eq!(from, to);
        assert_eq!(*ccw, signed_radius.is_sign_positive());
        assert!((from.distance(*center) - signed_radius.abs()).abs() < 1e-10);
    }
}

#[test]
fn rectangular_profile_retains_corner_arcs_and_reports_an_enclosed_narrow_slot() {
    let source = Region2::from_contours(
        vec![
            polygon(&[[0.0, 0.0], [20.0, 0.0], [20.0, 15.0], [0.0, 15.0]]),
            polygon(&[[8.0, 4.0], [9.0, 4.0], [9.0, 12.0], [8.0, 12.0]]),
        ],
        1e-8,
    )
    .unwrap();
    let result = source
        .offset_profiles(
            &[
                request(None, ProfileSide::Outside, 1.0),
                request(Some(0), ProfileSide::Inside, 1.0),
            ],
            OffsetOptions::default(),
        )
        .unwrap();
    assert_eq!(result[0].topology, ProfileTopology::Single);
    assert!(result[0].lost_source_mm.is_empty());
    assert_eq!(
        result[0].rings[0]
            .segments()
            .iter()
            .filter(|segment| matches!(segment, Seg2::Arc { .. }))
            .count(),
        4
    );
    assert_eq!(result[1].topology, ProfileTopology::Collapsed);
    assert!(result[1].rings.is_empty());
    assert_eq!(result[1].lost_source_mm, &[0.0..18.0]);
}

#[test]
fn a_blind_slot_is_reported_even_when_one_offset_ring_survives() {
    let source = Region2::from_contours(
        vec![polygon(&[
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 10.0],
            [10.0, 10.0],
            [10.0, 3.0],
            [9.0, 3.0],
            [9.0, 10.0],
            [0.0, 10.0],
        ])],
        1e-8,
    )
    .unwrap();
    let output = &source
        .offset_profiles(
            &[request(None, ProfileSide::Outside, 1.0)],
            OffsetOptions::default(),
        )
        .unwrap()[0];
    assert_eq!(output.topology, ProfileTopology::Single);
    let boundary = &source.components()[0].outer;
    assert!(output.lost_source_mm.iter().any(|lost| {
        let p = boundary.point_at(lost.start.midpoint(lost.end));
        (9.0..=10.0).contains(&p.x) && p.y < 6.0 && lost.end - lost.start >= 10.0
    }));
    assert!(output.lost_source_mm.iter().all(|lost| {
        let p = boundary.point_at(lost.start.midpoint(lost.end));
        p.y >= 3.0
    }));
}

#[test]
fn an_eroded_neck_returns_both_rings_with_the_source_owner() {
    let source = Region2::from_contours(
        vec![polygon(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.5],
            [8.0, 1.5],
            [8.0, 0.0],
            [12.0, 0.0],
            [12.0, 4.0],
            [8.0, 4.0],
            [8.0, 2.5],
            [4.0, 2.5],
            [4.0, 4.0],
            [0.0, 4.0],
        ])],
        1e-8,
    )
    .unwrap();
    let query = request(None, ProfileSide::Inside, 0.6);
    let output = &source
        .offset_profiles(&[query], OffsetOptions::default())
        .unwrap()[0];
    assert_eq!(output.request, query);
    assert_eq!(output.topology, ProfileTopology::Split);
    assert_eq!(output.rings.len(), 2);
    assert!(output.rings.iter().all(Contour2::is_ccw));
    assert!(
        output
            .lost_source_mm
            .iter()
            .any(|range| range.end - range.start >= 4.0)
    );
}

#[test]
fn separated_compound_union_and_sparse_keep_out_difference_keep_arcs() {
    let left = Region2::from_contours(
        vec![
            circle(0.0, 0.0, 4.0),
            circle(0.0, 0.0, 1.0),
            circle(0.0, 10.0, 3.0),
        ],
        1e-8,
    )
    .unwrap();
    let right = Region2::circle(Point2::new(12.0, 0.0), 5.0).unwrap();
    let options = OffsetOptions::default();
    let union = left.boolean(&right, BooleanOp::Union, options).unwrap();
    assert_eq!(union.approximation.total_error_mm(), 0.0);
    assert_eq!(union.region.components().len(), 3);
    assert!((union.region.area() - 49.0 * PI).abs() < 1e-10);

    let keep_out = Region2::circle(Point2::new(12.0, 0.0), 2.0).unwrap();
    let cut = union
        .region
        .boolean(&keep_out, BooleanOp::Difference, options)
        .unwrap();
    assert_eq!(cut.approximation.chord_error_mm, 0.0);
    assert!((cut.region.area() - 45.0 * PI).abs() < 1e-10);
    for component in cut.region.components() {
        for ring in std::iter::once(&component.outer).chain(&component.holes) {
            assert!(
                ring.segments()
                    .iter()
                    .all(|seg| matches!(seg, Seg2::Arc { .. }))
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(0x65_0f_21),
        ..ProptestConfig::default()
    })]

    #[test]
    fn profile_rings_hold_distance_on_convex_and_concave_polygons(
        sides in 5usize..10,
        stretch in 0.7f64..1.5,
        angle in 0.0f64..TAU,
        distance in 0.1f64..0.75,
    ) {
        for dent in [1.0, 0.45] {
            let points: Vec<_> = (0..sides).map(|i| {
                let theta = angle + TAU * i as f64 / sides as f64;
                let radius = if i == 0 { 10.0 * dent } else { 10.0 };
                [radius * theta.cos(), stretch * radius * theta.sin()]
            }).collect();
            let source = Region2::from_contours(vec![polygon(&points)], 1e-8).unwrap();
            let options = OffsetOptions::default();
            for (side, sign) in [(ProfileSide::Outside, -1.0), (ProfileSide::Inside, 1.0)] {
                let result = source.offset_profiles(&[request(None, side, distance)], options).unwrap();
                prop_assert_eq!(result[0].topology, ProfileTopology::Single);
                let allowed = options.tolerance_mm + result[0].approximation.total_error_mm();
                for seg in result[0].rings[0].segments() {
                    for index in 0..=16 {
                        let point = seg.point_at(f64::from(index) / 16.0);
                        let clearance = source.signed_clearance(point);
                        prop_assert!((clearance - sign * distance).abs() <= allowed,
                            "clearance {clearance} at {point:?} for distance {distance}");
                    }
                }
            }
        }
    }
}
