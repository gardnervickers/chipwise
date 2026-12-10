//! 3+2 roughing: one roughing operation that cuts from several locked
//! orientations in turn (3+1 on the PM728, whose one rotary turns about X).
//! The coupon is a 12 mm bar with a flat along one side, roughed from
//! 16 mm bar: each orientation takes what the ones before it left.

#[path = "support/wavefront.rs"]
mod wavefront;

use chipwise_cam::{
    Job, OperationOutcome, OperationTargets, Planned, Planner, analyse_step,
    spec::{
        adaptive::{AUTOMATIC_ORIENTATIONS, ORIENTATIONS},
        targets::ROUGHING,
    },
};
use serde_json::{Value, json};

const BAR_FLAT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat.step");
/// The same bar 8 mm long, for checks on the whole part that stay quick.
const BAR_FLAT_SHORT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat-short.step");
/// A 12 mm bar 24 long with a flat 1 mm deep on top from X2 to X10 and a
/// keyway 3 wide and 1 deep underneath from X14 to X22 (#232).
const BAR_FLAT_KEYWAY: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat-keyway.step");
/// The bearing block at half size: two blocks either side of a slot 8 mm
/// wide, with an 11 mm bore through both along Y that dips 2.5 mm below
/// the slot's floor.
const SPLIT_BORE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/split-bore.step");
/// The bar's radius.
const BAR_R: f64 = 6.0;

fn plan(orientations: Value) -> (Planned, String, chipwise_cam::Bounds) {
    plan_on("pm728vt", orientations)
}

fn plan_on(machine: &str, orientations: Value) -> (Planned, String, chipwise_cam::Bounds) {
    let part = analyse_step(BAR_FLAT).unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": machine,
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"custom": [0.0, 0.0, 0.0]},
            "suggest": false
        }],
        "workholding": "none"
    }))
    .unwrap();
    let overrides = [
        ("tool".to_owned(), json!("em4")),
        (ORIENTATIONS.to_owned(), orientations),
    ]
    .into_iter()
    .collect();
    let id = job
        .add_operation(
            ROUGHING.as_str(),
            "top",
            OperationTargets::default(),
            None,
            overrides,
        )
        .unwrap();
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, wavefront::registry())
        .unwrap();
    (planned, id, part.bbox)
}

fn outcome<'a>(planned: &'a Planned, id: &str) -> &'a OperationOutcome {
    planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap_or_else(|| panic!("{id} has no outcome"))
}

/// The plan shows the one operation, and the program holds each visit at
/// its own index, in the listed order, with the tool turned to it. No cut
/// enters the part.
#[test]
fn one_roughing_operation_cuts_from_each_listed_orientation() {
    let (planned, id, part) = plan(json!([
        {"kind": "rotary", "a": 0.0},
        {"kind": "rotary", "a": 180.0},
    ]));

    let ops: Vec<&str> = planned
        .job
        .operations
        .iter()
        .map(|op| op.id.as_str())
        .collect();
    assert_eq!(ops, [id.as_str()], "the job shows the one operation");
    let folded = outcome(&planned, &id);
    assert_eq!(folded["status"], "planned", "{folded:?}");
    let visits: Vec<&str> = folded["visits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|visit| visit.as_str().unwrap())
        .collect();
    assert_eq!(visits.len(), 2, "{folded:?}");
    for visit in &visits {
        assert_eq!(planned.visit_of.get(*visit), Some(&id));
        assert_eq!(outcome(&planned, visit)["visitOf"], id.as_str());
    }

    let program = &planned.programs[0];
    let paths: Vec<&str> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    assert_eq!(paths, visits, "each visit cuts, in the listed order");
    // The flat side is the side the part does not reach to the bar's radius.
    let flat_low = part.min[2] > -BAR_R + 0.1;
    for (path, (a, up)) in program.toolpaths.iter().zip([(0.0, 1.0), (180.0, -1.0)]) {
        let joints = program.rotary_indexes[&path.op.0];
        assert!(((joints[3] - a) / 360.0).fract().abs() < 1e-9, "{joints:?}");
        let spans = serde_json::to_value(&path.spans).unwrap();
        let mut cuts = 0;
        for span in spans.as_array().unwrap() {
            let Some(body) = span.get("constant_axis") else {
                continue;
            };
            assert_eq!(body["axis"][2].as_f64().map(f64::round), Some(up), "{body}");
            for step in body["moves"].as_array().unwrap() {
                if step["kind"] != "cut" {
                    continue;
                }
                cuts += 1;
                let tip: Vec<f64> =
                    serde_json::from_value(step["curve"]["line"]["to"].clone()).unwrap();
                let radius = tip[1].hypot(tip[2]);
                let beside_flat = if flat_low {
                    tip[2] < part.min[2]
                } else {
                    tip[2] > part.max[2]
                };
                let inside =
                    (0.0..=24.0).contains(&tip[0]) && radius < BAR_R - 1e-6 && !beside_flat;
                assert!(!inside, "a cut ends inside the part at {tip:?}");
            }
        }
        assert!(cuts > 0, "the visit at A{a} cuts");
    }
}

/// An orientation list that cannot be read refuses the operation and says
/// why, instead of planning it as an ordinary roughing operation.
#[test]
fn an_unreadable_orientation_list_refuses_and_says_why() {
    let (planned, id, _) = plan(json!([{"rotary": {"a": 0.0}}]));
    let refused = outcome(&planned, &id);
    assert_eq!(refused["status"], "refused", "{refused:?}");
    assert!(
        refused["reason"]
            .as_str()
            .is_some_and(|reason| reason.starts_with("Orientations cannot be read")),
        "{refused:?}"
    );
}

/// Asked to choose, the operation picks the angles that reach the stock,
/// at least the top and the bottom of the bar, and cuts them in
/// ascending rotation.
#[test]
fn automatic_angles_reach_the_stock_in_ascending_rotation() {
    let (planned, id, _) = plan(json!(AUTOMATIC_ORIENTATIONS));
    let folded = outcome(&planned, &id);
    assert_eq!(folded["status"], "planned", "{folded:?}");
    let reached = folded["automaticAngles"]["stockReached"].as_f64().unwrap();
    assert!(reached > 0.5 && reached <= 1.0, "{folded:?}");
    let program = &planned.programs[0];
    for path in &program.toolpaths {
        let visit = outcome(&planned, &path.op.0);
        eprintln!(
            "VISIT A{} spans {} status {} stockLeft {} reason {}",
            program.rotary_indexes[&path.op.0][3],
            path.spans.len(),
            visit["status"],
            visit["stockLeft"],
            visit["reason"]
        );
    }
    let angles: Vec<f64> = program
        .toolpaths
        .iter()
        .map(|path| program.rotary_indexes[&path.op.0][3].rem_euclid(360.0))
        .collect();
    assert!(angles.len() >= 2, "{angles:?}");
    assert!(
        angles.windows(2).all(|pair| pair[0] < pair[1]),
        "{angles:?}"
    );
    for wanted in [0.0, 180.0] {
        assert!(
            angles.iter().any(|a| (a - wanted).abs() < 1e-6),
            "{angles:?}"
        );
    }
}

/// A machine without a rotary axis has no angles to choose from.
#[test]
fn automatic_angles_need_a_rotary_axis() {
    let (planned, id, _) = plan_on("generic-mill", json!(AUTOMATIC_ORIENTATIONS));
    let refused = outcome(&planned, &id);
    assert_eq!(refused["status"], "refused", "{refused:?}");
    assert!(
        refused["reason"]
            .as_str()
            .is_some_and(|r| r.contains("rotary axis")),
        "{refused:?}"
    );
}

/// Angles given to a suggested roughing operation keep it the one
/// operation: planning does not suggest it again beside its visits.
#[test]
fn a_suggested_roughing_operation_takes_angles_without_a_second_copy() {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}}],
        "workholding": "none"
    }))
    .unwrap();
    let part = analyse_step(BAR_FLAT).unwrap();
    let mut planner = Planner::default();
    let outline = planner
        .outline(&part, job, wavefront::registry())
        .unwrap()
        .job;
    let mut job = outline.clone();
    let id = job
        .operations
        .iter()
        .find(|op| op.kind == ROUGHING && op.orientation.is_none())
        .expect("a suggested roughing operation")
        .id
        .clone();
    for op in &mut job.operations {
        op.enabled = op.id == id;
        if op.id == id {
            op.overrides
                .insert(ORIENTATIONS.into(), json!(AUTOMATIC_ORIENTATIONS));
        }
    }
    let planned = planner
        .plan_preview_with_registry(&part, job, wavefront::registry())
        .unwrap();
    let enabled: Vec<&str> = planned
        .job
        .operations
        .iter()
        .filter(|op| op.enabled)
        .map(|op| op.id.as_str())
        .collect();
    assert_eq!(
        enabled,
        [id.as_str()],
        "one operation, not a second suggestion"
    );
    assert_eq!(
        planned
            .job
            .operations
            .iter()
            .filter(|op| op.id == id)
            .count(),
        1
    );
    let folded = outcome(&planned, &id);
    assert_eq!(folded["status"], "planned", "{folded:?}");
}

/// One operation on automatic angles roughs the whole bar: what stands
/// after it is the skin round the part, nowhere much more than the
/// roughing allowance off it, even at the seam between two opposite angles
/// near the bar's equator (#247).
#[test]
fn automatic_angles_rough_the_whole_bar_to_a_skin() {
    let part = analyse_step(BAR_FLAT_SHORT).unwrap();
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}, "suggest": false}],
        "workholding": "none"
    }))
    .unwrap();
    let mut job = job;
    let overrides = [
        ("tool".to_owned(), json!("em4")),
        (ORIENTATIONS.to_owned(), json!(AUTOMATIC_ORIENTATIONS)),
    ]
    .into_iter()
    .collect();
    let id = job
        .add_operation(
            ROUGHING.as_str(),
            "top",
            OperationTargets::default(),
            None,
            overrides,
        )
        .unwrap();
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
        .unwrap();
    assert_eq!(outcome(&planned, &id)["status"], "planned");
    let stock = planned
        .committed_stock()
        .expect("the stock after the operation");
    let mesh = chipwise_cam::engine::environment::part_mesh(&part).unwrap();
    let bvh = chipwise_geom::Bvh::new(&mesh);
    // Sample the bar every half millimetre.
    let step = 0.5;
    let mut left = Vec::new();
    let mut x = step / 2.0;
    while x < 8.0 {
        let mut y = -8.0;
        while y <= 8.0 {
            let mut z = -8.0;
            while z <= 8.0 {
                let point = chipwise_geom::Point3::new(x, y, z);
                if y * y + z * z <= 64.0
                    && stock
                        .occupied(point)
                        .is_ok_and(|occupancy| occupancy.inside)
                    && bvh.signed_distance(point, 10.0).unwrap_or(10.0) > 1.5
                {
                    left.push([x, y, z]);
                }
                z += step;
            }
            y += step;
        }
        x += step;
    }
    let program = &planned.programs[0];
    let angles: Vec<f64> = program
        .toolpaths
        .iter()
        .map(|path| program.rotary_indexes[&path.op.0][3])
        .collect();
    assert!(
        left.is_empty(),
        "at angles {angles:?} ({}), {} samples left more than 1.5 mm off the part, first {:?}",
        outcome(&planned, &id)["automaticAngles"],
        left.len(),
        &left[..left.len().min(8)]
    );
}

/// A bore through a block that opens into a slot is roughed on through
/// (#254). The level that ends inside the block leaves its floor across the
/// bore, a skin above the slot with no stock under it at the next level's
/// floor; that level takes the skin, and the levels below it reach the
/// trough the bore leaves in the slot's floor.
#[test]
fn a_bore_that_opens_into_a_slot_is_roughed_through_to_the_slot_floor() {
    let part = analyse_step(SPLIT_BORE).unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 23.0}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}, "suggest": false}],
        "workholding": "none"
    }))
    .unwrap();
    let overrides = [
        ("tool".to_owned(), json!("em4")),
        // From above for the slot, then along the bore from one side.
        (
            ORIENTATIONS.to_owned(),
            json!([{"kind": "rotary", "a": 0.0}, {"kind": "rotary", "a": 270.0}]),
        ),
    ]
    .into_iter()
    .collect();
    let id = job
        .add_operation(
            ROUGHING.as_str(),
            "top",
            OperationTargets::default(),
            None,
            overrides,
        )
        .unwrap();
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
        .unwrap();
    let folded = outcome(&planned, &id);
    assert_eq!(folded["status"], "planned", "{folded:?}");
    let stock = planned
        .committed_stock()
        .expect("the stock after the operation");
    let mesh = chipwise_cam::engine::environment::part_mesh(&part).unwrap();
    let bvh = chipwise_geom::Bvh::new(&mesh);
    // The trough: under the bore, from the block the tool came through to
    // past the middle of the slot, as far as its flutes reach.
    let step = 0.25;
    let mut left = Vec::new();
    let mut x = 6.0;
    while x <= 18.0 {
        let mut y = -3.5;
        while y <= 0.5 {
            let mut z = -2.5;
            while z <= 0.0 {
                let point = chipwise_geom::Point3::new(x, y, z);
                if stock
                    .occupied(point)
                    .is_ok_and(|occupancy| occupancy.inside)
                    && bvh.signed_distance(point, 10.0).unwrap_or(10.0) > 1.0
                {
                    left.push([x, y, z]);
                }
                z += step;
            }
            y += step;
        }
        x += step;
    }
    assert!(
        left.is_empty(),
        "{} samples in the trough stand more than 1 mm off the part, first {:?}",
        left.len(),
        &left[..left.len().min(8)]
    );
}

/// A 2 mm end mill on automatic angles roughs a short flat that runs out
/// onto the round (#232: its helix orbit was refused), and reports the
/// keyway underneath, whose 3 mm less the wall allowance is too narrow for
/// adaptive clearing, as stock left rather than refusing.
#[test]
fn a_short_flat_roughs_and_a_narrow_keyway_is_reported() {
    let part = analyse_step(BAR_FLAT_KEYWAY).unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 12.4}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}, "suggest": false}],
        "workholding": "none"
    }))
    .unwrap();
    let overrides = [
        ("tool".to_owned(), json!("em2")),
        (ORIENTATIONS.to_owned(), json!(AUTOMATIC_ORIENTATIONS)),
    ]
    .into_iter()
    .collect();
    let id = job
        .add_operation(
            ROUGHING.as_str(),
            "top",
            OperationTargets::default(),
            None,
            overrides,
        )
        .unwrap();
    let planned = Planner::default()
        .plan_with_final_stock_with_registry(&part, job, wavefront::registry())
        .unwrap();
    let folded = outcome(&planned, &id);
    assert_eq!(folded["status"], "planned", "{folded:?}");
    let stock = planned
        .committed_stock()
        .expect("the stock after the operation");
    // Above the flat, more than the floor allowance up, nothing stands.
    let mut standing = Vec::new();
    for i in 0..=12 {
        for j in -4..=4 {
            let point =
                chipwise_geom::Point3::new(2.5 + 0.5 * f64::from(i), 0.5 * f64::from(j), 5.7);
            if stock
                .occupied(point)
                .is_ok_and(|occupancy| occupancy.inside)
            {
                standing.push(point);
            }
        }
    }
    assert!(
        standing.is_empty(),
        "stock stands over the flat at {standing:?}"
    );
    let left = folded["stockLeft"]["text"].as_str().unwrap_or_default();
    assert!(left.contains("too narrow"), "{folded:?}");
}
