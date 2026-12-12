use chipwise_finding::{code, Body, Class, Finding, FindingEvidence, Severity};
use serde_json::{json, Value};

use crate::{build_model, SheetModel};

fn report(value: Value) -> SheetModel {
    build_model(&serde_json::from_value(value).unwrap())
}

#[test]
fn repeated_notes_collapse_and_checks_show_twelve_before_overflow() {
    let mut notes = vec![json!("Repeat this finding."); 64];
    notes.push(json!({
        "text": "Hand deburr the chamfers",
        "count": 2,
        "targets": [{"feature":"chamfers:1"}, {"feature":"chamfers:2"}],
    }));
    notes.extend((1..=13).map(|n| json!(format!("Finding {n}"))));
    let model = report(json!({
        "job": {"readiness": {"notes": notes}},
        "generatedAt": "2026-11-27 09:30",
    }));
    let checks = model.checks;
    assert_eq!(checks.len(), 13);
    assert_eq!(checks[0].text, "Repeat this finding (x64).");
    assert_eq!(checks[1].text, "Hand deburr the chamfers (x2).");
    assert_eq!(checks[11].text, "Finding 10.");
    assert_eq!(checks[12].text, "+3 more notes (see the job in Chipwise)");
}

/// A job that runs as posted, with these readiness notes and verification rows.
fn posted(notes: Value, problems: Value) -> Value {
    json!({
        "job": {
            "rev":1,
            "readiness":{"state":"ready", "coverage":{}, "notes":notes},
            "setups":[{"id":"top","ops":[{"id":"rough","name":"Rough"}]}],
        },
        "post":{"rev":1, "export":{"eligible":true}},
        "verify":{"rev":1, "current":true, "problems":problems},
        "generatedAt": "2026-11-27 09:30",
    })
}

fn evidence(finding: Finding) -> Value {
    serde_json::to_value(FindingEvidence::from(&finding)).unwrap()
}

fn thread(face: usize, size: &str) -> Finding {
    Finding {
        setup: Some("top".into()),
        face: Some(face),
        detail: Some(size.into()),
        fingerprint: Some(format!("thread:{face}")),
        ..Finding::new(code::THREAD_NOT_CUT, Class::Skipped, Severity::Note)
    }
}

/// Stock left is not on the sheet in any form: not as a plan note or a
/// verification row, not accepted, not in an operation's row, not counted in
/// the status and not in the typed findings.
#[test]
fn stock_left_is_not_reported_anywhere_on_the_sheet() {
    let corner = "Stock near open pocket centred at X 2, Y 3, Z -4 mm, about 2 by 1 mm with up to 0.2 mm of confirmed excess.";
    let bore = "Stock near blind bore centred at X 8, Y 5, Z -8 mm, about 3 by 3 mm with up to 0.4 mm of confirmed excess.";
    let excess = Finding {
        setup: Some("top".into()),
        op: Some("rough".into()),
        observed: Some(0.4),
        body: Some(Body::Stock),
        fingerprint: Some("cells".into()),
        ..Finding::new(code::EXCESS, Class::Excess, Severity::Warning)
    };
    let model = report(posted(
        json!([
            {"kind":"left","severity":"note","text":corner,"count":1,"targets":[{"problem":1}]},
            {"kind":"left","severity":"note","text":bore,"count":1,"targets":[{"problem":2}]},
            // A plan's own leftover, with and without its severity.
            {"kind":"left","text":"Corner round left by the 6 mm cutter","target":{"op":"rough"}},
            {"kind":"left","severity":"note","count":2,"text":"2 left notes",
             "targets":[{"op":"rough","wallLeftover":"north"},{"op":"rough","wallLeftover":"south"}]},
            // The replay's stock row raised as a warning.
            {"kind":"left","severity":"warning","text":"Excess stock remains","target":{"problem":4}},
        ]),
        json!([
            {"id":1,"kind":"left","severity":"note","setup":"top","text":corner},
            {"id":2,"kind":"left","severity":"note","setup":"top","text":bore},
            {"id":3,"kind":"left","severity":"note","setup":"top","op":"rough",
             "text":"A corner is left uncut","accepted":true,"acceptanceNote":"Hand-finish"},
            {"id":4,"kind":"left","severity":"warning","setup":"top","op":"rough",
             "text":"Excess stock remains","findingEvidence":evidence(excess)},
        ]),
    ));
    assert!(model.checks.is_empty(), "{:?}", model.checks);
    assert!(model.findings.is_empty());
    assert!(model.setups[0].ops[0].notes.is_empty());
    assert_eq!(model.status.label, "READY TO RUN");
    assert_eq!(
        model.status.sentences[1],
        "0 notes and 0 accepted items below."
    );
}

/// What the sheet leaves out is decided by the typed fields, never the
/// words: a hold, a leftover the planner raises as a warning and every
/// other note stay, whatever they say.
#[test]
fn holds_defects_and_other_notes_stay_beside_stock_left() {
    let mut input = posted(
        json!([
            {"kind":"left","severity":"warning","text":"Clamp C1 keeps the tool off part of this cut",
             "target":{"op":"rough","fixture":"C1"}},
            {"kind":"left","severity":"note","text":"Clamp C1 keeps the tool off part of this cut",
             "target":{"op":"rough","fixture":"C1"}},
        ]),
        json!([
            {"id":1,"kind":"skipped_cut","severity":"note","setup":"top","op":"rough",
             "text":"2 of 9 cuts left out: the holder would meet stock"},
            {"id":2,"kind":"left","severity":"note","setup":"top",
             "text":"2 of 9 cuts left out: the holder would meet stock"},
            {"id":3,"kind":"left","severity":"error","setup":"top","op":"rough",
             "text":"Stock under review stands above the floor","blocksPost":true},
        ]),
    );
    let model = report(input.clone());
    let checks: Vec<_> = model
        .checks
        .iter()
        .map(|c| (c.tag, c.text.as_str()))
        .collect();
    assert_eq!(
        checks,
        [
            ("Note", "Clamp C1 keeps the tool off part of this cut."),
            (
                "Note",
                "2 of 9 cuts left out: the holder would meet stock (setup 1, op 1)."
            ),
        ]
    );
    assert_eq!(model.status.label, "NOT READY — DO NOT RUN");
    assert_eq!(
        model.status.sentences,
        ["Stock under review stands above the floor (setup 1, op 1)."]
    );

    // An accepted row that is not stock left keeps its acceptance.
    input["verify"]["problems"][0]["accepted"] = true.into();
    input["verify"]["problems"][0]["acceptanceNote"] = "Hand-finish".into();
    input["verify"]["problems"].as_array_mut().unwrap().pop();
    let model = report(input);
    assert_eq!(model.checks[1].tag, "Accepted");
    assert!(model.checks[1].text.contains("Hand-finish"));
    assert_eq!(model.setups[0].ops[0].notes[0].tag, "Accepted");
    assert_eq!(
        model.status.sentences[1],
        "1 note and 1 accepted item below."
    );
}

/// A thread that was not cut is one note, however many rows and plan notes
/// refer to it. Words alone never make one: the same words under another
/// code, or none, are stock left. Another thread is another note.
#[test]
fn a_thread_not_cut_is_one_note_however_often_it_is_referred_to() {
    let holes = "2 M5×0.8 holes are not threaded";
    let m5 = evidence(thread(7, "M5×0.8"));
    let m6 = evidence(thread(9, "M6×1"));
    let row = |id: u32, finding: &str, text: &str, evidence: &Value| {
        json!({"id":id,"kind":"left","severity":"note","setup":"top","code":"replay.thread_not_cut",
               "finding":finding,"text":text,"findingEvidence":evidence,"count":2})
    };
    let model = report(posted(
        json!([
            {"kind":"left","severity":"note","text":holes,"target":{"problem":1,"setup":"top"}},
            {"kind":"left","severity":"note","text":holes,"target":{"problem":2,"setup":"top"}},
        ]),
        json!([
            row(1, "thread-group:m5", holes, &m5),
            row(2, "thread-group:m5", holes, &m5),
            {"id":3,"kind":"left","severity":"note","setup":"top","text":holes},
            {"id":4,"kind":"left","severity":"note","setup":"top","code":"replay.excess","text":holes},
            row(5, "", "M6×1 hole is not threaded", &m6),
        ]),
    ));
    let checks: Vec<_> = model
        .checks
        .iter()
        .map(|c| (c.tag, c.text.as_str()))
        .collect();
    assert_eq!(
        checks,
        [
            ("Note", "2 M5×0.8 holes are not threaded."),
            ("Note", "M6×1 hole is not threaded."),
        ]
    );
    assert_eq!(
        model.status.sentences[1],
        "2 notes and 0 accepted items below."
    );
    let findings: Vec<_> = model.findings.iter().map(|f| &f.finding.code).collect();
    assert_eq!(findings, [&code::THREAD_NOT_CUT, &code::THREAD_NOT_CUT]);
}

/// A feature the planner made no toolpath for is stock left and is not
/// said. In a group it shares with real diagnostics, only it goes: each
/// remaining target says its own words, also where they match the skipped
/// one's. A group with nothing skipped keeps its grouping.
#[test]
fn skipped_features_leave_their_groups_and_real_diagnostics_stay() {
    let skipped = |feature: &str| json!({"feature":feature,"warningCode":"feature_skipped"});
    let model = report(posted(
        json!([
            {"kind":"pocket","severity":"warning","count":3,"text":"3 pocket notes","targets":[
                {"feature":"pockets:1","warningCode":"feature_skipped","text":"Pocket 1: no toolpath names it"},
                {"feature":"pockets:2","warningCode":"wall_too_thin",
                 "text":"Pocket 2: the wall is thinner than the cutter can leave"},
                {"feature":"pockets:3","warningCode":"feature_skipped","text":"Pocket 3: no toolpath names it"},
            ]},
            {"kind":"hole","count":2,"text":"2 hole notes","detail":"Hole is deeper than the drill reaches",
             "targets":[skipped("holes:1"), {"feature":"holes:2","warningCode":"drill_too_short"}]},
            {"kind":"slot","count":1,"text":"Slot 1: no toolpath names it","targets":[skipped("slots:1")]},
            {"kind":"fillet","count":2,"text":"Fillet radius is below the smallest cutter","targets":[
                {"feature":"fillets:1","warningCode":"radius_below_cutter"},
                {"feature":"fillets:2","warningCode":"radius_below_cutter"},
            ]},
            {"kind":"operation","count":2,"text":"2 operation notes","targets":[
                {"op":"rough","text":"Rough: Feed models full-width engagement."},
                {"op":"rough","feature":"pockets:1","warningCode":"feature_skipped",
                 "text":"Rough: Pocket 1 is left uncut."},
            ]},
        ]),
        json!([]),
    ));
    let checks: Vec<_> = model.checks.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        checks,
        [
            "Pocket 2: the wall is thinner than the cutter can leave.",
            "Hole is deeper than the drill reaches.",
            "Fillet radius is below the smallest cutter (x2).",
        ]
    );
    let row: Vec<_> = model.setups[0].ops[0]
        .notes
        .iter()
        .map(|note| note.text.as_str())
        .collect();
    assert_eq!(row, ["Feed models full-width engagement."]);
}

#[test]
fn operation_rows_replace_only_covered_operation_summaries() {
    let mut input = json!({
        "job": {
            "rev":1,
            "readiness":{"notes":[{
                "kind":"operation", "text":"3 operation notes", "count":3,
                "targets":[
                    {"op":"rough","text":"3D roughing: Feed models full-width engagement."},
                    {"op":"drill","text":"Drill D5 mm: Clear the parallels."},
                    {"op":"drill","text":"Drill D5 mm: Full diameter ends 1.5 mm short."}
                ],
            }]},
            "setups":[{"id":"top","ops":[
                {"id":"rough", "name":"3D roughing", "status":"generated",
                 "calculationNotes":["Feed models full-width engagement."]},
                {"id":"drill", "name":"Drill D5 mm", "status":"generated",
                 "reason":"Clear the parallels.", "calculationNotes":null}
            ]}],
        },
        "post":{
            "rev":1,
            "checks":[
                {"status":"note","text":"2 operation notes. 3D roughing: Feed models full-width engagement. Drill D5 mm: Clear the parallels."},
                {"status":"note","text":"2 operation notes. 3D roughing: Feed models full-width engagement. Check the work offset."}
            ],
        },
        "generatedAt": "2026-11-27 09:30",
    });
    let model = report(input.clone());
    // Unlinked check lines are independent even if their text happens
    // to match an operation group.
    assert_eq!(model.checks.len(), 2);
    assert!(model.checks[1].text.contains("Check the work offset."));
    assert_eq!(
        model.setups[0].ops[0].notes[0].text,
        "Feed models full-width engagement."
    );
    assert_eq!(model.setups[0].ops[1].notes[0].text, "Clear the parallels.");
    assert_eq!(
        model.setups[0].ops[1].notes[1].text,
        "Full diameter ends 1.5 mm short."
    );

    input["job"]["setups"][0]["ops"][1]["enabled"] = false.into();
    let model = report(input);
    assert_eq!(model.checks.len(), 3);
}

#[test]
fn snapshot_only_uses_replay_codes_on_each_target() {
    let mut input = posted(
        json!([
            {"kind":"left","severity":"warning","text":"Residual","target":{"findingCode":"replay.excess","problem":1}},
            {"kind":"left","severity":"note","text":"Missing thread","target":{"findingCode":"replay.thread_not_cut","problem":2}}
        ]),
        json!([]),
    );
    input.as_object_mut().unwrap().remove("verify");
    let sheet = report(input);
    assert_eq!(sheet.checks.len(), 1);
    assert_eq!(sheet.checks[0].text, "Missing thread.");
}
