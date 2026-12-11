//! A finish that meets an obstacle on part of a pass cuts the rest of it,
//! on the boss-wall pocket coupon of `cam/fixtures/coupons/make_coupons.py`:
//! a 34 x 24 mm pocket 4 mm deep whose 6 mm boss stands 1.5 mm from the
//! +Y wall, a gap no 6 mm cutter fits.

use chipwise_cam::spec::OpKind;
use chipwise_toolpath::{MoveKind, Span};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use coupon::{Coupon, outcome, suggested};

const BOSS_WALL_POCKET: &[u8] =
    include_bytes!("../../../cam/fixtures/coupons/boss-wall-pocket.step");

/// The cutter cannot pass between the boss and the wall. Finishing the
/// pocket wall used to refuse the whole toolpath over that one stretch. It
/// now stops short each side of the gap, comes in and leaves there, and
/// finishes the rest of the wall.
#[test]
fn a_wall_finish_leaves_the_gap_beside_a_boss_and_finishes_the_rest() {
    let coupon = Coupon::open(BOSS_WALL_POCKET);
    let ops = &coupon.suggested.operations;
    let walls = ops
        .iter()
        .find(|op| op.kind == OpKind::WallFinish && op.name.starts_with("Finish pocket wall"))
        .expect("the pocket wall is suggested a finish")
        .id
        .clone();
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == walls)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    let finished = outcome(&planned, &walls);
    assert_eq!(finished["status"], "planned", "{}", finished["reason"]);
    assert!(finished.get("errors").is_none(), "{finished}");
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == walls)
        .unwrap();
    let cuts: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind == MoveKind::Cut)
        .collect();
    // The cutter centre runs 3.3 mm inside the 34 x 24 mm wall with its
    // 4 mm corners: 88 mm a level. The gap and the stops short of it take
    // under 25 mm of that.
    let cut: f64 = cuts.iter().map(|motion| motion.curve.length()).sum();
    assert!(cut > 63.0, "the wall finish cuts {cut:.1} mm");
    // Toolpaths are in the part frame. No cut enters the gap: the cutter's
    // 3 mm stays off the boss round X0 Y7.5.
    for motion in cuts {
        let end = motion.curve.end();
        assert!(end.x.hypot(end.y - 7.5) >= 6.0 - 0.01, "{end:?}");
    }
}

/// The 1.5 mm gap is narrower than every available tool. The pocket's
/// 4 mm internal corners still allow a 6 mm mill to reach the far side
/// of the boss, with room left for the finishing allowance.
#[test]
fn an_island_finish_trims_the_side_nearest_the_wall() {
    let coupon = Coupon::open(BOSS_WALL_POCKET);
    let ops = &coupon.suggested.operations;
    let island = ops
        .iter()
        .find(|op| op.kind == OpKind::WallFinish && op.name.starts_with("Finish island wall"))
        .unwrap();
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == island.id)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    let finished = outcome(&planned, &island.id);
    assert_eq!(finished["status"], "planned", "{}", finished["reason"]);
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == island.id)
        .unwrap();
    assert_eq!(path.tool.0, "em6");
    let mut finished_length = 0.0;
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
            let length = motion.curve.length();
            for point in [
                motion.curve.start(),
                motion.curve.point_at(length * 0.5),
                motion.curve.end(),
            ] {
                let radius = point.x.hypot(point.y - 7.5);
                assert!((6.0..6.4).contains(&radius), "{point:?}");
                assert!(point.y <= 9.0, "{point:?}");
            }
            if motion.curve.end().x.hypot(motion.curve.end().y - 7.5) < 6.1 {
                finished_length += length;
            }
        }
    }
    // At least a quarter turn on the final 6 mm radius, beyond the
    // radial preparation pass at R6.3.
    assert!(
        finished_length > 3.0 * std::f64::consts::PI,
        "{finished_length}"
    );
}
