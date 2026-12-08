//! A host can ask the planner to keep the stock each operation was planned
//! on. Asking changes what the plan holds on to and nothing else.

use chipwise_cam::{OperationPlanningSource, Planned, Planner};
use chipwise_geom::Point3;

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");

fn reused(planned: &Planned, id: &str) -> bool {
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    outcome.planning.unwrap().source == OperationPlanningSource::Reused
}

#[test]
fn a_plan_keeps_the_stock_before_each_operation_only_when_asked() {
    let coupon = coupon::Coupon::open(FLIP);
    let facing = coupon.suggestion("top", "facing");
    let profile = coupon.suggestion("top", "outside_profile");
    let job = coupon.job(vec![
        coupon::suggested(&facing),
        coupon::suggested(&profile),
    ]);
    let plan = |planner: &mut Planner| {
        planner
            .plan_with_final_stock_with_registry(&coupon.part, job.clone(), wavefront::registry())
            .unwrap()
    };

    let plain = plan(&mut Planner::default());
    for id in [&facing, &profile] {
        let result = coupon::outcome(&plain, id);
        assert_eq!(result["status"], "planned", "{result}");
    }
    assert!(
        plain
            .programs
            .iter()
            .all(|setup| setup.stock_before.is_empty())
    );

    let mut planner = Planner::default();
    planner.set_stock_record(true);
    let recorded = plan(&mut planner);
    // The same plan, to the byte: toolpaths, outcomes and warnings.
    assert_eq!(
        serde_json::to_vec(&recorded).unwrap(),
        serde_json::to_vec(&plain).unwrap()
    );

    let record = &recorded.programs[0].stock_before;
    assert_eq!(record.keys().map(String::as_str).collect::<Vec<_>>(), {
        let mut ids = [facing.as_str(), profile.as_str()];
        ids.sort_unstable();
        ids
    });
    // Facing was planned on the blank, which stands above the part. The
    // profile was planned on what facing left: the layer above is gone, and
    // the stock beside the part is still there for the profile to cut.
    let bbox = coupon.part.bbox;
    let middle = |axis: usize| bbox.min[axis].midpoint(bbox.max[axis]);
    let above = Point3::new(middle(0), middle(1), bbox.max[2] + 0.3);
    let beside = Point3::new(bbox.max[0] + 0.3, middle(1), middle(2));
    let inside = |id: &str, point| record[id].occupied(point).unwrap().inside;
    assert!(inside(&facing, above) && inside(&facing, beside));
    assert!(!inside(&profile, above) && inside(&profile, beside));
    // The plan ends with the profile cut as well.
    let last = recorded.committed_stock().unwrap();
    assert!(!last.occupied(beside).unwrap().inside);

    // Planning again reuses both operations and keeps the record.
    let again = plan(&mut planner);
    assert!(reused(&again, &facing) && reused(&again, &profile));
    assert_eq!(again.programs[0].stock_before.len(), 2);
    assert!(
        !again.programs[0].stock_before[&profile]
            .occupied(above)
            .unwrap()
            .inside
    );

    // A record is not kept once it is no longer asked for.
    planner.set_stock_record(false);
    assert!(plan(&mut planner).programs[0].stock_before.is_empty());
}
