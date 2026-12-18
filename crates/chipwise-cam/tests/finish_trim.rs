//! A finish that meets an obstacle on part of a pass cuts the rest of it,
//! on the boss-wall pocket coupon of `cam/fixtures/coupons/make_coupons.py`:
//! a 34 x 24 mm pocket 4 mm deep whose 6 mm boss stands 1.5 mm from the
//! +Y wall, a gap no 6 mm cutter fits.

use chipwise_cam::spec::OpKind;
use chipwise_toolpath::{MoveKind, Span};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/roughing.rs"]
mod roughing;

use coupon::{Coupon, outcome, suggested};

const BOSS_WALL_POCKET: &[u8] =
    include_bytes!("../../../cam/fixtures/coupons/boss-wall-pocket.step");

/// The cutter cannot pass between the boss and the wall. Finishing the
/// pocket wall used to refuse the whole toolpath over that one stretch. It
/// now stops short each side of the gap, comes in and leaves there, and
/// finishes the rest of the wall.
#[test]
fn a_pocket_contour_leaves_the_gap_beside_a_boss_and_finishes_the_rest() {
    let coupon = Coupon::open(BOSS_WALL_POCKET);
    for (tool, radius, clearance) in [
        ("em6", 3.0, None),
        ("em12", 6.0, None),
        ("em6", 3.0, Some(0.05)),
    ] {
        check_pocket_wall(&coupon, tool, radius, clearance);
    }
}

fn check_pocket_wall(coupon: &Coupon, tool: &str, radius: f64, clearance: Option<f64>) {
    let ops = &coupon.suggested.operations;
    let walls = ops
        .iter()
        .find(|op| op.kind == OpKind::OutsideProfile && op.name.starts_with("Finish pocket wall"))
        .expect("the pocket wall is suggested a finish")
        .id
        .clone();
    let mut job = coupon.job(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == walls)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    // A larger rougher leaves extra stock at the corners. Keep the same
    // cutter for both operations so this measures obstacle trimming.
    for op in &mut job.operations {
        if op.id == walls || op.kind.as_str() == "roughing" {
            op.overrides.insert("tool".into(), serde_json::json!(tool));
        }
        if op.id == walls
            && let Some(clearance) = clearance
        {
            op.overrides
                .insert("bottom_allowance_mm".into(), serde_json::json!(clearance));
        }
    }
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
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
    assert_eq!(path.tool.0, tool);
    // Measure coverage in the part frame. Summed length lets repeated
    // passes hide a skipped wall. Check both wings beside the boss, the
    // opposite wall and both sides, clear of the 4 mm corner blends.
    let (x, y) = (17.0 - radius, 12.0 - radius);
    // Coupon top at Z12, floor 4 mm below. Only an explicit allowance
    // should raise the finishing stroke above the model floor.
    let target_z = 12.0 - 4.0 + clearance.unwrap_or(0.0);
    let mut stations = vec![(0.0, -y)];
    for sign in [-1.0, 1.0] {
        stations.extend([(sign * 10.0, y), (sign * 10.0, -y)]);
        stations.extend([-5.0, 0.0, 5.0].map(|row| (sign * x, row)));
    }
    for motion in &cuts {
        let length = motion.curve.length();
        let samples = (length / 0.05).ceil().max(1.0) as usize;
        for i in 0..=samples {
            let p = motion.curve.point_at(length * i as f64 / samples as f64);
            assert!(p.x.hypot(p.y - 7.5) >= radius + 3.0 - 0.01, "{tool} {p:?}");
            assert!(p.z >= target_z - 0.01, "{tool} below Z{target_z}: {p:?}");
            if (p.z - target_z).abs() < 0.01 {
                stations.retain(|&(u, v)| (p.x - u).hypot(p.y - v) > 0.05);
            }
        }
    }
    assert!(
        stations.is_empty(),
        "{tool} missed {stations:?} at Z{target_z}"
    );
    // Even an untrimmed rectangular loop would fit in this perimeter.
    let length: f64 = cuts.iter().map(|motion| motion.curve.length()).sum();
    assert!(length <= 4.0 * (x + y), "{tool} retraces the wall");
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
        .find(|op| op.kind == OpKind::OutsideProfile && op.name.starts_with("Finish island wall"))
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
                // The analytic final arc lies on R6. Reconstructing its
                // radius from points can round down by a few ulps.
                assert!((6.0 - 1e-12..6.4).contains(&radius), "{point:?}");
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
