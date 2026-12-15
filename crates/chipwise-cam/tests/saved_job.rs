//! A saved job plans as the plan it was saved from (#99, #104). The outline
//! lists a plan's operations in order without generating their toolpaths.

use chipwise_cam::spec::OpKind;
use chipwise_cam::{Job, Planner, analyse_step, engine::NextRegistry};

/// A 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");

/// Each operation's ID, name and place in the order.
fn listed(job: &Job) -> Vec<(&str, &str, Option<u32>)> {
    job.operations
        .iter()
        .map(|op| (op.id.as_str(), op.name.as_str(), op.order))
        .collect()
}

fn rest_tool(job: &Job) -> &str {
    let rest = job
        .operations
        .iter()
        .find(|op| op.name == "Rest roughing Z-5")
        .expect("floor rest cut");
    rest.params["tool"]["value"].as_str().unwrap()
}

/// The pocket's wall finish adjoins the floor that the default job prepares
/// with a rest cut, and its 3 mm corners hold that cut to a 6 mm tool. A plan
/// that cannot cut the wall saves it switched off with its reason. The next
/// plan must shape the same rest cut in the same order. A wall the operator
/// disabled is no longer requested, so the rest cut is not sized to it.
#[test]
fn a_switched_off_pocket_contour_still_shapes_the_floor_rest_and_order() {
    let part = analyse_step(POCKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let initial = planner
        .outline(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            registry,
        )
        .unwrap()
        .job;
    assert_eq!(rest_tool(&initial), "em6");
    let wall = initial
        .operations
        .iter()
        .position(|op| {
            op.kind == OpKind::OutsideProfile && op.name.starts_with("Finish pocket wall")
        })
        .expect("pocket wall finish");

    let mut saved = initial.clone();
    saved.operations[wall].enabled = false;
    saved.operations[wall].status = Some("disabled".into());
    saved.operations[wall].reason = Some("No admissible entry.".into());
    let switched_off = planner.outline(&part, saved.clone(), registry).unwrap().job;
    assert_eq!(listed(&switched_off), listed(&initial));
    assert_eq!(rest_tool(&switched_off), "em6");

    saved.operations[wall].status = None;
    saved.operations[wall].reason = None;
    let disabled = planner.outline(&part, saved, registry).unwrap().job;
    assert_eq!(listed(&disabled), listed(&initial));
    assert_ne!(rest_tool(&disabled), "em6");
}

/// A floor rest cut belongs to the requested suggestions. In manual mode
/// it survives a save, but deleting it is final until the next request.
#[test]
fn floor_rest_is_added_only_when_suggestions_are_requested() {
    let part = analyse_step(POCKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let suggested = planner
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let mut job = planner.outline(&part, suggested, registry).unwrap().job;
    assert_eq!(rest_tool(&job), "em6");
    let rest_id = job
        .operations
        .iter()
        .find(|op| op.id.starts_with("top-roughing-rest-"))
        .unwrap()
        .id
        .clone();
    for setup in &mut job.setups {
        setup.fixture_program = false;
    }
    for op in &mut job.operations {
        if let Some(tool) = op.params["tool"]["value"].as_str() {
            op.overrides.insert("tool".into(), tool.into());
        }
    }
    let mut saved = planner.outline(&part, job, registry).unwrap().job;
    assert_eq!(rest_tool(&saved), "em6");
    saved.operations.retain(|op| op.id != rest_id);
    let mut manual = planner.outline(&part, saved, registry).unwrap().job;
    assert!(manual.operations.iter().all(|op| op.id != rest_id));
    manual
        .setups
        .iter_mut()
        .find(|s| s.id == "top")
        .unwrap()
        .fixture_program = true;
    let again = planner.outline(&part, manual, registry).unwrap().job;
    assert_eq!(rest_tool(&again), "em6");
    assert_eq!(
        again
            .operations
            .iter()
            .filter(|op| op.id == rest_id)
            .count(),
        1
    );
}
