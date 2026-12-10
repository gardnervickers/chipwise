//! Operations that share a tool share its stickout, so moving one operation
//! onto a tool replans the operations on that tool and nothing else.

use chipwise_cam::spec::OpKind;
use chipwise_cam::{OperationPlanningSource, Planned, Planner};
use serde_json::json;

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use coupon::{Coupon, outcome, suggested};

const HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");

fn stickout(planned: &Planned, id: &str) -> f64 {
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    op.params["stickout"]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("{id} has no stickout: {}", op.params))
}

/// Whether the operation's path was planned in this run or kept from an
/// earlier one.
fn source(planned: &Planned, id: &str) -> &'static str {
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no outcome"));
    match outcome.planning.expect("planned or reused").source {
        OperationPlanningSource::Planned => "planned",
        OperationPlanningSource::Reused => "reused",
    }
}

// The holes coupon suggests three spot drills. Facing and the spots plan in
// well under a second.
#[test]
fn moving_a_spot_drill_onto_a_shared_tool_replans_only_that_tools_spots() {
    let coupon = Coupon::open(HOLES);
    let facing = coupon.suggestion("top", "facing");
    let spots: Vec<String> = coupon
        .suggested
        .operations
        .iter()
        .filter(|op| op.kind == OpKind::Spot)
        .map(|op| op.id.clone())
        .collect();
    assert_eq!(spots.len(), 3, "{spots:?}");
    let [moved, sharing, apart] = [&spots[0], &spots[1], &spots[2]];

    let mut job = coupon.job(
        std::iter::once(&facing)
            .chain(&spots)
            .map(|id| suggested(id))
            .collect(),
    );
    let tool = |job: &mut chipwise_cam::Job, id: &str, tool: &str| {
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        op.overrides.insert("tool".into(), json!(tool));
    };
    tool(&mut job, sharing, "spot-long");
    tool(&mut job, moved, "spot1");
    tool(&mut job, apart, "spot1");
    let mut planner = Planner::default();
    let first = coupon.plan_with(&mut planner, job.clone());
    for id in std::iter::once(&facing).chain(&spots) {
        assert_eq!(outcome(&first, id)["status"], "planned", "{id}");
        assert_eq!(source(&first, id), "planned", "{id}");
    }

    // Nothing changed: nothing is planned again.
    let again = coupon.plan_with(&mut planner, job.clone());
    for id in std::iter::once(&facing).chain(&spots) {
        assert_eq!(source(&again, id), "reused", "{id}");
    }

    tool(&mut job, moved, "spot-long");
    let edited = coupon.plan_with(&mut planner, job);
    assert_eq!(source(&edited, &facing), "reused");
    assert_eq!(source(&edited, moved), "planned");
    for id in &spots {
        assert_eq!(outcome(&edited, id)["status"], "planned", "{id}");
    }
    assert_eq!(stickout(&edited, moved), stickout(&edited, sharing));
    // The spot left alone on the other tool keeps its path unless its
    // stickout changed with the tool's remaining holes.
    if stickout(&edited, apart) == stickout(&first, apart) {
        assert_eq!(source(&edited, apart), "reused");
    }
}
