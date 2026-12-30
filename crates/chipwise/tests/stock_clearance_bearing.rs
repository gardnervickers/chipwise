//! Keep the saved bearing job complete through independent decoded replay.
#[allow(dead_code)]
#[path = "../examples/slicer_client.rs"]
mod slicer_client;

use std::collections::BTreeSet;

use chipwise::{Document, Engine, EngineOptions, Part, post::program_identity};
use chipwise_gcode::contract::Severity;

#[test]
#[ignore = "dense saved bearing job; run in the opt-in NixOS stock qualification"]
fn bearing_releases_all_requested_cuts_with_continuous_clearance() {
    let part = Part::from_step(include_bytes!("../../../cam/samples/bearing-block.step")).unwrap();
    let draft = chipwise::config::read_draft(
        serde_json::from_slice(include_bytes!(
            "../../../cam/samples/bearing-block.job.json"
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(draft.limitations_details().is_empty());
    let job = draft.prepare_for_plan(part.inner()).unwrap();
    let doc = Document::new(part, job);
    let authored: BTreeSet<_> = doc
        .job()
        .operations
        .iter()
        .map(|op| op.id.as_str())
        .collect();
    assert!(!authored.is_empty());
    assert_eq!(authored.len(), doc.job().operations.len());

    let out = slicer_client::run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    let plan = out.plan.planned();
    let outcomes = &plan.operation_outcomes;
    let planned: BTreeSet<_> = outcomes
        .iter()
        .map(|op| op["id"].as_str().unwrap())
        .collect();
    assert_eq!(planned, authored);
    assert_eq!(outcomes.len(), authored.len());
    for op in outcomes {
        assert_eq!(op["status"], "planned", "{op:?}");
        let omissions = &op["cutOmissions"];
        assert!(
            omissions.is_null() || omissions["count"].as_u64() == Some(0),
            "{} omitted cuts: {omissions}",
            op["id"]
        );
    }
    for program in &plan.programs {
        assert!(
            program.omitted.values().all(Vec::is_empty),
            "{}",
            program.setup
        );
    }
    assert!(out.shortfalls().is_empty(), "{:?}", out.shortfalls());

    let [file] = out.posted.files.as_slice() else {
        panic!(
            "expected one released bearing program: {:?}",
            out.posted.decisions
        );
    };
    let [decision] = out.posted.decisions.as_slice() else {
        panic!("expected one release decision");
    };
    let [simulation] = out.verification.setups() else {
        panic!("expected one replayed setup");
    };
    assert!(
        out.posted.held.is_empty() && decision.eligible,
        "{decision:?}"
    );
    assert_eq!(file.setup, decision.setup);
    assert_eq!(file.setup, simulation.setup());
    assert!(simulation.posted() && simulation.stock_chain_complete());
    assert!(
        decision
            .coverage
            .as_ref()
            .is_some_and(|coverage| { coverage.stock_chain_complete && !coverage.decode_stopped })
    );
    let identity = program_identity(&file.text);
    assert_eq!(
        decision.program_identity.as_deref(),
        Some(identity.as_str())
    );
    assert_eq!(decision.replayed_identity, decision.program_identity);
    assert_eq!(simulation.replay().program, decision.program_identity);

    let emitted: BTreeSet<_> = decision
        .operations
        .iter()
        .map(|op| {
            assert!(op.requested && op.planned && op.emitted, "{op:?}");
            op.id.as_str()
        })
        .collect();
    assert_eq!(emitted, authored);
    assert_eq!(decision.operations.len(), authored.len());

    let motion = simulation.motion();
    assert!(
        motion
            .findings
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        motion.findings
    );
    let mut cutting = BTreeSet::new();
    for movement in motion.moves.iter().filter(|m| !m.is_non_cutting()) {
        let index = movement.op.expect("decoded cut has an operation");
        cutting.insert(simulation.replay().ops[index].as_str());
    }
    assert_eq!(cutting, authored);
    assert!(simulation.stock().collisions.is_empty());
    let audit = simulation.continuous_stock();
    assert_eq!(audit.checked, motion.moves.len(), "{audit:?}");
    assert!(audit.is_clear() && audit.issues.is_empty(), "{audit:?}");
}
