//! Feed both hosts the same resolved job. The web host owns names, links
//! and reviews, while decisions and program contents must agree.

use super::*;
use chipwise::{Document, Engine, EngineOptions, PostRequest};

#[test]
fn hosts_agree_on_emitted_motion_omission_and_changed_instructions() {
    let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
    let job = serde_json::from_value(json!({
        "machine":"pm728vt", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[
            {"id":"40000000-0000-4000-8000-000000000001","name":"Face","setup":"top","kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"em4"}},
            {"id":"40000000-0000-4000-8000-000000000002","name":"Missing cutter","setup":"top","kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"missing"}},
            {"id":"40000000-0000-4000-8000-000000000003","name":"Disabled","setup":"top","kind":"facing","enabled":false,"targets":{}}
        ]
    })).unwrap();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(chipwise::Part::from_step(cube).unwrap(), job);
    let plan = engine.plan(&document, &Default::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &Default::default())
        .unwrap();
    let part = document.part().inner();
    let planned = plan.planned();
    let mut draft = Draft::new("cube.step", "");
    draft.engine = planned.job.clone();
    let simulations = Simulations::default();
    let report = verify(
        part,
        planned,
        &draft,
        &simulations,
        ONE_SHOT_REV,
        "",
        |_| {},
    )
    .unwrap();
    let snapshot = snapshot(part, planned, &draft, &report, ONE_SHOT_REV);
    for change in [false, true] {
        let mut request = PostRequest::default();
        let mut body = json!({"fileName":"cube"});
        if change {
            body["options"] = json!({"linear_decimals":5});
            request.options = Some(serde_json::from_value(body["options"].clone()).unwrap());
        }
        let library = engine
            .evaluate_post(&document, &plan, &verification, &request)
            .unwrap();
        let web = output::post(
            part,
            planned,
            &snapshot,
            &body,
            ONE_SHOT_REV,
            "",
            Some(&report),
            &|setup| simulations.completed(setup)?.lowering.clone(),
        )
        .unwrap();
        assert_eq!(
            web.response["export"]["decisions"],
            json!(library.decisions)
        );
        let [decision] = library.decisions.as_slice() else {
            panic!("one setup")
        };
        assert_eq!(decision.eligible, !change, "{decision:?}");
        // Changed instructions hold the setup by a typed finding in both
        // hosts, not by the line that says so.
        let differs: Vec<_> = decision
            .findings()
            .filter(|finding| finding.code == chipwise_finding::code::PROGRAM_DIFFERS)
            .collect();
        assert_eq!(differs.len(), usize::from(change), "{decision:?}");
        assert_eq!(decision.held_for_cause(), change);
        assert_eq!(
            decision.replayed_identity == decision.program_identity,
            !change
        );
        assert!(decision.coverage.as_ref().unwrap().stock_chain_complete);
        assert!(
            decision
                .operations
                .iter()
                .any(|op| op.requested && op.emitted)
        );
        assert!(
            decision
                .operations
                .iter()
                .any(|op| op.requested && !op.emitted && op.reason.is_some()),
            "{decision:?}"
        );
        assert!(
            decision
                .operations
                .iter()
                .any(|op| !op.requested && !op.emitted)
        );
        assert_eq!(web.files.len(), usize::from(!change));
        assert_eq!(web.files.len(), library.files.len());
        if !change {
            assert_eq!(web.files[0].1, library.files[0].text);
        }
    }
}

#[test]
fn hosts_agree_on_the_setup_held_by_an_overlapping_fixture() {
    let flip = include_bytes!("../../../cam/fixtures/coupons/flip.step");
    let part = chipwise::Part::from_step(flip).unwrap();
    let mut draft = Draft::new("flip.step", "");
    let mut planner = chipwise_cam::Planner::default();
    let seeded = planner
        .with_suggested_setups(part.inner(), draft.prepare(part.inner()).unwrap())
        .unwrap();
    let mut job = planner
        .outline(
            part.inner(),
            seeded,
            chipwise_cam::engine::NextRegistry::production(),
        )
        .unwrap()
        .job;
    job.prefs.keep_operation_order = true;
    for op in &mut job.operations {
        op.enabled = op.kind == chipwise_cam::spec::targets::FACING;
    }
    let [x, y, z] = part.inner().bbox.min;
    job.fixtures = serde_json::from_value(json!({"items":[{
        "kind":"box", "id":"interference", "setup":job.setups[0].id, "frame":"model",
        "center":[x+1.5,y+1.5], "size":[1.,1.], "zMin":z+1., "zMax":z+2.
    }]}))
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(part, job);
    let plan = engine.plan(&document, &Default::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &Default::default())
        .unwrap();
    let library = engine
        .evaluate_post(&document, &plan, &verification, &Default::default())
        .unwrap();
    let planned = plan.planned();
    let part = document.part().inner();
    draft.engine = planned.job.clone();
    let simulations = Simulations::default();
    let report = verify(
        part,
        planned,
        &draft,
        &simulations,
        ONE_SHOT_REV,
        "",
        |_| {},
    )
    .unwrap();
    let snapshot = snapshot(part, planned, &draft, &report, ONE_SHOT_REV);
    let web = output::post(
        part,
        planned,
        &snapshot,
        &json!({"fileName":"flip"}),
        ONE_SHOT_REV,
        "",
        Some(&report),
        &|setup| simulations.completed(setup)?.lowering.clone(),
    )
    .unwrap();
    assert_eq!(
        web.response["export"]["decisions"],
        json!(library.decisions)
    );
    let [top, bottom] = library.decisions.as_slice() else {
        panic!("two setups")
    };
    assert!(
        top.reasons.iter().any(|s| s.contains("overlaps the stock")),
        "{top:?}"
    );
    // The planner's blocker holds by its kind, and holds nothing else.
    let fixture = chipwise::release::HoldCause::Blocker {
        kind: "fixture".into(),
    };
    assert!(top.holds.iter().any(|held| held.cause == fixture), "{top:?}");
    assert!(top.held_for_cause() && !top.awaits_verification());
    assert!(bottom.holds.is_empty(), "{bottom:?}");
    assert!(!top.eligible && bottom.eligible, "{top:?} {bottom:?}");
    assert_eq!(web.files.len(), 1);
    assert_eq!(web.files[0].1, library.files[0].text);
}
