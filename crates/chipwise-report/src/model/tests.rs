use serde_json::{json, Value};

use super::*;

fn build(mut value: Value) -> SheetModel {
    value["generatedAt"] = "2026-11-27 14:02".into();
    build_model(&serde_json::from_value(value).unwrap())
}

#[test]
fn missing_timestamp_uses_the_local_minute() {
    let minute = || chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let before = minute();
    let sheet = build_model(&ReportInput::default());
    assert!(sheet.generated_at == before || sheet.generated_at == minute());
}

fn ready() -> Value {
    json!({
        "job": { "file": {"name":"work.step"}, "rev": 14, "readiness": {
            "state": "ready", "coverage": {}
        } },
        "post": { "rev": 14, "export": { "eligible": true } }
    })
}

#[test]
fn setup_sheet_preserves_typed_evidence_for_the_verified_revision() {
    use chipwise_finding::{At, Class, Finding, FindingEvidence, Frame, Severity, code};

    let evidence = FindingEvidence::from(&Finding {
        setup: Some("top".into()),
        line: Some(48),
        at: Some(At {
            frame: Frame::Part,
            xyz: [5., 10., 2.],
        }),
        observed: Some(0.2),
        limit: Some(0.05),
        resolution: Some(0.1),
        ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
    });
    let mut input = ready();
    input["verify"] = json!({
        "rev":14, "current":true,
        "problems":[{"kind":"gouge", "severity":"error", "findingEvidence":evidence}],
    });
    assert_eq!(build(input.clone()).findings, vec![evidence]);
    input["verify"]["current"] = json!(false);
    assert!(build(input.clone()).findings.is_empty());
    input["verify"]["current"] = json!(true);
    input["verify"]["rev"] = json!(13);
    assert!(build(input).findings.is_empty());
}

fn manifold() -> Value {
    json!({
        "job": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/manifold/job.json")).unwrap(),
        "tools": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/manifold/tools.json")).unwrap(),
    })
}

#[test]
fn real_operation_fields_fill_the_cutting_and_tool_rows() {
    let sheet = build(json!({"job":{"rev":1,"setups":[{"id":"top","ops":[{
        "id":"cut", "toolId":"endmill", "toolNumber":24, "toolDescription":"10 mm flat end mill",
        "params":{
            "stepdown":{"value":1.2}, "stepover":0.6, "leaveFloors":0.2,
            "leaveWalls":0.3, "strategy":"adaptive", "plunge":321, "stickout":29
        }
    }]}]}, "post":{"rev":1,"files":[{"name":"part.ngc","setup":"top"}],
        "sections":[{"op":"cut","setup":"top","toolNumbers":[24]}]}}));
    let row = &sheet.setups[0].ops[0];
    assert_eq!(row.ap.text, "1.2");
    assert_eq!(row.ae.text, "0.6");
    assert_eq!(
        row.hint,
        "adaptive, leaves 0.2 floor / 0.3 wall, plunge 321 mm/min"
    );
    assert_eq!(row.tool, "T24");
    assert_eq!(sheet.tools[0].description, "10 mm flat end mill");
    assert_eq!(sheet.tools[0].stickout, "29.0");
}

#[test]
fn explicit_z_aliases_work_in_params_readouts_and_on_the_operation() {
    for key in ["zMin", "zBottom", "bottomZ", "bottom", "depth"] {
        for op in [
            json!({"params":{key:{"value":-1.5}}}),
            json!({"readouts":{key:-1.5}}),
            json!({key:-1.5}),
        ] {
            let sheet = build(json!({"job":{"setups":[{"ops":[op]}]}}));
            assert_eq!(sheet.setups[0].ops[0].z.text, "−1.5", "{key}");
        }
    }
}

#[test]
fn hole_lengths_and_breakthrough_notes_follow_the_snapshot_operation() {
    for (kind, depth_is_length, checks_breakthrough) in [
        ("drill", true, true),
        ("drilling", false, true),
        ("peck", true, true),
        ("holes", true, true),
        ("tap", true, true),
        ("tapping", false, true),
        ("spot", true, false),
        ("bore", true, false),
        ("counterbore", true, false),
        ("threadMill", true, false),
        ("reaming", false, false),
        ("other", false, false),
    ] {
        let sheet = build(json!({"job":{"setups":[{
            "stockBounds":{"min":[0,0,-10],"max":[100,60,0]},
            "ops":[
                {"kind":kind,"params":{"depth":3}},
                {"kind":kind,"params":{"depth":-2}},
                {"kind":kind,"params":{"depth":3,"zBottom":-4}},
                {"kind":kind,"zMin":-11.125}
            ]
        }]}}));
        let rows = &sheet.setups[0].ops;
        assert_eq!(
            rows[0].z.text,
            if depth_is_length { MISSING } else { "3.0" },
            "{kind}"
        );
        assert_eq!(rows[1].z.text, "−2.0", "{kind}");
        assert_eq!(rows[2].z.text, "−4.0", "{kind}");
        assert_eq!(rows[3].z.text, "−11.1", "{kind}");
        assert_eq!(
            rows[3].notes.iter().find(|note| note.text.starts_with("Breakthrough"))
                .map(|note| note.text.as_str()),
            checks_breakthrough.then_some(
                "Breakthrough 1.125 mm below stock. Keep at least 1.2 mm of clearance beneath the stock at the hole exits."
            ),
            "{kind}"
        );
    }
}

#[test]
fn tool_kind_controls_long_reach_for_edge_tools() {
    for kind in ["chamfer", "deburr"] {
        let tool: Tool = serde_json::from_value(json!({"kind":kind,"dia":2})).unwrap();
        assert_eq!(long_reach_ratio(Some(&tool), Some(10.0)), Some(5.0));
    }
}

#[test]
fn feature_families_use_rectangular_pocket_geometry() {
    for kind in ["pocket", "slot"] {
        let feature: input::Feature = serde_json::from_value(json!({
            "kind":kind,"center":[2,3],"size":[4,5]
        }))
        .unwrap();
        let FeatureGeometry::Pocket { center, size } = feature_geometry(&feature).unwrap().geometry
        else {
            panic!("{kind} must use pocket geometry");
        };
        assert_eq!(center, [2.0, 3.0]);
        assert_eq!(size, [4.0, 5.0]);
    }
}

#[test]
fn cycle_parameter_displays_the_peck_word_and_g83() {
    for cycle in ["peck", "G83"] {
        let sheet = build(json!({"job":{"setups":[{"ops":[
            {"params":{"cycle":cycle,"peck":2}}
        ]}]}}));
        assert_eq!(sheet.setups[0].ops[0].hint, "peck Q2 (G83)");
    }
}

#[test]
fn grip_limit_notes_follow_the_profile_or_explicit_control() {
    let mut value = manifold();
    value["job"]["setups"][1]["ops"] = json!([
        {"kind":"contour","params":{"zBottom":-37.5}},
        {"kind":"profile","params":{"zBottom":-37.5}},
        {"kind":"profile","params":{"zBottom":-37.5,"toGripLimit":true}},
        {"kind":"contour","params":{"zBottom":-36}}
    ]);
    let sheet = build(value);
    let notes: Vec<_> = sheet.setups[1]
        .ops
        .iter()
        .flat_map(|row| {
            row.notes
                .iter()
                .map(move |note| (row.n, note.text.as_str()))
        })
        .filter(|(_, note)| note.contains("grip limit"))
        .collect();
    assert_eq!(
        notes,
        [
            (1, "cuts below the grip limit by 1.5 mm."),
            (3, "cuts below the grip limit by 1.5 mm."),
        ]
    );
}

#[test]
fn snapshot_classification_takes_precedence_over_legacy_kind() {
    let mut value = manifold();
    value["job"]["setups"][1]["ops"] = json!([
        {"kind":"renamed","depthIsLength":true,"params":{"depth":3}},
        {"depthIsLength":false,"kind":"drill","params":{"depth":3}},
        {"kind":"renamed","holeCycle":"tap","zMin":-43},
        {"kind":"tap","holeCycle":"none","zMin":-43},
        {"kind":"renamed","profilesContour":true,"zMin":-37.5},
        {"kind":"contour","profilesContour":false,"zMin":-37.5}
    ]);
    let sheet = build(value);
    let rows = &sheet.setups[1].ops;
    assert_eq!(rows[0].z.text, MISSING);
    assert_eq!(rows[1].z.text, "3.0");
    for (index, text, expected) in [
        (2, "Breakthrough", true),
        (3, "Breakthrough", false),
        (4, "cuts below the grip limit", true),
        (5, "cuts below the grip limit", false),
    ] {
        assert_eq!(
            rows[index]
                .notes
                .iter()
                .any(|note| note.text.starts_with(text)),
            expected,
        );
    }
}

#[test]
fn setup_sheet_shows_breakthrough_and_required_gap_from_posted_depth() {
    let mut value = ready();
    value["job"]["setups"] = json!([{
        "id":"top",
        "stockBounds":{"min":[0,0,-27],"max":[100,60,0]},
        "ops":[{"id":"drill","kind":"peck","status":"generated","zMin":-26}]
    }]);
    value["post"]["files"] = json!([{"name":"bracket.ngc","setup":"top"}]);
    value["post"]["sections"] = json!([
        {"op":"drill","setup":"top","file":"bracket.ngc","startLine":2,"endLine":2}
    ]);
    value["programs"] = json!({"bracket.ngc":"G90 G21\nG83 X32 Y17 Z-30.7039 R1 Q9 F100\nG80\n"});
    let sheet = build(value);
    let notes = &sheet.setups[0].ops[0].notes;
    assert!(notes.iter().any(|note| note.text.contains(
        "Breakthrough 3.704 mm below stock. Keep at least 3.8 mm of clearance beneath the stock at the hole exits."
    )), "{notes:?}");
}

#[test]
fn current_post_sections_supply_absolute_z_in_their_own_files() {
    let mut value = ready();
    value["job"]["setups"] = json!([
        {"id":"top","ops":[{"id":"rough","kind":"drill","name":"Drill coupon","params":{"depth":12,"clearance":99,"retract":{"value":98,"source":"override"}}}, {"id":"finish","params":{"zMin":-2}}]},
        {"id":"bottom","ops":[{"id":"rough"}]}
    ]);
    value["post"]["files"] = json!([
        {"name":"top.ngc","setup":"top"}, {"name":"bottom.ngc","setup":"bottom"}
    ]);
    value["post"]["sections"] = json!([
        {"op":"rough","setup":"top","file":"top.ngc","startLine":4,"endLine":13,
            "heights":{"safe_z_after_tool_change_mm":25.25,"clearance_z_mm":7,"retract_z_mm":3.1279}},
        {"op":"finish","setup":"top","file":"top.ngc","startLine":15,"endLine":15},
        {"op":"rough","setup":"bottom","startLine":2,"endLine":2}
    ]);
    value["programs"] = json!({
        "top.ngc": concat!(
            "G90 G0\n", "(OP 1: Drill coupon)\n", "T2 M6\n",
            "n40g00z25.250000000000004 (Z999) ; Z998\n", "X1 Y2\n", "Z7\n",
            "G43 H2\n", "G28 Z-100\n", "G53 G0 Z-200\n", "G90 G0 Z7\n",
            "G1 Z-1.5 F100\n", "Z-3.512345678\n", "Z3.1279\n", "(OP 2: Finish)\n", "Z-8\n"
        ),
        "bottom.ngc":"G90 G1 F100\nZ-6\n"
    });
    let sheet = build(value.clone());
    assert_eq!(sheet.setups[0].ops[0].z.text, "−3.512345678");
    assert!(crate::render_text(&sheet)
        .lines()
        .any(|line| line.contains("Drill coupon") && line.contains("-3.512345678")));
    assert_eq!(sheet.setups[0].ops[1].z.text, "−8.0");
    assert_eq!(sheet.setups[1].ops[0].z.text, "−6.0");
    let heights = sheet.setups[0].ops[0].heights;
    assert_eq!(heights.safe_z_after_tool_change_mm, Some(25.25));
    assert_eq!(heights.clearance_z_mm, Some(7.0));
    assert_eq!(heights.retract_z_mm, Some(3.1279));
    assert_eq!(heights.highest_rapid_z_mm, Some(25.250000000000004));
    assert_eq!(sheet.setups[0].approach_z_mm, Some(25.250000000000004));
    assert_eq!(sheet.setups[1].approach_z_mm, None);
    assert!(sheet.setups[0].ops[0].notes.iter().any(|note| {
        note.tag == "Override" && note.text.starts_with("planned retract set to 98")
    }));
    let html = crate::render_html(&sheet);
    let text = crate::render_text(&sheet);
    for expected in [
        "Safe Z after tool change 25.25 mm",
        "Highest clearance Z 7 mm",
        "Highest retract Z 3.1279 mm",
        "Highest rapid Z (program) 25.25 mm",
        "First positioning traverse after the tool change.",
    ] {
        assert!(html.contains(expected));
        assert!(text.contains(expected));
    }
    assert_eq!(sheet.setups[1].ops[0].heights.clearance_z_mm, None);
    value["post"]["rev"] = 13.into();
    let draft = build(value);
    assert_eq!(draft.setups[0].ops[0].z.text, MISSING);
    assert_eq!(draft.setups[0].ops[1].z.text, "−2.0");
    assert_eq!(draft.setups[0].ops[0].heights.clearance_z_mm, None);
}

#[test]
fn uses_only_posted_t_words_for_each_setup_and_displays_missing_program_reason() {
    let mut value = ready();
    value["job"]["setups"] = json!([
        {"id":"top","ops":[{"id":"rough","toolNumber":99}]},
        {"id":"bottom","ops":[{"id":"finish","toolNumber":8}]},
        {"id":"side","ops":[{"id":"drill","toolNumber":90}]},
    ]);
    value["post"]["files"] = json!([
        {"name":"top.ngc","setup":"top"}, {"name":"bottom.ngc","setup":"bottom"},
    ]);
    value["post"]["skippedSetups"] = json!({"side":"The side clamp blocks the drill"});
    value["post"]["setupTools"] = json!([
        {"setup":"side","assignments":[{"number":90,"lengthRegister":90,"changesTool":true}]},
    ]);
    value["post"]["sections"] = json!([
        {"setup":"top","op":"rough","toolNumbers":[7,99],"heights":{"safe_z_after_tool_change_mm":18}},
        {"setup":"bottom","op":"finish","toolNumbers":[8]},
    ]);
    value["programs"] = json!({
        "top.ngc":"(T99)\nN20t7m6 ; T90\nG90 G0 Z12\nG0 X1 Y2\nT7 M6\nG0 Z18\nG0 X3 Y4\nM30\n",
        "bottom.ngc":"T8 M6\nT12 M6\nM30\n",
    });
    let sheet = build(value);
    assert_eq!(sheet.setups[0].tools, BTreeSet::from([7]));
    assert_eq!(sheet.setups[0].approach_z_mm, Some(12.0));
    assert_eq!(sheet.setups[1].tools, BTreeSet::from([8, 12]));
    assert!(sheet.setups[2].tools.is_empty());
    assert_eq!(sheet.setups[0].ops[0].tool, "T7");
    assert_eq!(sheet.setups[2].ops[0].tool, MISSING);
    let listed: Vec<_> = sheet.tools.iter().map(|row| row.tool.as_str()).collect();
    assert_eq!(listed, ["T7", "T8", "T12"]);
    for rendered in [crate::render_html(&sheet), crate::render_text(&sheet)] {
        assert!(rendered.contains("Load T8 T12"));
        assert!(rendered.contains("Not posted: The side clamp blocks the drill."));
    }
}

/// A held sheet says what the program leaves out beside its hold, read from
/// the typed counts. Material left is not said, however many places keep
/// stock or whatever the snapshot's own lines say.
#[test]
fn blocked_sheet_shows_only_left_out_toolpaths_with_the_blocker() {
    let mut value = ready();
    value["job"]["readiness"] = json!({
        "state":"blocked", "blockers":["Fix the clamp"],
        "coverage":{"leftOut":0, "switchedOff":0, "materialLeft":3, "featuresWithoutCut":2},
        "blockedCoverage":["3 places with material left."],
        "notes":[{"kind":"left","count":1,"text":"Left material on one feature"}],
    });
    let sheet = build(value.clone());
    assert_eq!(sheet.status.label, "NOT READY — DO NOT RUN");
    assert_eq!(sheet.status.sentences, ["Fix the clamp."]);
    assert!(sheet.checks.is_empty());
    for rendered in [crate::render_html(&sheet), crate::render_text(&sheet)] {
        assert!(!rendered.contains("material"));
    }
    value["job"]["readiness"]["coverage"]["leftOut"] = 1.into();
    assert_eq!(
        build(value.clone()).status.sentences,
        ["Fix the clamp.", "1 toolpath not in the program."]
    );
    value["job"]["readiness"]["coverage"]["leftOut"] = 2.into();
    assert_eq!(
        build(value).status.sentences[1],
        "2 toolpaths not in the program."
    );
}

#[test]
fn blocked_sheet_shows_switched_off_count_with_the_blocker() {
    let mut value = ready();
    value["job"]["readiness"] = json!({
        "state":"blocked", "blockers":["Fix the clamp"],
        "coverage":{"switchedOff":6, "materialLeft":0},
        "notes":[
            {"kind":"switchedOff","count":4,"text":"Finish floor switched off"},
            {"kind":"switchedOff","count":2,"text":"Finish wall switched off"},
        ],
    });
    let sheet = build(value.clone());
    assert_eq!(sheet.status.label, "NOT READY — DO NOT RUN");
    assert_eq!(
        sheet.status.sentences,
        ["Fix the clamp.", "6 operations switched off."]
    );
    assert!(crate::render_html(&sheet).contains("6 operations switched off."));
    assert!(crate::render_text(&sheet).contains("6 operations switched off."));
    value["job"]["readiness"]["coverage"]["switchedOff"] = 1.into();
    assert_eq!(
        build(value).status.sentences[1],
        "1 operation switched off."
    );
}

#[test]
fn bracket_hole_bottoms_match_the_posted_cycle_words() {
    let sheet = build(json!({
        "job": {"file":{"name":"bracket.step"}, "rev":1, "setups":[{"id":"top", "ops":[
            {"id":"d42", "kind":"drill", "name":"Drill Ø4.2", "params":{"depth":12}},
            {"id":"d6", "kind":"drill", "name":"Drill Ø6", "zMin":-29.8},
            {"id":"d9", "kind":"peck", "name":"Drill Ø9", "params":{"depth":17}}
        ]}]},
        "post": {"rev":1, "files":[{"name":"bracket-setup1.ngc", "setup":"top"}], "sections":[
            {"op":"d42", "startLine":2, "endLine":3},
            {"op":"d6", "startLine":4, "endLine":5},
            {"op":"d9", "startLine":6, "endLine":9}
        ]},
        // Canned-cycle blocks from the goal-r1 bracket post.
        "programs":{"bracket-setup1.ngc":concat!(
            "G21 G90 G54\n",
            "G17 G98 G81 X100 Y22 Z-23 R-10.5262 G94 F1232.164837\n", "G80\n",
            "G17 G98 G81 X117 Y17 Z-29.8026 R-17.3115 G94 F862.515386\n", "G80\n",
            "G17 G98 G83 X32 Y17 Z-30.7039 R-4.7304 Q9 G94 F739.298902\n", "G80\n",
            "G17 G98 G83 X72 Y17 Z-30.7039 R-4.7304 Q9 G94 F739.298902\n", "G80\n"
        )}
    }));
    let setup = &sheet.setups[0];
    let bottoms: Vec<_> = setup.ops.iter().map(|op| op.z.text.as_str()).collect();
    assert_eq!(bottoms, ["−23.0", "−29.8026", "−30.7039"]);
    let deepest = setup
        .hold
        .iter()
        .find(|fact| fact.label == "Deepest cut")
        .unwrap();
    assert_eq!(deepest.value, "Z −30.7039 mm (op 3, peck)");
}

#[test]
fn peck_cycle_coupon_uses_posted_z_over_the_authored_bottom() {
    let value = json!({
        "job":{"rev":1, "setups":[{"id":"top", "ops":[
            {"id":"peck", "kind":"peck", "zMin":-9, "params":{"zBottom":{"value":-10,"source":"override"}}},
            {"id":"unposted", "kind":"peck", "params":{"zBottom":-50}},
            {"id":"draft", "kind":"peck", "params":{"depth":12}}
        ]}]},
        "post":{"rev":1, "files":[{"name":"coupon.ngc","setup":"top"}],
            "sections":[{"op":"peck","startLine":9,"endLine":15}]},
        "programs":{"coupon.ngc":include_str!("../../../../cam/gcode-fixtures/linuxcnc/peck-g98/program.ngc")}
    });
    let sheet = build(value.clone());
    let setup = &sheet.setups[0];
    assert_eq!(setup.ops[0].z.text, "−12.0");
    assert!(!setup.ops[0].z.overridden);
    let deepest = setup
        .hold
        .iter()
        .find(|fact| fact.label == "Deepest cut")
        .unwrap();
    assert_eq!(deepest.value, "Z −12.0 mm (op 1, peck)");
    assert_eq!(setup.ops[2].z.text, MISSING);

    let mut stale = value;
    stale["post"]["rev"] = 0.into();
    let draft = build(stale);
    assert_eq!(draft.setups[0].ops[0].z.text, "−10.0");
    assert!(draft.setups[0].ops[0].z.overridden);
}

#[test]
fn current_post_sections_supply_all_programmed_spindle_speeds() {
    let mut value = ready();
    value["job"]["setups"] = json!([{
        "id":"top", "ops":[{"id":"profile", "params":{"rpm":{"value":20818,"source":"override","valid":false}}}]
    }]);
    value["post"]["sections"] = json!([{
        "setup":"top", "op":"profile", "spindleSpeedsRpm":[8091.81, 7250., 8092.]
    }]);
    let sheet = build(value.clone());
    let row = &sheet.setups[0].ops[0];
    assert_eq!(row.rpm.text, "Varies");
    assert!(!row.rpm.overridden && !row.rpm.invalid);
    assert!(row
        .notes
        .iter()
        .any(|note| note.text == "Programmed spindle speeds 8092, 7250 rpm."));

    value["post"]["rev"] = 13.into();
    let draft = build(value);
    let rpm = &draft.setups[0].ops[0].rpm;
    assert_eq!(rpm.text, "20818");
    assert!(rpm.overridden && rpm.invalid);
}

// The feed is the programmed feed of the operation's cutting moves, as a
// profile that roughs at one feed and finishes at another posts them, and
// their range where the post lists only some. One with no cutting move,
// and a stale post, show the feed setting.
#[test]
fn current_post_sections_supply_the_programmed_cutting_feeds() {
    let mut value = ready();
    value["job"]["setups"] = json!([{"id":"top", "ops":[
        {"id":"profile", "params":{"feed":{"value":5000,"source":"calc"}}},
        {"id":"finish", "params":{"feed":{"value":5000,"source":"calc"}}},
        {"id":"adaptive", "params":{"feed":{"value":5000,"source":"calc"}}},
        {"id":"drill", "params":{"feed":{"value":300,"source":"calc"}}},
    ]}]);
    value["post"]["sections"] = json!([
        {"setup":"top", "op":"profile",
            "cutFeeds":{"listed":[5000., 3539.4], "more":false, "range":[3539.4, 5000.]}},
        {"setup":"top", "op":"finish",
            "cutFeeds":{"listed":[3539.], "more":false, "range":[3539., 3539.]}},
        {"setup":"top", "op":"adaptive",
            "cutFeeds":{"listed":[4000., 4100.], "more":true, "range":[1200.2, 5000.]}},
        {"setup":"top", "op":"drill", "cutFeeds":{"listed":[], "more":false, "range":null}},
    ]);
    let sheet = build(value.clone());
    let [profile, finish, adaptive, drill] = &sheet.setups[0].ops[..] else {
        panic!()
    };
    let detail = |row: &OpRow, text: &str| row.notes.iter().any(|note| note.text == text);
    assert_eq!(profile.feed.text, "Varies");
    assert!(detail(profile, "Programmed cutting feeds 5000, 3539 mm/min."));
    assert_eq!(finish.feed.text, "3539");
    assert_eq!(adaptive.feed.text, "Varies");
    assert!(detail(adaptive, "Programmed cutting feeds from 1200 to 5000 mm/min."));
    assert_eq!(drill.feed.text, "300");

    value["post"]["rev"] = 13.into();
    let draft = build(value);
    assert_eq!(draft.setups[0].ops[1].feed.text, "5000");
}

#[test]
fn current_post_sections_supply_each_operations_path_control() {
    let mut value = ready();
    value["job"]["setups"] = json!([{
        "id":"top", "ops":[{"id":"blended"}, {"id":"exact"}, {"id":"plain"}]
    }]);
    value["post"]["sections"] = json!([
        {"setup":"top", "op":"blended", "pathControl":{"mode":"G64","toleranceMm":0.005}},
        {"setup":"top", "op":"exact", "pathControl":{"mode":"G61"}},
        {"setup":"top", "op":"plain"}
    ]);
    let sheet = build(value);
    let path_control = |op: usize| -> Vec<&str> {
        sheet.setups[0].ops[op]
            .notes
            .iter()
            .map(|note| note.text.as_str())
            .filter(|text| text.contains("Path control"))
            .collect()
    };
    assert_eq!(path_control(0), ["Path control G64 P0.005 mm, Q0."]);
    assert_eq!(path_control(1), ["Path control G61."]);
    assert!(path_control(2).is_empty());
}

#[test]
fn posted_assignments_supply_tool_numbers_registers_and_change_time() {
    let mut value = ready();
    value["job"]["settings"]["machine"] = json!({"toolChangeSeconds":8.});
    value["job"]["setups"] = json!([{
        "id":"top", "time":75., "toolChangeTime":24.,
        "ops":[{"id":"multi", "time":75.}, {"id":"unused", "toolNumber":99}]
    }]);
    value["post"]["setupTools"] = json!([{"setup":"top","assignments":[
        {"number":16,"lengthRegister":16,"changesTool":true},
        {"number":36,"lengthRegister":37,"changesTool":true}
    ]}]);
    value["post"]["sections"] = json!([{"setup":"top","op":"multi","toolNumbers":[16,36]}]);
    let sheet = build(value);
    assert_eq!(
        sheet
            .tools
            .iter()
            .map(|tool| tool.tool.as_str())
            .collect::<Vec<_>>(),
        ["T16", "T36"]
    );
    assert_eq!(sheet.tools[1].note, "H37");
    assert_eq!(sheet.setups[0].ops[0].tool, "T16 T36");
    assert_eq!(sheet.total_changes, 2);
    assert_eq!(sheet.total_time, time(51. + 2. * 8.));
}

#[test]
fn missing_stock_and_vise_dimensions_do_not_produce_incomplete_instructions() {
    let sheet = build(json!({"job":{
        "file":{"name":"test.step","size":[20,20,40]},
        "settings":{"wcs":"G54","origin":{"reference":"part","z":"partTop"}},
        "setups":[{"side":"top","fixture":"vise"},{"side":"bottom","fixture":"vise"}]
    }}));
    for setup in &sheet.setups {
        let vise = setup.hold.iter().find(|fact| fact.label == "Vise").unwrap();
        assert_eq!(
            vise.value,
            "Vise (grip depth and jaw width not set in the job)"
        );
        for fact in &setup.hold {
            assert!(!fact.value.contains("proud"));
            assert!(!fact.detail.contains("Stock top is"));
        }
        for step in &setup.steps {
            assert!(!step.contains("Final thickness"));
            assert!(!step.contains("Stock top is"));
            assert!(!step.contains("jaw tops"));
            assert!(!step.contains(MISSING));
        }
    }
}

#[test]
fn status_gates_on_readiness_post_and_verification() {
    let mut value = ready();
    assert_eq!(build(value.clone()).status.label, "READY TO RUN");
    // Warnings standing, even doubts with nothing unfinished, never read a
    // plain ready.
    let mut warned = ready();
    warned["job"]["readiness"]["warnings"] = json!(2);
    let status = build(warned.clone()).status;
    assert_eq!(status.label, "READY WITH 2 WARNINGS");
    assert_eq!(status.class, "partial");
    warned["job"]["readiness"]["warnings"] = json!(1);
    assert_eq!(build(warned).status.label, "READY WITH 1 WARNING");
    value["verify"] = json!({"rev":14, "current":true, "summary":"No collisions."});
    assert_eq!(build(value.clone()).status.sentences[0], "No collisions.");
    value["verify"]["current"] = false.into();
    assert_eq!(build(value.clone()).status.class, "bad");
    value["verify"] = json!({"rev":13, "current":true});
    assert_eq!(build(value.clone()).status.class, "bad");
    value["verify"] = Value::Null;
    value["job"]["readiness"]["state"] = "".into();
    assert_eq!(build(value.clone()).status.class, "bad");
    value["job"]["readiness"]["state"] = "ready".into();
    value["job"]["readiness"]["coverage"] = Value::Null;
    assert_eq!(
        build(value.clone()).status.sentences,
        ["The job has no machining coverage for this revision."]
    );
    value["job"]["readiness"]["coverage"] = json!({});
    value["post"]["rev"] = 15.into();
    assert_eq!(build(value.clone()).status.class, "bad");
    value["post"]["rev"] = 13.into();
    assert_eq!(build(value.clone()).status.class, "draft");
    value["post"] = Value::Null;
    assert!(build(value.clone()).footer.contains("NOT POSTED"));
    value["job"]["readiness"] = json!({"state":"blocked","blockers":[{"text":"Fix the feed"}]});
    let model = build(value);
    assert_eq!(model.status.class, "bad");
    assert_eq!(model.status.sentences, ["Fix the feed."]);
}

#[test]
fn pending_snapshots_keep_the_sheet_in_draft_even_with_a_same_revision_post() {
    let mut value = ready();
    value["job"]["readiness"] = json!({
        "state":"checking", "coverage":{"switchedOff":1}
    });
    value["job"]["setups"] = json!([{"id":"top"}]);
    value["verify"] = json!({"rev":14,"current":true});
    value["post"]["files"] = json!([{"setup":"top","name":"work.ngc","program":"O14"}]);
    value["post"]["export"]["state"] = "ready".into();
    for (planning, plan_revision, reason) in [
        (true, Value::Null, "Planning is still pending."),
        (false, json!(14), "Verification is still pending."),
    ] {
        value["job"]["planning"] = planning.into();
        value["job"]["planRevision"] = plan_revision;
        value["job"]["verification"] = json!({"current":false});
        let model = build(value.clone());
        assert_eq!(model.status.label, "DRAFT — NOT POSTED");
        assert_eq!(model.status.sentences, [reason]);
        assert!(!model.status.runs());
        assert_ne!(model.setups[0].file, "work.ngc");
    }

    value["job"]["verification"]["current"] = true.into();
    assert_eq!(
        build(value.clone()).status.sentences,
        ["Verification is still pending."]
    );
    value["job"]["readiness"]["state"] = "incomplete".into();
    value["post"]["export"]["state"] = "checking".into();
    let model = build(value.clone());
    assert_eq!(model.status.label, "DRAFT — NOT POSTED");
    assert_eq!(model.status.sentences, ["Verification is still pending."]);
    assert_ne!(model.setups[0].file, "work.ngc");

    value["post"]["export"]["state"] = "incomplete".into();
    assert_eq!(build(value).status.label, "POSTED — PART INCOMPLETE");
}

#[test]
fn known_blockers_take_precedence_over_pending_checks() {
    let mut value = ready();
    value["job"]["verification"] = json!({"current":false});
    value["job"]["readiness"] = json!({
        "state":"blocked", "blockers":[{"text":"Fix the feed"}], "coverage":{}
    });
    for planning in [true, false] {
        value["job"]["planning"] = planning.into();
        let model = build(value.clone());
        assert_eq!(model.status.label, "NOT READY — DO NOT RUN");
        assert_eq!(model.status.sentences, ["Fix the feed."]);
    }
}

#[test]
fn failed_planning_or_verification_keeps_the_sheet_blocked() {
    let mut value = ready();
    value["post"]["export"]["state"] = "ready".into();
    value["job"]["planning"] = false.into();
    value["job"]["readiness"] = json!({
        "state":"blocked", "coverage":{}, "blockers":["Check failed"]
    });
    for (plan_revision, verification) in [
        (Value::Null, json!({"current":false})),
        (json!(14), json!({"current":false,"error":"Check failed"})),
    ] {
        value["job"]["planRevision"] = plan_revision;
        value["job"]["verification"] = verification;
        let model = build(value.clone());
        assert_eq!(model.status.label, "NOT READY — DO NOT RUN");
        assert_eq!(model.status.sentences, ["Check failed."]);
    }
}

#[test]
fn status_lists_failed_checks_ineligible_export_and_error_problems() {
    let mut value = ready();
    value["post"]["export"] = json!({"eligible": false, "blockedReasons":["Export blocked"]});
    value["post"]["checks"] = json!([{"status":"fail", "text":"Limit failed"}]);
    value["verify"] = json!({"rev":14, "current":true, "problems":[
        {"kind":"collision","severity":"error","with":"C1"}
    ]});
    let model = build(value.clone());
    assert_eq!(model.status.class, "bad");
    assert_eq!(
        model.status.sentences,
        ["Export blocked.", "Limit failed.", "Collision with C1."]
    );
    value["verify"]["problems"][0]["accepted"] = true.into();
    value["post"]["checks"] = json!([{"status":"pass","text":"Within limits"}]);
    value["post"]["export"] = json!({"eligible":true});
    value["job"]["readiness"]["notes"] = json!(["Long reach"]);
    // Stock left is neither listed nor counted among the notes.
    value["verify"]["problems"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"left", "severity":"note"}));
    let model = build(value);
    assert_eq!(model.status.class, "ok");
    assert_eq!(
        model.checks.iter().map(|c| c.tag).collect::<Vec<_>>(),
        ["Pass", "Note", "Accepted"]
    );
    assert!(model.status.sentences[1].contains("1 note and 1 accepted item"));
}

/// What the program leaves undone is read from the typed counts: only a
/// toolpath switched off or not in the program. Stock left, a vise stop and
/// a feature without its own cut are never named.
#[test]
fn current_post_state_and_unfinished_counts_determine_the_sheet_status() {
    let mut value = ready();
    value["post"]["export"]["state"] = "ready".into();
    value["job"]["readiness"]["notes"] = json!([{"kind":"left","text":"Material left","count":99}]);
    let model = build(value.clone());
    assert_eq!(model.status.label, "READY TO RUN");
    assert!(model.checks.is_empty());
    value["post"]["export"]["state"] = "incomplete".into();
    value["job"]["readiness"]["coverage"] = json!({
        "leftOut":1, "switchedOff":2, "materialLeft":1, "viseStopped":1, "featuresWithoutCut":1
    });
    let model = build(value.clone());
    assert_eq!(model.status.label, "POSTED — PART INCOMPLETE");
    assert_eq!(
        model.status.sentences[0],
        "The program leaves part of the job undone: 1 toolpath not in the program, 2 operations switched off. Current posted program is eligible for export."
    );
    assert!(model.footer.contains("PART INCOMPLETE"));
    assert!(model.status.runs(), "the program itself can run");
    // A state the counts do not explain stays as reported, without naming
    // the stock the snapshot counts.
    value["job"]["readiness"]["coverage"] = json!({"materialLeft":64, "featuresWithoutCut":3});
    let model = build(value.clone());
    assert_eq!(model.status.label, "POSTED — PART INCOMPLETE");
    assert_eq!(
        model.status.sentences[0],
        "The program leaves part of the job undone. Current posted program is eligible for export."
    );
    // A confirmed override can make the NC file downloadable while blocked.
    value["post"]["export"]["state"] = "blocked".into();
    assert_eq!(build(value).status.class, "bad");
}

#[test]
fn invalid_override_is_a_blocker_and_has_calculation_when_valid() {
    let mut value = ready();
    value["job"]["setups"] = json!([{"ops":[{"name":"Face","params":{
        "feed": {"value": 1800, "source":"override", "calc":1600, "valid":false,"message":"Too fast"},
        "rpm": "6500"
    }}]}]);
    let model = build(value.clone());
    let op = &model.setups[0].ops[0];
    assert_eq!(model.status.class, "bad");
    assert_eq!(op.feed.text, "1800");
    assert_eq!(op.rpm.text, "6500");
    assert_eq!(op.notes[0].tag, "Invalid");
    assert!(op.notes[0].text.contains("Too fast"));
    value["job"]["setups"][0]["ops"][0]["params"]["feed"]["valid"] = true.into();
    let model = build(value);
    assert_eq!(model.status.class, "ok");
    assert!(model.setups[0].ops[0].notes[0]
        .text
        .contains("calculated 1600"));
}

#[test]
fn times_count_first_load_switches_and_each_setup() {
    let model = build(json!({"job": {"setups":[
        {"time":1, "ops":[{"toolId":"T1","time":20}, {"toolId":1,"time":10},
            {"toolId":"T3","time":3}, {"toolId":"T1","time":3},
            {"toolId":"T99","time":999,"enabled":false}]},
        {"ops":[{"toolId":"T1","time":3600}]}
    ]}}));
    assert_eq!(model.setups[0].changes, 3);
    assert_eq!(model.setups[0].time, "1:00");
    assert_eq!(model.setups[1].changes, 1);
    assert_eq!(model.setups[1].time, "1:00:08");
    assert_eq!(model.total_time, "1:01:08");
    assert_eq!(model.total_changes, 4);
    assert_eq!(model.total_ops, 5);
    assert!(model.facts[6].detail.contains("4 tool changes × 8 s"));
}

#[test]
fn origin_words_include_positive_stock_top_and_custom_reference() {
    let piece = stock_piece(
        &serde_json::from_value(json!({"mode":"offset","sides":2,"top":2})).unwrap(),
        Some([100.0, 70.0, 40.0]),
    );
    let origin = serde_json::from_value(json!({"x":"min","y":"min","z":"stockTop"})).unwrap();
    let words = origin_words(&origin, piece, false, false, false);
    assert_eq!(words.x, "left face of stock");
    assert_eq!(words.y, "front face of stock");
    assert_eq!(words.short, "stock front-left, Z0 stock top");
    assert_eq!(words.zero, [Some(-2.0), Some(-2.0), Some(42.0)]);

    let origin =
        serde_json::from_value(json!({"reference":"part","x":"center","y":"max","z":"partTop"}))
            .unwrap();
    let words = origin_words(&origin, piece, true, false, false);
    assert_eq!(words.x, "centre (finished)");
    assert_eq!(words.y, "back face (finished)");
    assert_eq!(words.stock_top, "Stock top is Z +2.0 mm.");

    let origin = serde_json::from_value(json!({"reference":"part","custom":[3,4,-1]})).unwrap();
    let words = origin_words(&origin, piece, false, false, false);
    assert_eq!(words.short, "X+3.0 Y+4.0 Z−1.0 from part");
    assert_eq!(words.zero, [Some(3.0), Some(4.0), Some(-1.0)]);
}

#[test]
fn flip_steps_cover_both_vise_axes_and_side_faces() {
    for (axis, instruction) in [
        ("X", "left end stays left, back edge comes to the front"),
        ("Y", "front stays front, left end goes right"),
    ] {
        let model = build(json!({"job": {
            "file":{"size":[100,70,40]},
            "settings":{"origin":{"x":"min","y":"min","z":"stockTop"}},
            "fixtures":{"vise":{"axis":axis,"jawWidth":150,"gripDepth":6}},
            "setups":[{"side":"top"}, {"side":"bottom","remainingStock":[0,0,2]}]
        }}));
        let setup = &model.setups[1];
        assert_eq!(setup.steps_title, "Flip from setup 1");
        assert_eq!(setup.side, format!("Bottom (flip about {axis})"));
        assert!(setup.steps.join(" ").contains(instruction));
        assert!(setup
            .steps
            .join(" ")
            .contains("Z0 is 36.0 mm above the jaw tops. Final thickness 40.0 mm."));
        assert!(setup.holding.contains("soft jaws"));
    }
    let model = build(json!({"job":{"setups":[{"side":"top"},{"side":"right"},{"side":"right"}]}}));
    assert!(model.setups[1].steps.join(" ").contains(
        "finished top face goes toward the left. Rotate 90° about Y to bring the right face up."
    ));
    assert_eq!(model.setups[2].steps_title, "Re-fixture from setup 2");
    assert!(!model.setups[2].steps.join(" ").contains("Rotate"));
}

#[test]
fn tools_take_per_op_maximum_and_ignore_disabled_ops() {
    let model = build(json!({
        "tools":[{"number":2,"kind":"flat","dia":5,"stickout":40},{"number":10,"dia":8,"stickout":30}],
        "job":{"rev":1,"setups":[{"id":"top","ops":[
            {"id":"op1","n":4,"toolId":"T10","params":{"stickout":{"value":20}}},
            {"id":"op2","n":6,"toolId":"T2","params":{"stickout":24},"readouts":{"feedReductionPct":20}},
            {"id":"op3","n":7,"toolId":"T99","enabled":false,"status":"noTool","params":{"feed":{"value":-1,"valid":false}}}
        ]},{"id":"bottom","ops":[{"id":"op4","toolId":2},{"id":"op5","toolId":"T10","params":{"stickout":23}}]}]},
        "post":{"rev":1,"files":[{"name":"top.ngc","setup":"top"},{"name":"bottom.ngc","setup":"bottom"}],
            "sections":[{"op":"op1","toolNumbers":[10]},{"op":"op2","toolNumbers":[2]},
                {"op":"op4","toolNumbers":[2]},{"op":"op5","toolNumbers":[10]}]},
    }));
    assert_eq!(model.tools.len(), 2);
    let t2 = &model.tools[0];
    assert_eq!(t2.tool, "T2");
    assert_eq!(t2.stickout, "40.0");
    assert_eq!(t2.used_in, "1: 6 · 2: 1");
    assert_eq!(t2.note, "Long reach, L/D 8.0. Feeds reduced 20 %.");
    assert_eq!(model.tools[1].stickout, "23.0");
    assert!(model.tools[1].note.is_empty());
    assert_eq!(model.setups[0].disabled, ["7 —"]);
}

#[test]
fn long_reach_notes_apply_only_to_milling_tools() {
    let mut value = manifold();
    value["job"]["setups"][1]["ops"][4]["readouts"]["feedReductionPct"] = 20.into();
    value["post"] =
        serde_json::from_str(include_str!("../../tests/fixtures/manifold/post.json")).unwrap();
    value["programs"] = json!({"manifold_setup1.ngc":"T2 M6\n", "manifold_setup2.ngc":"T7 M6\n"});
    let model = build(value);
    let flagged_tools: Vec<_> = model
        .tools
        .iter()
        .filter(|tool| !tool.note.is_empty())
        .map(|tool| tool.tool.as_str())
        .collect();
    assert_eq!(flagged_tools, ["T2"]);
    let drill = &model.setups[1].ops[4];
    assert_eq!(drill.tool, "T7");
    assert_eq!(drill.notes[0].text, "feeds reduced 20 %.");
}

#[test]
fn each_manifold_setup_shows_the_current_stock_grip_limit() {
    let mut value = manifold();
    let model = build(value.clone());
    assert!(model.setups[0]
        .front_svg
        .contains("lowest side cut Z −38.0 (grip limit)"));
    assert!(model.setups[1]
        .front_svg
        .contains("lowest side cut Z −36.0 (grip limit)"));

    value["job"]["setups"][1]["origin"]["z"] = "partTop".into();
    assert!(build(value.clone()).setups[1]
        .front_svg
        .contains("lowest side cut Z −34.0 (grip limit)"));

    value["job"]["setups"][1]["fixtures"]["vise"] = Value::Null;
    assert!(!build(value).setups[1].front_svg.contains("grip limit"));
}

#[test]
fn only_side_cuts_below_the_grip_limit_get_a_note() {
    let mut value = manifold();
    let setup = &mut value["job"]["setups"][1];
    setup["ops"][2]["params"]["zBottom"] = (-37.5).into();
    let model = build(value);
    let notes: Vec<_> = model.setups[1]
        .ops
        .iter()
        .flat_map(|op| op.notes.iter().map(move |note| (op.n, note)))
        .filter(|(_, note)| note.text.contains("grip limit"))
        .map(|(op, note)| (op, note.tag, note.text.as_str()))
        .collect();
    assert_eq!(notes, [(3, "Note", "cuts below the grip limit by 1.5 mm.")]);
}

#[test]
fn deepest_cut_uses_enabled_minimum_and_posts_only_current_lines() {
    let mut value = ready();
    value["job"]["fixtures"] = json!({"vise":{"axis":"X","jawWidth":150,"gripDepth":6}});
    value["job"]["setups"] = json!([{"ops":[
        {"id":"face","name":"Facing","params":{"zBottom":-2,"clearance":26,"retract":3}},
        {"id":"drill","n":7,"kind":"drill","params":{"zBottom":{"value":-41.2},"through":true,"parallelsClearX":[60,75]}},
        {"id":"stopped","enabled":false,"params":{"zBottom":-100}}
    ]}]);
    value["post"]["files"] = json!([{"name":"custom.ngc","bytes":123,"lines":99}]);
    value["post"]["sections"] = json!([{"op":"drill","startLine":30,"endLine":40}]);
    let model = build(value.clone());
    let setup = &model.setups[0];
    assert_eq!(setup.ops[1].lines, "30–40");
    assert_eq!(setup.bytes, "123");
    let deepest = setup
        .hold
        .iter()
        .find(|fact| fact.label == "Deepest cut")
        .unwrap();
    assert!(deepest.value.contains("Z −41.2 mm (op 7, drill)"));
    assert!(deepest.value.contains("X 60–75 mm"));
    value["post"]["rev"] = 13.into();
    value["job"]["settings"]["post"] = "linuxcnc".into();
    let model = build(value);
    let setup = &model.setups[0];
    assert_eq!(setup.file, "work_setup1.ngc");
    assert_eq!(setup.bytes, MISSING);
    assert_eq!(setup.ops[1].lines, MISSING);
}

#[test]
fn single_program_is_shared_and_op_hints_are_derived() {
    let mut value = ready();
    value["job"]["settings"]["post"] =
        json!({"id":"linuxcnc","split":"single","programNumber":"O1234"});
    value["job"]["setups"] = json!([{"ops":[{"params":{
        "pattern":"zigzag","angle":45,"linking":"stay down","direction":"climb","ra":1.6,
        "engagementPct":10,"cycle":"peck","peck":2,"toGripLimit":true,
        "tabs":{"count":4,"width":3,"height":1}
    }}]}, {}]);
    value["post"]["files"] = json!([{"name":"combined.ngc", "lines":40}]);
    let model = build(value);
    assert_eq!(model.programs, "O1234");
    assert_eq!(model.setups[1].file, "combined.ngc");
    assert_eq!(
        model.setups[0].ops[0].hint,
        "zigzag 45°, stay down, climb, 10 % engagement, Ra 1.6 µm, peck Q2 (G83), to grip limit, 4 tabs 3.0 × 1.0 mm"
    );
}

#[test]
fn not_ready_fixture_keeps_unlinked_failed_checks_and_explicit_reasons() {
    let model = build(json!({
        "job": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/not-ready/job.json")).unwrap(),
        "post": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/not-ready/post.json")).unwrap(),
        "verify": serde_json::from_str::<Value>(include_str!("../../tests/fixtures/not-ready/verify.json")).unwrap(),
    }));
    assert_eq!(model.status.class, "bad");
    // The export's reason has no typed source, so it is kept as it reads:
    // its words are never parsed for the issues they may name.
    assert_eq!(
        model.status.sentences,
        [
            "Setup 1, op 1: invalid feed. Maximum permitted feed is 1120 mm/min.",
            "Setup 1, op 2 (Counterbore Ø12 × 2): No counterbore tool in the selected carousel.",
            "Fix the invalid feed, missing tool and clamp collision.",
            "The retract move at op 1 hits clamp C2.",
            "The commanded feed is outside the machine limits.",
            "Collision involving holder and C2 at line 48 at X 38.0 Y 36.0 Z −1.0 (setup 1, op 1).",
        ]
    );
    assert_eq!(model.status.more, None);
    assert!(model.holds.is_empty());
}

/// A readiness blocker and the verification row it names are one line.
/// Rows are told apart by their own identity, not by their operation and
/// kind: a row with none is its own line. Lines with no typed cause are one
/// when they read the same.
#[test]
fn distinct_blockers_use_typed_causes_and_normalized_fallback_text() {
    let mut value = ready();
    value["job"]["setups"] = json!([
        {"id":"top", "ops":[{"id":"op-1"}]},
        {"id":"bottom", "ops":[{"id":"op-1"}]}
    ]);
    value["job"]["readiness"] = json!({
        "state":"blocked",
        "blockers":[
            "Check material",
            {"kind":"collision","text":"A clamp was hit", "target":{"problem":10}},
            {"kind":"collision","text":"Another clamp was hit", "target":{"problem":11}},
        ]
    });
    value["post"]["export"] = json!({"eligible":false,"blockedReasons":["  CHECK   material!  "]});
    value["verify"] = json!({"rev":14,"current":true,"problems":[
        {"id":10,"kind":"collision","severity":"error","setup":"top","op":"op-1",
         "text":"Holder hit C1."},
        {"kind":"collision","severity":"error","setup":"top","op":"op-1",
         "text":"Holder collided with C1.","line":48,"xyz":[38,36,-1]},
        {"id":11,"kind":"collision","severity":"error","setup":"bottom","op":"op-1",
         "text":"Holder hit C1."}
    ]});
    let model = build(value);
    assert_eq!(
        model.status.sentences,
        [
            "Check material.",
            "Holder hit C1 (setup 1, op 1).",
            "Holder hit C1 (setup 2, op 1).",
            "Holder collided with C1 at line 48 at X 38.0 Y 36.0 Z −1.0 (setup 1, op 1).",
        ]
    );
}

#[test]
fn not_ready_banner_lists_six_issues_and_preserves_overflow_in_checks() {
    let mut value = ready();
    value["job"]["readiness"] = json!({
        "state": "blocked",
        "blockers": (1..=8).map(|i| format!("Problem {i}")).collect::<Vec<_>>(),
    });
    let model = build(value);
    assert_eq!(model.status.sentences.len(), 6);
    assert_eq!(model.status.more, Some(2));
    assert_eq!(
        model
            .checks
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["Problem 7.", "Problem 8."]
    );
    assert!(crate::render_html(&model).contains("<span>+2 more: see Checks and notes</span>"));
    assert!(crate::render_text(&model).contains("\n  +2 more: see Checks and notes\n"));
}

#[test]
fn operation_status_becomes_a_note_or_a_failure_with_its_reason() {
    for (status, reason, tag, text) in [
        (
            "skipped",
            "No material remaining.",
            "Note",
            "Skipped: No material remaining.",
        ),
        ("skipped", "", "Note", "Skipped."),
        (
            "refused",
            "The tool cannot fit the bore.",
            "Fail",
            "Operation refused: The tool cannot fit the bore.",
        ),
        ("blocked", "", "Fail", "Operation blocked."),
        (
            "generated",
            "Check the stickout.",
            "Note",
            "Check the stickout.",
        ),
    ] {
        let sheet = build(json!({"job":{"setups":[{"ops":[{"status":status,"reason":reason}]}]}}));
        let notes = &sheet.setups[0].ops[0].notes;
        assert_eq!(notes.len(), 1, "{status}: {} notes", notes.len());
        assert_eq!(
            (notes[0].tag, notes[0].text.as_str()),
            (tag, text),
            "{status}"
        );
    }
    let sheet = build(json!({"job":{"setups":[{"ops":[{"status":"generated"}]}]}}));
    assert!(sheet.setups[0].ops[0].notes.is_empty());
}

// Lead settings read in plain words, a start picked on an edge says which
// edge and where, and the detail line states the lead a toolpath enters on
// whether it was set or left at its default.
#[test]
fn lead_settings_read_in_plain_words_and_the_detail_states_the_lead() {
    let sheet = build(json!({"job":{"setups":[{"ops":[
        {"params":{"leadInRadius":{"value":2.0,"source":"calc"}}},
        {"params":{
            "leadInRadius":{"value":0,"source":"override","calc":2.0},
            "leadInLine":{"value":3,"source":"override"},
            "profileStart":{"value":{"edge":"edge-4","at":0.92},"source":"override"},
        }},
        {"params":{
            "leadInRadius":{"value":4,"source":"override","calc":2.0},
            "leadInLine":{"value":1.5,"source":"override"},
            "leadOutRadius":{"value":7.0,"source":"calc"},
        }},
        {"params":{
            "leadInRadius":{"value":1.25,"source":"calc"},
            "leadInVertical":{"value":0.5,"source":"override"},
            "leadOutDifferent":{"value":true,"source":"override"},
            "leadOutRadius":{"value":1.0,"source":"calc"},
            "leadOutLine":{"value":2.0,"source":"override"},
            "leadOutVertical":{"value":0.25,"source":"override"},
        }},
        {"params":{
            "leadInRadius":{"value":0,"source":"override"},
            "leadInVertical":{"value":0.5,"source":"override"},
        }},
        {"params":{
            "leadInRadius":{"value":3,"source":"override"},
            "leadInSweep":{"value":45,"source":"override"},
            "leadInLine":{"value":2,"source":"override"},
            "leadInPerpendicular":{"value":true,"source":"override"},
            "leadOutDifferent":{"value":true,"source":"override"},
            "leadOutRadius":{"value":0,"source":"override"},
            "leadOutSweep":{"value":30,"source":"override"},
            "leadOutLine":{"value":1,"source":"override"},
            "leadOutPerpendicular":{"value":true,"source":"override"},
            "leadOverlap":{"value":0.5,"source":"override"},
        }},
        {"params":{
            "leadInRadius":{"value":1.5,"source":"calc"},
            "leadInSweep":{"value":90,"source":"default"},
            "leadInPerpendicular":{"value":false,"source":"default"},
            "leadOverlap":{"value":0,"source":"default"},
        }},
    ]}]}}));
    let ops = &sheet.setups[0].ops;
    assert_eq!(ops[0].hint, "lead-in arc 2.0 mm");
    assert!(ops[0].notes.iter().all(|note| note.tag != "Override"));
    assert_eq!(ops[1].hint, "lead-in line 3.0 mm");
    assert_eq!(ops[2].hint, "lead-in arc 4.0 mm with a 1.5 mm line");
    assert_eq!(
        ops[3].hint,
        "lead-in arc 1.25 mm, vertical lead-in arc 0.5 mm, lead-out arc 1.0 mm with a 2.0 mm line, vertical lead-out arc 0.25 mm"
    );
    assert_eq!(ops[4].hint, "");
    // A sweep other than a quarter, a perpendicular line and an overlap are
    // stated; a lead out with no arc has no sweep to state.
    assert_eq!(
        ops[5].hint,
        "lead-in arc 3.0 mm over 45° with a 2.0 mm perpendicular line, lead-out perpendicular line 1.0 mm, overlap 0.5 mm"
    );
    assert_eq!(ops[6].hint, "lead-in arc 1.5 mm");
    let overrides: Vec<_> = ops[1]
        .notes
        .iter()
        .filter(|note| note.tag == "Override")
        .map(|note| note.text.as_str())
        .collect();
    for expected in [
        "lead-in radius set to 0.0, calculated 2.0.",
        "lead-in line length set to 3.0.",
        "start point set to edge 4, 92% along.",
    ] {
        assert!(overrides.contains(&expected), "{expected}: {overrides:?}");
    }
}
