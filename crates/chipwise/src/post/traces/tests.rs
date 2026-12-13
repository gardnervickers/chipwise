use super::*;
use crate::{
    Document, Engine, EngineOptions, Part, PlanControl, PostRequest, SimControl,
    release::{self, CheckedCandidate, ReplayEvidence},
};
use chipwise_finding::{Class, Code, Finding, Severity, code};
use std::collections::BTreeSet;

fn coupon() -> Document {
    let job=serde_json::from_value(serde_json::json!({
        "machine":"pm728vt","material":"aluminum","workholding":"none",
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing","enabled":true,
            "targets":{},"overrides":{"tool":"em4"}}]
    })).unwrap();
    Document::new(
        Part::from_step(include_bytes!(
            "../../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap(),
        job,
    )
}

#[test]
fn checked_export_only_reuses_the_candidate() {
    let doc = coupon();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let store = &engine.replay.postings;
    let export = |engine: &Engine, req: &PostRequest| {
        engine
            .evaluate_post(&doc, &plan, &verification, req)
            .unwrap()
    };
    let cold = Engine::new(EngineOptions::default());
    let default = PostRequest::default();
    let expected = export(&cold, &default);
    assert_eq!(expected.files.len(), 1);
    let before = store.stats().hits;
    assert_eq!(export(&engine, &default), expected);
    assert_eq!(
        store.stats().hits - before,
        u64::from(engine.replay.is_enabled())
    );
    let mut request = PostRequest::default();
    request.file_stem = Some("renamed".into());
    let renamed = export(&engine, &request);
    assert_ne!(renamed.files[0].name, expected.files[0].name);
    assert_eq!(renamed.files[0].text, expected.files[0].text);
    request.options = Some(tcp::Options {
        g28: true,
        ..Default::default()
    });
    let changed = export(&engine, &request);
    assert_eq!(changed, export(&cold, &request));
    assert!(changed.files.is_empty());
    assert_ne!(
        changed.decisions[0].program_identity,
        expected.decisions[0].program_identity
    );
    assert_eq!(export(&engine, &default), expected);

    let replay = verification.setups()[0].replay();
    let mut evidence = ReplayEvidence::from_replay(replay);
    let planned = plan.planned();
    let assess = |evidence: &ReplayEvidence, accepted: &BTreeSet<String>| {
        release::decide_checked(
            planned,
            &planned.programs[0],
            Some(evidence),
            CheckedCandidate::Posted(&expected.files[0].text, BTreeSet::from([0])),
            accepted,
            &[],
        )
    };
    assert!(assess(&evidence, &BTreeSet::new()).eligible);
    let error = Finding::new(
        Code::scoped(code::POST, "unsupported_machine"),
        Class::Unsupported,
        Severity::Error,
    );
    let accepted = BTreeSet::from([error.id()]);
    evidence.findings.push(error);
    assert!(!assess(&evidence, &BTreeSet::new()).eligible);
    assert!(!assess(&evidence, &accepted).eligible);
    evidence.findings.pop();
    assert!(assess(&evidence, &accepted).eligible);
}

#[test]
fn projection_needs_spare_capacity_and_keeps_only_physical_lines() {
    let doc = coupon();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let planned = plan.planned();
    let names = planned
        .job
        .operations
        .iter()
        .filter(|op| !op.name.is_empty())
        .map(|op| (op.id.clone(), op.name.clone()))
        .collect();
    let ((posted, key), _) = crate::post::post_setup_for_replay_shared(
        doc.part().inner(),
        planned,
        &planned.programs[0],
        &names,
        &std::sync::atomic::AtomicBool::new(false),
        Some(&engine.replay),
    )
    .unwrap();
    let Some(key) = key else {
        assert!(!engine.replay.is_enabled());
        return;
    };
    let expected = engine
        .evaluate_post(&doc, &plan, &verification, &PostRequest::default())
        .unwrap();
    let owner = Engine::new(EngineOptions::default());
    let store = &owner.replay.postings;
    let n = Arc::strong_count(&posted);
    {
        let mut checked = store.checked.lock().unwrap();
        checked.remember(key, &posted, CHECKED_BYTES + 1);
        assert_eq!(Arc::strong_count(&posted), n);
        let (_, projection) = checked.export.as_ref().unwrap();
        assert_eq!(&*projection.emitted, &[0]);
        assert_eq!(projection.text, expected.files[0].text);
    }
    let before = store.stats();
    assert_eq!(
        owner
            .evaluate_post(&doc, &plan, &verification, &PostRequest::default())
            .unwrap(),
        expected
    );
    assert_eq!(store.stats(), before, "projection avoids the full store");
    let mut checked = store.checked.lock().unwrap();
    for i in 1..=4 {
        checked.remember([i; 32], &posted, retained_bytes(&posted));
        assert_eq!(checked.export.is_some(), i < 4);
    }
    checked.remember(key, &posted, CHECKED_BYTES + 1);
    assert!(checked.export.is_none());
    assert_eq!(checked.full.stats().evictions, 0);
    checked.full = TraceStore::new(4, CHECKED_BYTES);
    checked.remember(key, &posted, CHECKED_BYTES + 1);
    let bytes = checked.export.as_ref().unwrap().1.bytes();
    checked.remember([0; 32], &posted, CHECKED_BYTES - bytes);
    assert!(checked.export.is_some());
    checked.remember([1; 32], &posted, 1);
    assert!(checked.export.is_none());
    assert_eq!(checked.full.stats().evictions, 0);
    let mut collapsed = (*posted).clone();
    for m in &mut collapsed.move_lines {
        m.lines = None;
    }
    assert!(Export::operations(&collapsed).is_empty());
}

#[test]
fn checked_export_rebuilds_for_new_headers_names_and_motion() {
    use crate::post::{self, PostHeader};
    use chipwise_cam::ValidatedToolpath;
    use chipwise_toolpath::{MachineEvent, Span};
    use std::collections::BTreeMap;
    let doc = coupon();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let planned = plan.planned();
    let program = &planned.programs[0];
    let part = doc.part().inner();
    let original = BTreeMap::new();
    let (before, prior) = post::post_setup_for_replay(
        part,
        planned,
        program,
        &original,
        &std::sync::atomic::AtomicBool::new(false),
        Some(&engine.replay),
    )
    .unwrap();
    let dialect = post::lookup(&planned.job.postprocessor).unwrap();
    let options = post::tcp_options(planned, None).unwrap();
    let check = |program, names, comment| {
        let header = || PostHeader {
            number: post::program_number(planned.effective_post_options.program_number, 0).unwrap(),
            comment,
            operation_names: names,
        };
        let warm = post::export_setup(
            part,
            planned,
            program,
            &options,
            header(),
            Some(&prior),
            &engine.replay.postings,
        )
        .unwrap();
        let fresh = post::post_setup_reusing(
            part,
            planned,
            program,
            dialect.as_ref(),
            &options,
            header(),
            None,
        )
        .unwrap();
        assert_eq!(warm.text, fresh.text);
        assert_eq!(warm.emitted, Export::operations(&fresh));
        assert_ne!(warm.text, before.text);
    };
    let names = BTreeMap::from([(program.toolpaths[0].op.0.clone(), "Changed name".to_owned())]);
    check(program, &names, None);
    check(program, &original, Some("new header"));
    let mut edited = program.clone();
    let mut paths = edited.toolpaths.to_vec();
    paths[0]
        .spans
        .push(Span::Event(MachineEvent::Dwell { seconds: 1.125 }));
    edited.toolpaths = paths
        .into_iter()
        .zip(edited.toolpaths.options())
        .map(|(path, limits)| ValidatedToolpath::restore(path, limits).unwrap())
        .collect();
    check(&edited, &original, None);
}

#[test]
fn a_projection_hit_cannot_release_instructions_that_differ_from_replay() {
    use crate::post::{self, PostHeader};
    let doc = coupon();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let planned = plan.planned();
    let program = &planned.programs[0];
    let part = doc.part().inner();
    let names = planned
        .job
        .operations
        .iter()
        .filter(|op| !op.name.is_empty())
        .map(|op| (op.id.clone(), op.name.clone()))
        .collect();
    let header = || PostHeader {
        number: post::program_number(planned.effective_post_options.program_number, 0).unwrap(),
        comment: None,
        operation_names: &names,
    };
    let dialect = post::lookup(&planned.job.postprocessor).unwrap();
    let options = tcp::Options {
        g28: true,
        ..Default::default()
    };
    let mut request = PostRequest::default();
    request.options = Some(options.clone());
    let resolved = post::resolved_options(planned, options).unwrap();
    let empty = Engine::new(EngineOptions::default());
    let expected = empty
        .evaluate_post(&doc, &plan, &verification, &request)
        .unwrap();
    assert!(expected.files.is_empty());
    let decision = &expected.decisions[0];
    assert!(decision.program_identity.is_some() && decision.replayed_identity.is_some());
    assert_ne!(decision.program_identity, decision.replayed_identity);

    // Give the built-in post enough room for text but not its readback.
    let store = &engine.replay.postings;
    let fresh = post::post_setup_reusing(
        part,
        planned,
        program,
        dialect.as_ref(),
        &resolved,
        header(),
        None,
    )
    .unwrap();
    *store.checked.lock().unwrap() = Checked::new(fresh.text.len() + 1024);
    let ((checked, _), _) = post::post_lowered_setup(
        part,
        planned,
        program,
        dialect.as_ref(),
        &resolved,
        header(),
        None,
        None,
        None,
        |lowering, input| store.post(lowering, input),
    )
    .unwrap();
    assert_eq!(checked.text, fresh.text);
    assert!(retained_bytes(&checked) > fresh.text.len() + 1024);
    if engine.replay.is_enabled() {
        let projection = store
            .checked
            .lock()
            .unwrap()
            .export
            .as_ref()
            .unwrap()
            .1
            .clone();
        let replayed = verification.setups()[0].replay().lowering.as_ref();
        let hit = post::export_setup(part, planned, program, &resolved, header(), replayed, store)
            .unwrap();
        assert!(Arc::ptr_eq(&projection, &hit));
    }
    let before = store.stats();
    let actual = engine
        .evaluate_post(&doc, &plan, &verification, &request)
        .unwrap();
    assert_eq!(before, store.stats(), "no fallback to a full lookup");
    assert_eq!(actual, expected);
}
