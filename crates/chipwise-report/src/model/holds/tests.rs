use chipwise_finding::{code, At, Class, Code, Finding, FindingEvidence, Frame, Severity};
use serde_json::{json, Value};

use crate::{build_model, HoldCause, SheetModel};

fn report(value: Value) -> SheetModel {
    build_model(&serde_json::from_value(value).unwrap())
}

fn evidence(finding: &Finding) -> Value {
    serde_json::to_value(FindingEvidence::from(finding)).unwrap()
}

/// A job of two setups at revision 3, blocked, with these readiness
/// blockers, this export and these verification rows, all current.
fn held(blockers: Value, export: Value, problems: Value) -> Value {
    json!({
        "job": {
            "rev": 3,
            "readiness": {"state":"blocked", "coverage":{}, "blockers":blockers},
            "fixtures": {"items":[
                {"id":"K1", "kind":"clamp", "name":"Front strap"},
                {"id":"K2", "kind":"clamp"},
            ]},
            "setups": [
                {"id":"top", "name":"Top", "ops":[{"id":"face","name":"Face"},{"id":"finish","name":"Finish"}]},
                {"id":"bottom", "name":"Bottom", "ops":[{"id":"face-2","name":"Face"}]},
            ],
        },
        "post": {"rev":3, "export":export, "checks":[]},
        "verify": {"rev":3, "current":true, "problems":problems},
        "generatedAt": "2026-12-12 09:00",
    })
}

/// The export as the server gives it: each entry in `heldBy`, its line in
/// `blockedReasons`, and each held file with its own setup's entries.
fn export(entries: &[Value]) -> Value {
    let files: Vec<_> = ["top", "bottom"]
        .into_iter()
        .filter_map(|setup| {
            let own: Vec<_> = entries
                .iter()
                .filter(|entry| entry["setup"]["id"] == setup)
                .cloned()
                .collect();
            let first = own.first()?.clone();
            Some(json!({"name":format!("{setup}.ngc"), "setup":setup, "heldBy":first, "holds":own}))
        })
        .collect();
    json!({
        "state":"blocked", "eligible":false,
        "blockedReasons": entries.iter().map(|entry| entry["text"].clone()).collect::<Vec<_>>(),
        "heldBy": entries,
        "held": files,
    })
}

fn fixture(setup: &str, name: &str, id: &str) -> Value {
    json!({"type":"blocker", "kind":"fixture",
        "text":format!("Setup {setup}: A fixture overlaps the stock"),
        "setup":{"id":setup, "name":name}, "target":{"setup":setup, "fixture":id}})
}

/// Holds worded alike about different fixtures and setups are each one
/// line, naming the setup and the fixture. The export's file lists, its
/// mirrored lines and the readiness blockers they repeat, reworded or not,
/// add none.
#[test]
fn each_hold_is_one_line_with_its_setup_and_fixture() {
    let entries = [
        fixture("top", "Top", "K1"),
        fixture("top", "Top", "K2"),
        fixture("bottom", "Bottom", "K1"),
    ];
    let sheet = report(held(
        json!([
            {"kind":"fixture", "text":"A fixture overlaps the stock", "target":{"setup":"top","fixture":"K1"}},
            {"kind":"fixture", "text":"Clamp K2 sits in the stock", "target":{"setup":"top","fixture":"K2"}},
            {"kind":"fixture", "text":"A fixture overlaps the stock", "target":{"setup":"bottom","fixture":"K1"}},
        ]),
        export(&entries),
        json!([]),
    ));
    assert_eq!(sheet.status.label, "NOT READY — DO NOT RUN");
    assert_eq!(
        sheet.status.sentences,
        [
            "A fixture overlaps the stock (setup 1, clamp K1 Front strap).",
            "A fixture overlaps the stock (setup 1, clamp K2).",
            "A fixture overlaps the stock (setup 2, clamp K1 Front strap).",
        ]
    );
    assert_eq!(sheet.holds.len(), 3);
    for (hold, (setup, fixture)) in
        sheet
            .holds
            .iter()
            .zip([("top", "K1"), ("top", "K2"), ("bottom", "K1")])
    {
        assert_eq!(hold.cause, HoldCause::Blocker);
        assert_eq!(hold.code, "fixture");
        assert_eq!(hold.setup.id, setup);
        assert_eq!(hold.target.fixture.as_deref(), Some(fixture));
    }
    let sheet = serde_json::to_value(&sheet).unwrap();
    assert_eq!(
        sheet["holds"][1],
        json!({"type":"blocker", "code":"fixture",
            "setup":{"id":"top", "name":"Top", "n":1}, "target":{"fixture":"K2"},
            "text":"A fixture overlaps the stock (setup 1, clamp K2)."})
    );
}

/// A finding holds once, however many projections repeat it and however
/// each words it: its verification row, the readiness blocker naming that
/// row, and the post's failed check carrying the post's refusal. Two
/// findings worded alike in different places stay two. A stock row that is
/// only a warning is not a hold, even worded as one.
#[test]
fn a_finding_is_one_hold_however_each_projection_words_it() {
    let gouge = |z| Finding {
        setup: Some("top".into()),
        op: Some("finish".into()),
        line: Some(12),
        at: Some(At {
            frame: Frame::Setup,
            xyz: [1.0, 2.0, z],
        }),
        ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
    };
    let (high, low) = (gouge(-1.0), gouge(-4.0));
    let words = high.text();
    assert_eq!(words, low.text());
    let excess = Finding {
        setup: Some("top".into()),
        op: Some("face".into()),
        fingerprint: Some("cells:9".into()),
        ..Finding::new(code::EXCESS, Class::Excess, Severity::Error)
    };
    let refusal = Finding {
        setup: Some("bottom".into()),
        ..Finding::new(
            Code::scoped("post", "unsupported_machine"),
            Class::Unsupported,
            Severity::Error,
        )
    };
    let found = |finding: &Finding, setup: &str, name: &str, line: String, target: Value| {
        json!({"type":"finding", "finding":evidence(finding), "text":format!("Setup {setup}: {line}"),
            "setup":{"id":setup, "name":name}, "target":target})
    };
    let place = |z| format!("{words} in Finish on line 12 at X 1.000, Y 2.000, Z {z} mm");
    let excess_line = format!("{} in Face", excess.text());
    let entries = [
        found(
            &high,
            "top",
            "Top",
            place("-1.000"),
            json!({"setup":"top", "op":"finish", "problem":2}),
        ),
        found(
            &low,
            "top",
            "Top",
            place("-4.000"),
            json!({"setup":"top", "op":"finish", "problem":1}),
        ),
        found(
            &excess,
            "top",
            "Top",
            excess_line.clone(),
            json!({"setup":"top", "op":"face", "problem":3}),
        ),
        found(
            &refusal,
            "bottom",
            "Bottom",
            refusal.text(),
            json!({"setup":"bottom"}),
        ),
    ];
    let row = |id: u32, finding: &Finding, kind: &str, severity: &str, op: &str, text: &str| {
        json!({"id":id, "kind":kind, "severity":severity, "setup":"top", "op":op,
            "finding":finding.id(), "code":finding.code, "text":text})
    };
    let other_stock = Finding {
        fingerprint: Some("cells:10".into()),
        severity: Severity::Warning,
        ..excess.clone()
    };
    let mut input = held(
        json!([{"kind":"gouge", "text":"The finish gouges the part", "target":{"problem":2}}]),
        export(&entries),
        json!([
            row(
                1,
                &low,
                "gouge",
                "error",
                "finish",
                "The finish cuts 3 mm into the part"
            ),
            row(
                2,
                &high,
                "gouge",
                "error",
                "finish",
                "The finish cuts into the part"
            ),
            row(
                3,
                &excess,
                "left",
                "error",
                "face",
                "Stock stands above the floor"
            ),
            row(4, &other_stock, "left", "warning", "face", &excess_line),
        ]),
    );
    input["post"]["checks"] = json!([{"id":"bottom-post", "status":"fail", "setup":"bottom",
        "text":"Setup bottom: the post cannot drive this machine", "finding":evidence(&refusal)}]);
    let sheet = report(input);
    assert_eq!(
        sheet.status.sentences,
        [
            format!("{} (setup 1, op 2).", place("-1.000")),
            format!("{} (setup 1, op 2).", place("-4.000")),
            format!("{excess_line} (setup 1, op 1)."),
            format!("{} (setup 2).", refusal.text().trim_end_matches('.')),
        ]
    );
    let ids: Vec<_> = sheet
        .holds
        .iter()
        .map(|hold| match &hold.cause {
            HoldCause::Finding { finding } => finding.id.clone(),
            HoldCause::Blocker => panic!("{hold:?}"),
        })
        .collect();
    assert_eq!(ids, [&high, &low, &excess, &refusal].map(Finding::id));
    assert_eq!(sheet.holds[3].code, "post.unsupported_machine");
    assert_eq!(sheet.holds[3].setup.n, Some(2));
    assert_eq!(sheet.holds[0].target.problem.as_deref(), Some("2"));
    // The warning row is stock left: not on the sheet at all.
    assert!(sheet
        .checks
        .iter()
        .all(|check| !check.text.contains(&excess_line)));
}

/// A post of another revision holds nothing on this sheet, and a replay of
/// another revision adds no line. The job's own blockers stay, each told
/// apart by where it is when they read the same.
#[test]
fn stale_holds_and_replays_say_nothing_of_this_revision() {
    let entries = [fixture("top", "Top", "K1"), fixture("top", "Top", "K2")];
    let mut input = held(
        json!([
            {"kind":"fixture", "text":"A fixture overlaps the stock", "target":{"setup":"top","fixture":"K1"}},
            {"kind":"fixture", "text":"A fixture overlaps the stock", "target":{"setup":"top","fixture":"K2"}},
        ]),
        export(&entries),
        json!([{"id":1, "kind":"gouge", "severity":"error", "setup":"top", "op":"finish",
            "text":"The finish cuts into the part"}]),
    );
    let blockers = [
        "A fixture overlaps the stock (setup 1, clamp K1 Front strap).",
        "A fixture overlaps the stock (setup 1, clamp K2).",
    ];
    input["post"]["rev"] = 2.into();
    input["verify"]["rev"] = 2.into();
    let sheet = report(input.clone());
    assert!(sheet.holds.is_empty());
    assert_eq!(sheet.status.label, "NOT READY — DO NOT RUN");
    assert_eq!(sheet.status.sentences, blockers);
    assert!(serde_json::to_value(&sheet).unwrap().get("holds").is_none());

    input["verify"]["rev"] = 3.into();
    input["verify"]["current"] = false.into();
    assert_eq!(report(input.clone()).status.sentences, blockers);

    // The current post's holds are read; the stale replay still adds none.
    input["post"]["rev"] = 3.into();
    let sheet = report(input);
    assert_eq!(sheet.holds.len(), 2);
    assert_eq!(sheet.status.sentences, blockers);
}

/// A line with no typed cause is kept as it reads: an export entry of a
/// type the sheet does not know, a reason the export gives besides its
/// holds, and a failed check that carries no finding. A readiness blocker
/// about a hold's toolpath, with no setup of its own, is that hold.
#[test]
fn lines_without_a_typed_cause_are_kept() {
    let collision = json!({"type":"blocker", "kind":"collision", "text":"Setup top: Face hits the vise",
        "setup":{"id":"top", "name":"Top"}, "target":{"setup":"top", "op":"face"}});
    let unknown =
        json!({"type":"limit", "text":"Spindle torque exceeded", "setup":{"id":"bottom"}});
    let mut export = export(&[collision, unknown]);
    export["blockedReasons"]
        .as_array_mut()
        .unwrap()
        .push("Review the workholding".into());
    let mut input = held(
        json!([{"kind":"collision", "text":"Face meets the vise jaw", "target":{"op":"face"}}]),
        export,
        json!([]),
    );
    input["post"]["checks"] = json!([{"id":"top-readback", "status":"fail", "setup":"top",
        "text":"The posted tool axis is 3.0° from the planned axis (line 40)"}]);
    let sheet = report(input);
    assert_eq!(
        sheet.status.sentences,
        [
            "Face hits the vise (setup 1, op 1).",
            "Spindle torque exceeded.",
            "Review the workholding.",
            "The posted tool axis is 3.0° from the planned axis (line 40).",
        ]
    );
    assert_eq!(sheet.holds.len(), 1);
    assert_eq!(sheet.holds[0].target.op.as_deref(), Some("face"));
}

/// Two passes can meet the same clamp at exactly the same point. Another
/// body can meet the holder at that station too. Only the repeated
/// projection of the first contact describes the same hold.
#[test]
fn coincident_contacts_keep_their_motion_and_body_on_the_sheet() {
    use chipwise_finding::{Body, Span, ToolPart};
    let row = |index, fixture: &str, line, time| {
        let finding = Finding {
            setup: Some("top".into()),
            op: Some("finish".into()),
            source: Some(Span { span: 3, index }),
            at: Some(At {
                frame: Frame::Part,
                xyz: [8., 4., -1.],
            }),
            tool_part: Some(ToolPart::Holder),
            body: Some(Body::Fixture(fixture.into())),
            line: Some(line),
            t: Some(time),
            ..Finding::new(code::TOOL_CONTACT, Class::Collision, Severity::Error)
        };
        json!({"type":"finding","finding":evidence(&finding),"text":"Holder touches clamp",
               "setup":{"id":"top","name":"Top"},"target":{"setup":"top","op":"finish"}})
    };
    let entries = [
        row(1, "K1", 10, 1.0),
        row(4, "K1", 15, 1.8),
        row(4, "K2", 15, 1.8),
        row(1, "K1", 25, 5.0),
    ];
    let sheet = report(held(json!([]), export(&entries), json!([])));
    let contacts: Vec<_> = sheet
        .holds
        .iter()
        .map(|hold| {
            let HoldCause::Finding { finding } = &hold.cause else {
                panic!("missing contact evidence")
            };
            let Body::Fixture(id) = finding.finding.body.as_ref().unwrap() else {
                panic!("missing fixture")
            };
            (finding.finding.source.unwrap().index, id.as_str())
        })
        .collect();
    assert_eq!(contacts, [(1, "K1"), (4, "K1"), (4, "K2")]);
}
