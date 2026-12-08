//! Finishing and spring passes on a rectangular boss cut in one level: each
//! pass is one loop of four sides and four corner arcs at a known offset.

use std::f64::consts::FRAC_PI_2;

use chipwise_camcore::axis::Fixed;
use chipwise_geom::{Curve3, Unit3};
use chipwise_ops_prismatic::contour::{Contour, Finishing};
use chipwise_toolpath::Move;

use super::coupons::{RECTANGLE, RECTANGLE_FLOOR, rectangular_boss};
use super::oracle::{self, Run, cuts, plan};

const STEPOVER: f64 = 0.1;
const TOLERANCE: f64 = 1e-6;

/// Distance from a point outside the rectangle to its boundary.
fn outside_distance(x: f64, y: f64) -> f64 {
    let dx = (x.abs() - RECTANGLE[0]).max(0.0);
    let dy = (y.abs() - RECTANGLE[1]).max(0.0);
    dx.hypot(dy)
}

/// The cut moves of the boss's profile and the cutter radius.
fn profile(edit: impl FnOnce(&mut Contour)) -> (Vec<Move>, f64) {
    let (case, mut contour) = rectangular_boss();
    edit(&mut contour);
    let path = plan(
        &case,
        &contour,
        &Run::xyz(),
        &Fixed(Unit3::Z),
        &oracle::plane(),
    )
    .unwrap();
    let radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    (cuts(&path).cloned().collect(), radius)
}

/// One closed loop at `offset` from the wall, at the floor: the rectangle's
/// four sides joined by quarter circles around its corners.
fn assert_loop(moves: &[Move], offset: f64) {
    assert_eq!(moves.len(), 8, "{moves:?}");
    let mut sides = Vec::new();
    for (index, movement) in moves.iter().enumerate() {
        for s in [0.0, 0.5, 1.0] {
            let point = movement.curve.point_at(s);
            assert!(
                (point.z - RECTANGLE_FLOOR).abs() < TOLERANCE,
                "{movement:?}"
            );
            let distance = outside_distance(point.x, point.y);
            assert!(
                (distance - offset).abs() < TOLERANCE,
                "{distance} at {movement:?}"
            );
        }
        if index % 2 == 0 {
            assert!(
                matches!(movement.curve, Curve3::Line { .. }),
                "{movement:?}"
            );
            sides.push(movement.curve.length());
        } else {
            assert!(matches!(movement.curve, Curve3::Arc { .. }), "{movement:?}");
            assert!((movement.curve.length() - FRAC_PI_2 * offset).abs() < TOLERANCE);
        }
    }
    sides.sort_by(f64::total_cmp);
    let [x, y] = RECTANGLE.map(|half| 2.0 * half);
    for (side, expected) in sides.iter().zip([y, y, x, x]) {
        assert!((side - expected).abs() < TOLERANCE, "{sides:?}");
    }
    let gap = moves[7].curve.end() - moves[0].curve.start();
    assert!(gap.length() < TOLERANCE, "the loop closes: {gap:?}");
}

#[test]
fn a_one_level_profile_roughs_once_and_finishes_once_at_the_floor() {
    let (moves, radius) = profile(|contour| {
        contour.finishing = Some(Finishing {
            count: 1,
            stepover: STEPOVER,
        });
    });
    assert_eq!(moves.len(), 16);
    assert_loop(&moves[..8], radius + STEPOVER);
    assert_loop(&moves[8..], radius);
    let passes: Vec<_> = moves.iter().map(|movement| movement.tag.pass).collect();
    assert_eq!(passes[..8], [Some(0); 8]);
    assert_eq!(passes[8..], [Some(1); 8]);
}

#[test]
fn without_a_finishing_pass_the_profile_is_one_loop_at_the_wall() {
    let (moves, radius) = profile(|_| {});
    assert_loop(&moves, radius);
}

#[test]
fn a_spring_pass_repeats_the_finishing_loop() {
    let (moves, radius) = profile(|contour| {
        contour.finishing = Some(Finishing {
            count: 1,
            stepover: STEPOVER,
        });
        contour.spring_pass = true;
    });
    assert_eq!(moves.len(), 24);
    assert_loop(&moves[..8], radius + STEPOVER);
    assert_loop(&moves[8..16], radius);
    assert_loop(&moves[16..], radius);
}
