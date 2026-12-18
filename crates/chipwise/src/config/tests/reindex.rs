//! An orientation-only edit carries the cutter side with the workpiece.
use super::*;
use chipwise_cam::ChainSide;

fn plate() -> (Part, Draft) {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let mut draft = read_draft(
        serde_json::from_str(include_str!(
            "../../../../../cam/acceptance/trials/parts/replays/rotary-end-tabs.chipwise.json"
        ))
        .unwrap(),
    )
    .unwrap();
    draft.engine.operations.truncate(1);
    draft
        .ops
        .retain(|id, _| id == &draft.engine.operations[0].id);
    (part, draft)
}

#[test]
fn copy_to_opposed_index_keeps_both_local_and_operation_side_on_the_same_material() {
    let (part, mut draft) = plate();
    let source = draft.engine.operations[0].id.clone();
    let targets = draft.engine.operations[0].targets.as_mut().unwrap();
    targets.chains[0].side = Some(ChainSide::Outside);
    targets.chains[0].offset = 0.25;
    let original = targets.clone();
    let result = draft
        .edit("duplicate", Some(&source), &json!({}), None, &part)
        .unwrap();
    let copy = result["opId"].as_str().unwrap();
    draft
        .edit(
            "edit",
            Some(copy),
            &json!({"orientation":{"kind":"rotary","a":180}}),
            None,
            &part,
        )
        .unwrap();
    let index = draft.operation_index(copy).unwrap();
    let targets = draft.engine.operations[index].targets.as_ref().unwrap();
    assert_eq!(targets.chains[0].side, Some(ChainSide::Inside));
    assert_eq!(targets.chains[0].offset, 0.25);
    assert!(targets.chains[1].flip_side);
    assert_eq!(
        draft.engine.operations[0].targets.as_ref().unwrap().chains,
        original.chains
    );
    let planned = plan_for_part(&part, draft.prepare(&part).unwrap()).unwrap();
    for op in &planned.job.operations {
        assert_eq!(op.status.as_deref(), Some("planned"), "{:?}", op.reason);
    }
    draft
        .edit(
            "edit",
            Some(copy),
            &json!({"orientation":null}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(
        draft.engine.operations[index]
            .targets
            .as_ref()
            .unwrap()
            .chains,
        original.chains
    );
}

#[test]
fn replacing_the_operation_side_at_the_new_index_does_not_flip_it_twice() {
    let (part, mut draft) = plate();
    let id = draft.engine.operations[0].id.clone();
    draft
        .edit_op(
            Some(&part),
            &id,
            &json!({
                "orientation":{"kind":"rotary","a":180},
                "params":{"side":"inside"}
            }),
        )
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    let op = &job.operations[0];
    assert_eq!(op.overrides["side"], "inside");
    assert!(
        op.targets
            .as_ref()
            .unwrap()
            .chains
            .iter()
            .all(|c| !c.flip_side)
    );
}

#[test]
fn on_guide_sign_tracks_the_tool_axis_only_for_carried_open_placement() {
    let (part, mut draft) = plate();
    let op = &mut draft.engine.operations[0];
    let id = op.id.clone();
    let targets = op.targets.as_mut().unwrap();
    targets.chains[0].side = Some(ChainSide::On);
    targets.chains[0].offset = -0.4;
    let original = targets.clone();
    let axis = |y, z| json!({"orientation":{"kind":"tool_axis","axis":[0.,y,z]}});
    draft.edit_op(Some(&part), &id, &axis(-1, 0)).unwrap();
    assert_eq!(
        draft.engine.operations[0].targets.as_ref().unwrap().chains,
        original.chains
    );
    draft.edit_op(Some(&part), &id, &axis(1, 0)).unwrap();
    assert_eq!(
        draft.engine.operations[0].targets.as_ref().unwrap().chains[0].offset,
        0.4
    );
    let mut replace = axis(-1, 0);
    replace["targets"] = serde_json::to_value(&original).unwrap();
    draft.edit_op(Some(&part), &id, &replace).unwrap();
    assert_eq!(
        draft.engine.operations[0].targets.as_ref().unwrap().chains,
        original.chains
    );
}

#[test]
fn linked_receivers_carry_only_open_sides_and_leave_the_donor_untouched() {
    let (part, mut draft) = plate();
    let mut receiver = draft.engine.operations[0].clone();
    let donor = &mut draft.engine.operations[0];
    let guides = &mut donor.targets.as_mut().unwrap().chains;
    // This additional rim is closed. An inside/outside choice on it is independent
    // of the viewing direction. Find it by topology, not a face number.
    let rim = (0..part.mesh["face_wires"].as_array().unwrap().len())
        .filter_map(|i| part.face_chains(i).ok())
        .flatten()
        .find(|c| {
            c.closed
                && c.edges
                    .iter()
                    .all(|e| guides.iter().all(|g| !g.edges.contains(e)))
        })
        .unwrap();
    guides.push(rim.clone());
    let original = guides.clone();
    receiver.id = "receiver".into();
    receiver.targets = Some(OperationTargets {
        chain_source: Some(donor.id.clone()),
        chain_uses: vec![
            chipwise_cam::ChainUse {
                edges: guides[0].edges.clone(),
                side: Some(ChainSide::On),
                offset: 0.6,
                end_extension: 2.,
                ..Default::default()
            },
            chipwise_cam::ChainUse {
                edges: rim.edges.clone(),
                side: Some(ChainSide::Inside),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    draft.engine.operations.push(receiver);
    let change = |a| json!({"orientation":{"kind":"rotary","a":a}});
    draft
        .edit_op(Some(&part), "receiver", &change(180))
        .unwrap();
    let uses = &draft.engine.operations[1]
        .targets
        .as_ref()
        .unwrap()
        .chain_uses;
    assert_eq!(uses[0].offset, -0.6);
    assert_eq!(uses[0].end_extension, 2.);
    assert_eq!(uses[1].side, Some(ChainSide::Inside));
    assert_eq!(uses.len(), 3);
    assert_eq!(uses[2].edges, original[1].edges);
    assert!(uses[2].flip_side);
    assert_eq!(
        draft.engine.operations[0].targets.as_ref().unwrap().chains,
        original
    );
    draft.edit_op(Some(&part), "receiver", &change(0)).unwrap();
    assert_eq!(
        draft.engine.operations[1]
            .targets
            .as_ref()
            .unwrap()
            .chain_uses
            .len(),
        2
    );
}
