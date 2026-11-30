use chipwise_geom::Point2;
use chipwise_geom::plane2d::{
    Contour2, LeadBoundarySide, LeadCandidate, LeadConstraint, LeadEnd, LeadLine, LeadRejection,
    LeadRejectionReason, LeadRequest, OffsetOptions, OffsetSide, Region2, Seg2, lead_at,
};
use proptest::prelude::*;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

const TOL: f64 = 1e-7;

fn tangent_line(length_mm: f64) -> LeadLine {
    LeadLine {
        length_mm,
        angle_radians: 0.0,
    }
}

fn arc_request() -> LeadRequest {
    LeadRequest::Arc {
        radius_mm: 2.0,
        sweep_radians: FRAC_PI_2,
        shorter_sweep_radians: FRAC_PI_4,
        fallback_line: tangent_line(1.0),
    }
}

fn x_edge() -> Seg2 {
    Seg2::Line {
        from: Point2::ZERO,
        to: Point2::X,
    }
}

fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
    Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap()
}

#[test]
fn profile_rectangle_retains_corner_arcs_and_admits_tangent_leads() {
    // Adapted from camlib tests/contour.rs's rounded rectangle lead case.
    let part = rectangle(10.0, 10.0, 20.0, 20.0);
    let offset = part
        .offset(1.0, OffsetOptions { tolerance_mm: TOL })
        .unwrap();
    let sides = offset.region.components()[0].outer.segments();
    assert_eq!(
        sides
            .iter()
            .filter(|s| matches!(s, Seg2::Arc { .. }))
            .count(),
        4
    );
    let side = *sides
        .iter()
        .find(|s| matches!(s, Seg2::Line { .. }))
        .unwrap();
    for (end, fraction, expected_t) in [(LeadEnd::In, 0.0, 1.0), (LeadEnd::Out, 1.0, 0.0)] {
        let result = lead_at(
            side,
            fraction,
            end,
            OffsetSide::Right,
            LeadRequest::Line(tangent_line(1.0)),
            &[LeadConstraint::Outside(&offset.region)],
            TOL,
        )
        .unwrap();
        let lead = result.lead.unwrap().segment;
        assert_eq!(lead.point_at(expected_t), side.point_at(fraction));
        assert!(
            lead.tangent_at(expected_t)
                .unwrap()
                .angle_to(&side.tangent_at(fraction).unwrap())
                < TOL
        );
    }
}

#[test]
fn forbidden_hole_wall_and_small_interior_obstacle_reject_leads() {
    // Adapted from camlib tests/contour.rs's retained-material admission case.
    let hole = Region2::circle(Point2::ZERO, 2.0).unwrap();
    let profile = Region2::circle(Point2::ZERO, 1.5).unwrap();
    let ring = &profile.components()[0].outer;
    let blocked = lead_at(
        ring.segments()[0],
        0.0,
        LeadEnd::In,
        LeadBoundarySide::Interior.facing(ring).unwrap(),
        LeadRequest::Line(tangent_line(2.0)),
        &[LeadConstraint::Inside(&hole)],
        TOL,
    )
    .unwrap();
    assert!(blocked.lead.is_none());
    assert_eq!(
        blocked.rejected[0].reason,
        LeadRejectionReason::RegionConstraint { index: 0 }
    );

    let allowed = rectangle(-1.0, -1.0, 11.0, 1.0);
    let keep_out = Region2::circle(Point2::new(4.3, 0.0), 0.00005).unwrap();
    let across = lead_at(
        x_edge(),
        0.0,
        LeadEnd::Out,
        OffsetSide::Left,
        LeadRequest::Line(tangent_line(10.0)),
        &[
            LeadConstraint::Inside(&allowed),
            LeadConstraint::Outside(&keep_out),
        ],
        TOL,
    )
    .unwrap();
    assert!(across.lead.is_none());
    assert_eq!(
        across.rejected[0].reason,
        LeadRejectionReason::RegionConstraint { index: 1 }
    );
}

#[test]
fn tries_full_arc_shorter_arc_line_then_reports_unavailable() {
    for (height, expected, rejected) in [
        (3.0, Some(LeadCandidate::Arc), &[][..]),
        (0.75, Some(LeadCandidate::ShorterArc), &[LeadCandidate::Arc]),
        (
            0.1,
            Some(LeadCandidate::Line),
            &[LeadCandidate::Arc, LeadCandidate::ShorterArc],
        ),
        (
            -0.1,
            None,
            &[
                LeadCandidate::Arc,
                LeadCandidate::ShorterArc,
                LeadCandidate::Line,
            ],
        ),
    ] {
        let allowed = rectangle(-0.5, -0.5, 2.5, height);
        let result = lead_at(
            x_edge(),
            0.0,
            LeadEnd::Out,
            OffsetSide::Left,
            arc_request(),
            &[LeadConstraint::Inside(&allowed)],
            TOL,
        )
        .unwrap();
        assert_eq!(result.lead.map(|lead| lead.candidate), expected);
        assert_eq!(
            result.rejected,
            rejected
                .iter()
                .map(|&candidate| LeadRejection {
                    candidate,
                    reason: LeadRejectionReason::RegionConstraint { index: 0 },
                })
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn obstacle_in_the_middle_of_an_arc_can_force_a_line_fallback() {
    let angle: f64 = 0.65;
    let obstacle_center = Point2::new(2.0 * angle.sin(), 2.0 * (1.0 - angle.cos()));
    let keep_out = Region2::circle(obstacle_center, 0.00005).unwrap();
    let result = lead_at(
        x_edge(),
        0.0,
        LeadEnd::Out,
        OffsetSide::Left,
        arc_request(),
        &[LeadConstraint::Outside(&keep_out)],
        TOL,
    )
    .unwrap();
    assert_eq!(result.lead.unwrap().candidate, LeadCandidate::Line);
    assert_eq!(
        result.rejected,
        [LeadCandidate::Arc, LeadCandidate::ShorterArc].map(|candidate| LeadRejection {
            candidate,
            reason: LeadRejectionReason::RegionConstraint { index: 0 },
        })
    );
}

#[test]
fn perpendicular_line_stays_on_chosen_side_for_climb_and_conventional() {
    let region = rectangle(0.0, 0.0, 2.0, 2.0);
    let ccw = &region.components()[0].outer;
    let cw = ccw.reversed();
    for (direction, ring, side) in [
        (LeadBoundarySide::Exterior, &cw, OffsetSide::Left),
        (LeadBoundarySide::Interior, ccw, OffsetSide::Left),
        (LeadBoundarySide::Exterior, ccw, OffsetSide::Right),
        (LeadBoundarySide::Interior, &cw, OffsetSide::Right),
    ] {
        let facing = direction.facing(ring).unwrap();
        assert_eq!(facing, side);
        let constraint = match direction {
            LeadBoundarySide::Exterior => LeadConstraint::Outside(&region),
            LeadBoundarySide::Interior => LeadConstraint::Inside(&region),
            _ => unreachable!(),
        };
        let lead = lead_at(
            ring.segments()[0],
            0.5,
            LeadEnd::In,
            facing,
            LeadRequest::Line(LeadLine {
                length_mm: 0.5,
                angle_radians: FRAC_PI_2,
            }),
            &[constraint],
            0.0,
        )
        .unwrap()
        .lead
        .unwrap()
        .segment;
        let expected = if direction == LeadBoundarySide::Interior {
            0.5
        } else {
            -0.5
        };
        assert!((region.signed_clearance(lead.from()) - expected).abs() < TOL);
    }
}

#[test]
fn angled_lines_keep_their_length_and_open_to_the_same_side() {
    let angle = FRAC_PI_4 * 0.8;
    let request = LeadRequest::Line(LeadLine {
        length_mm: 2.0,
        angle_radians: angle,
    });
    for (end, t_join, sign) in [(LeadEnd::In, 1.0, -1.0), (LeadEnd::Out, 0.0, 1.0)] {
        let lead = lead_at(x_edge(), 0.0, end, OffsetSide::Right, request, &[], TOL)
            .unwrap()
            .lead
            .unwrap()
            .segment;
        assert_eq!(lead.point_at(t_join), Point2::ZERO);
        let other = lead.point_at(1.0 - t_join);
        assert!(other.distance(Point2::new(sign * 2.0 * angle.cos(), -2.0 * angle.sin())) < TOL);
        assert!((lead.length() - 2.0).abs() < TOL);
    }
}

#[test]
fn reports_unresolved_geometry_and_invalid_arguments_individually() {
    let short = LeadRequest::Line(tangent_line(TOL * 0.5));
    let result = lead_at(
        x_edge(),
        0.0,
        LeadEnd::In,
        OffsetSide::Left,
        short,
        &[],
        TOL,
    )
    .unwrap();
    assert!(result.lead.is_none());
    assert_eq!(
        result.rejected[0].reason,
        LeadRejectionReason::BelowResolution
    );
    let disabled = lead_at(
        x_edge(),
        0.0,
        LeadEnd::In,
        OffsetSide::Left,
        LeadRequest::None,
        &[],
        TOL,
    )
    .unwrap();
    assert!(disabled.lead.is_none());
    assert!(disabled.rejected.is_empty());
    assert!(
        lead_at(
            x_edge(),
            f64::NAN,
            LeadEnd::In,
            OffsetSide::Left,
            short,
            &[],
            TOL
        )
        .is_err()
    );
    assert!(
        lead_at(
            x_edge(),
            0.0,
            LeadEnd::In,
            OffsetSide::Left,
            arc_request(),
            &[],
            -1.0
        )
        .is_err()
    );
}

proptest! {
    #[test]
    fn directed_arc_and_tangent_line_join_analytically_and_stay_on_the_allowed_side(
        x in -100.0..100.0,
        y in -100.0..100.0,
        angle in 0.0..TAU,
        station in 0.0..1.0,
        profile_radius in 0.5..10.0,
        radius in 0.25..8.0,
        sweep in 0.03..6.2,
        enter in any::<bool>(),
        left in any::<bool>(),
    ) {
        let (sin, cos) = angle.sin_cos();
        let radial = Point2::new(cos, sin);
        let center = Point2::new(x, y);
        let edge = Seg2::Arc {
            from: center + radial * profile_radius,
            to: center + radial.perp() * profile_radius,
            center,
            ccw: true,
        };
        let end = if enter { LeadEnd::In } else { LeadEnd::Out };
        let side = if left { OffsetSide::Left } else { OffsetSide::Right };
        let join = edge.point_at(station);
        let tangent = edge.tangent_at(station).unwrap();
        let normal = if left { tangent.get().perp() } else { -tangent.get().perp() };
        let tangent_span = (2.0 * radius + 1.0) * tangent.get();
        let normal_span = (2.0 * radius + 1.0) * normal;
        let boundary = [
            join - tangent_span,
            join + tangent_span,
            join + tangent_span + normal_span,
            join - tangent_span + normal_span,
        ].map(|p: Point2| [p.x, p.y, 0.0]);
        let contour = Contour2::from_bulges(&boundary, true, TOL).unwrap();
        let allowed = Region2::from_contours(vec![contour], TOL).unwrap();

        for (request, candidate) in [
            (LeadRequest::Arc {
                radius_mm: radius,
                sweep_radians: sweep,
                shorter_sweep_radians: sweep * 0.5,
                fallback_line: tangent_line(radius),
            }, LeadCandidate::Arc),
            (LeadRequest::Line(tangent_line(radius)), LeadCandidate::Line),
        ] {
            let result = lead_at(edge, station, end, side, request, &[LeadConstraint::Inside(&allowed)], TOL).unwrap();
            prop_assert!(result.rejected.is_empty(), "{:?}", result.rejected);
            let lead = result.lead.unwrap();
            prop_assert_eq!(lead.candidate, candidate);
            let t_join = if enter { 1.0 } else { 0.0 };
            prop_assert_eq!(lead.segment.point_at(t_join), join);
            prop_assert!(lead.segment.tangent_at(t_join).unwrap().angle_to(&tangent) < TOL);
            if candidate == LeadCandidate::Arc {
                prop_assert!((lead.segment.sweep().abs() - sweep).abs() < TOL);
                prop_assert_eq!(lead.segment.sweep() > 0.0, left);
            }
            for i in 0..=64 {
                let point = lead.segment.point_at(f64::from(i) / 64.0);
                prop_assert!(allowed.signed_clearance(point) >= -TOL);
            }
        }
    }
}
