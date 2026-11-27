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

#[test]
fn left_verification_checks_display_each_region() {
    let corner = "Stock near open pocket centred at X 2, Y 3, Z -4 mm, about 2 by 1 mm with up to 0.2 mm of confirmed excess.";
    let bore = "Stock near blind bore centred at X 8, Y 5, Z -8 mm, about 3 by 3 mm with up to 0.4 mm of confirmed excess.";
    let model = report(json!({
        "job": {
            "readiness":{"notes":[
                {"kind":"left","text":corner,"count":1,"targets":[{"problem":1}]},
                {"kind":"left","text":bore,"count":1,"targets":[{"problem":2}]}
            ]},
        },
        "verify":{"problems":[
            {"id":1,"kind":"left","severity":"note","setup":"top","text":corner},
            {"id":2,"kind":"left","severity":"note","setup":"top","text":bore},
            {"id":3,"kind":"left","severity":"note","setup":"top","text":"A corner is left uncut",
             "accepted":true,"acceptanceNote":"Hand-finish"}
        ]},
        "generatedAt": "2026-11-27 09:30",
    }));
    assert_eq!(model.checks.len(), 3);
    assert_eq!(model.checks[0].tag, "Accepted");
    assert!(model.checks[0].text.contains("Hand-finish"));
    assert_eq!(model.checks[1].text, corner);
    assert_eq!(model.checks[2].text, bore);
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
    assert_eq!(model.checks.len(), 1);
    assert!(model.checks[0].text.contains("Check the work offset."));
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
