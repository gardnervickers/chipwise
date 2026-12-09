//! How a floor finish gets down to the floor of a pocket that roughing has
//! opened, on the boss pocket coupon of
//! `cam/fixtures/coupons/make_coupons.py`: a 34 x 24 mm pocket 4 mm deep
//! with a 6 mm boss standing in it.

use chipwise_toolpath::{MoveKind, Span};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use coupon::{Coupon, outcome, suggested};

const BOSS_POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/boss-pocket.step");

/// The boss breaks the floor's rows, and the loop round it is entered on
/// its own. That loop runs beside walls that still carry their allowance,
/// so no start on it is open air below the top of the stock. The tool used
/// to ramp down along the loop from the top of the stock, 103 mm of ramp
/// in a spiral round the boss. It now drops straight down beside the wall:
/// the pocket is 4 mm deep under 1 mm of stock, so all the ramping of the
/// floor finish together is two drops of less than 5 mm, one to the rows
/// and one to the loop.
#[test]
fn a_floor_loop_beside_a_wall_is_entered_by_a_drop_not_a_spiral() {
    let coupon = Coupon::open(BOSS_POCKET);
    let ops = &coupon.suggested.operations;
    let floor = ops
        .iter()
        .find(|op| op.kind == "flat_finish" && op.name.starts_with("Finish floor"))
        .expect("the pocket floor is suggested a finish")
        .id
        .clone();
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == floor)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    let finished = outcome(&planned, &floor);
    assert_eq!(finished["status"], "planned", "{}", finished["reason"]);
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == floor)
        .unwrap();
    let ramped: f64 = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind == MoveKind::Ramp)
        .map(|motion| motion.curve.length())
        .sum();
    assert!(
        (8.0..10.0).contains(&ramped),
        "the floor finish ramps {ramped:.1} mm"
    );
}
