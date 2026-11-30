use chipwise_geom::Point2;
use chipwise_geom::plane2d::{
    EdgeKind, OffsetOptions, Region2, Seg2, classify_open_edges, stock_band_width,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

const TOLERANCE: f64 = 1e-6;

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap()
}

fn nested(outer: &Region2, inner: &Region2) -> Region2 {
    Region2::from_contours(
        vec![
            outer.components()[0].outer.clone(),
            inner.components()[0].outer.clone(),
        ],
        TOLERANCE,
    )
    .unwrap()
}

#[test]
fn boss_on_plate_with_inner_opening_keeps_inner_and_outer_labels_separate() {
    let stock = nested(
        &rectangle(-10.0, -8.0, 10.0, 8.0),
        &Region2::circle(Point2::ZERO, 2.0).unwrap(),
    );
    let clearing = nested(
        &rectangle(-6.0, -5.0, 6.0, 5.0),
        &Region2::circle(Point2::ZERO, 1.0).unwrap(),
    );
    let edges = classify_open_edges(&clearing, &stock, TOLERANCE).unwrap();
    assert!(edges.iter().any(|edge| edge.boundary_index == 0));
    assert!(edges.iter().any(|edge| edge.boundary_index == 1));
    for edge in edges {
        assert_eq!(edge.component_index, 0);
        assert_eq!(edge.fraction, 0.0..1.0);
        assert_eq!(
            edge.kind,
            if edge.boundary_index == 0 {
                EdgeKind::Closed
            } else {
                EdgeKind::Open
            }
        );
    }
}

#[test]
fn mold_step_has_a_1_7_mm_band_at_the_stock_wall_for_a_12_mm_tool() {
    let stock = rectangle(-20.0, -10.0, 20.0, 10.0);
    let part = rectangle(-18.3, -8.3, 18.3, 8.3);
    let clearing = part.offset(6.0, OffsetOptions::default()).unwrap().region;
    let edges = classify_open_edges(&clearing, &stock, TOLERANCE).unwrap();
    assert!(edges.iter().all(|edge| edge.kind == EdgeKind::Open));
    let center_path = edges
        .iter()
        .find(|edge| {
            matches!(edge.segment, Seg2::Line { .. })
                && (edge.segment.point_at(0.5).y - 14.3).abs() < TOLERANCE
        })
        .unwrap();
    assert!(stock.signed_clearance(center_path.segment.point_at(0.5)) < -4.0);

    // The straight part step ends at ±18.3. Measure the wall along that
    // step, excluding the distinct wall-to-corner geometry beyond its ends.
    let wall = Seg2::Line {
        from: Point2::new(-18.3, 10.0),
        to: Point2::new(18.3, 10.0),
    };
    let band = stock_band_width(wall, &part, TOLERANCE).unwrap().unwrap();
    assert!(band.lower_mm <= 1.7 && 1.7 <= band.upper_mm, "{band:?}");
    assert!(band.upper_mm - band.lower_mm <= TOLERANCE * 1.001);
    assert!(band.upper_mm < 1.8);
}

#[test]
fn band_width_finds_peaks_between_endpoints_and_midpoint() {
    let part = Region2::from_contours(
        [-4.0, 0.0, 4.0]
            .into_iter()
            .map(|x| {
                Region2::circle(Point2::new(x, 2.0), 1.0)
                    .unwrap()
                    .components()[0]
                    .outer
                    .clone()
            })
            .collect(),
        TOLERANCE,
    )
    .unwrap();
    let wall = Seg2::Line {
        from: Point2::new(-4.0, 0.0),
        to: Point2::new(4.0, 0.0),
    };
    let band = stock_band_width(wall, &part, TOLERANCE).unwrap().unwrap();
    let expected = 8.0_f64.sqrt() - 1.0;
    assert!(
        band.lower_mm <= expected && expected <= band.upper_mm,
        "{band:?}"
    );
    assert!(band.upper_mm - band.lower_mm <= TOLERANCE * 1.001);
    assert_eq!(
        stock_band_width(wall, &Region2::default(), TOLERANCE).unwrap(),
        None
    );
}

#[test]
fn coincident_stock_arcs_are_open_at_zero_tolerance() {
    let stock = Region2::circle(Point2::new(1.25, -3.75), 4.25).unwrap();
    let edges = classify_open_edges(&stock, &stock, 0.0).unwrap();
    assert!(!edges.is_empty());
    for edge in edges {
        assert_eq!(edge.kind, EdgeKind::Open);
        assert_eq!(edge.fraction, 0.0..1.0);
        assert_eq!(edge.segment, edge.subsegment(TOLERANCE).unwrap());
    }
}

#[test]
fn concentric_wall_width_and_maximum_finite_classification_tolerance() {
    let stock = Region2::circle(Point2::new(1.0, -3.0), 6.0).unwrap();
    let part = Region2::circle(Point2::new(1.0, -3.0), 4.5).unwrap();
    let wall = stock.components()[0].outer.segments()[0];
    let band = stock_band_width(wall, &part, TOLERANCE).unwrap().unwrap();
    assert!(band.lower_mm <= 1.5 && 1.5 <= band.upper_mm, "{band:?}");
    assert!(band.upper_mm - band.lower_mm <= TOLERANCE * 1.001);

    let edges = classify_open_edges(&part, &stock, f64::MAX).unwrap();
    assert!(!edges.is_empty());
    for edge in edges {
        assert_eq!(edge.kind, EdgeKind::Open);
        assert_eq!(edge.fraction, 0.0..1.0);
    }
}

#[test]
fn grazing_crossing_cuts_a_short_closed_stretch_out_of_a_line() {
    let stock = Region2::circle(Point2::new(0.3, 0.0), 1.0).unwrap();
    let y = 1.0 - 1e-6;
    let clearing = rectangle(-1.0, y, 1.0, 2.0);
    let edges = classify_open_edges(&clearing, &stock, 0.0).unwrap();
    let closed: Vec<_> = edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Closed)
        .collect();
    assert_eq!(closed.len(), 1);
    let piece = closed[0].subsegment(TOLERANCE).unwrap();
    let x = ((1.0 - y) * (1.0 + y)).sqrt();
    assert!((piece.from().x - (0.3 - x)).abs() < 1e-9, "{piece:?}");
    assert!((piece.to().x - (0.3 + x)).abs() < 1e-9, "{piece:?}");
}

#[test]
fn clearance_band_splits_at_a_stock_hole_and_around_its_corners() {
    let stock = nested(
        &rectangle(-10.0, -10.0, 10.0, 10.0),
        &rectangle(-1.0, -1.0, 1.0, 1.0),
    );
    let clearing = rectangle(-3.0, 1.15, 3.0, 5.0);
    let edges = classify_open_edges(&clearing, &stock, 0.25).unwrap();
    let open: Vec<_> = edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Open)
        .collect();
    let [span] = open.as_slice() else {
        panic!("expected one open span, got {open:?}");
    };
    let segment = span.subsegment(TOLERANCE).unwrap();
    assert!((segment.from().x + 1.2).abs() < 1e-9, "{segment:?}");
    assert!((segment.to().x - 1.2).abs() < 1e-9, "{segment:?}");
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: RngSeed::Fixed(10),
        ..ProptestConfig::default()
    })]

    #[test]
    fn labels_partition_line_and_arc_boundaries(
        x in -4.0_f64..4.0,
        y in -4.0_f64..4.0,
        radius in 0.2_f64..6.0,
        tolerance in 0.0_f64..0.4,
        circular_stock in any::<bool>(),
        circular_boundary in any::<bool>(),
    ) {
        let stock = if circular_stock {
            Region2::circle(Point2::ZERO, 4.0).unwrap()
        } else {
            rectangle(-4.0, -3.0, 4.0, 3.0)
        };
        let clearing = if circular_boundary {
            Region2::circle(Point2::new(x, y), radius).unwrap()
        } else {
            rectangle(x - radius, y - radius, x + radius, y + radius)
        };
        let contour = &clearing.components()[0].outer;
        let spans = classify_open_edges(&clearing, &stock, tolerance).unwrap();
        let mut output_length = 0.0;
        let mut next = 0;
        for (index, &segment) in contour.segments().iter().enumerate() {
            let mut start = 0.0;
            let mut previous_kind = None;
            while let Some(span) = spans.get(next).filter(|span| span.segment_index == index) {
                prop_assert_eq!(span.segment, segment);
                prop_assert_eq!(span.fraction.start, start);
                prop_assert!(span.fraction.end > start && span.fraction.end <= 1.0);
                prop_assert_ne!(previous_kind, Some(span.kind));
                previous_kind = Some(span.kind);
                let fraction_length = span.fraction.end - start;
                output_length += fraction_length * segment.length();
                for i in 0..=32 {
                    let fraction = start + fraction_length * f64::from(i) / 32.0;
                    let point = segment.point_at(fraction);
                    let clearance = stock.signed_clearance(point);
                    if span.kind == EdgeKind::Open {
                        prop_assert!(clearance <= tolerance + 1e-10, "{point:?}, {span:?}, clearance {clearance}, tolerance {tolerance}");
                    } else {
                        prop_assert!(clearance >= tolerance - 1e-10, "{point:?}, {span:?}, clearance {clearance}, tolerance {tolerance}");
                    }
                }
                start = span.fraction.end;
                next += 1;
            }
            prop_assert_eq!(start, 1.0);
        }
        prop_assert_eq!(next, spans.len());
        prop_assert!((output_length - contour.length()).abs() < 1e-10);
    }
}
