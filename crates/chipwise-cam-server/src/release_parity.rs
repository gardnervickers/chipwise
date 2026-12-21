//! Compare hosts from authored input and from a shared plan. The web host
//! owns names, links and reviews. Decisions and program contents must agree.

use super::*;
use chipwise::{Document, Engine, EngineOptions, PostRequest};

#[test]
fn hosts_agree_on_emitted_motion_omission_and_changed_instructions() {
    let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
    let mut authored = Draft::new("cube.step", "");
    authored.settings["machine"]["profileId"] = json!("pm728vt");
    authored.settings["material"] = json!("aluminum");
    authored.engine = serde_json::from_value(json!({
        "schema_version":2, "step":{"filename":"cube.step"},
        "machine":"pm728vt", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[
            {"id":"40000000-0000-4000-8000-000000000001","name":"Face","setup":"top","kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"em4"}},
            {"id":"40000000-0000-4000-8000-000000000002","name":"Missing cutter","setup":"top","kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"missing"}},
            {"id":"40000000-0000-4000-8000-000000000003","name":"Disabled","setup":"top","kind":"facing","enabled":false,"targets":{}}
        ]
    })).unwrap();
    let engine = Engine::new(EngineOptions::default());
    let native_part = chipwise::Part::from_step(cube).unwrap();
    let server_part = chipwise_cam::analyse_step(cube).unwrap();
    // The authored work offset overrides the engine job's saved G54.
    for wcs in ["G54", "G55"] {
        authored
            .setup_settings
            .insert("top".into(), json!({"wcs":wcs}));
        let bytes = serde_json::to_vec(&authored).unwrap();
        compare_release(&engine, &native_part, &server_part, &bytes, wcs);
    }
}

fn compare_release(
    engine: &Engine,
    native_part: &chipwise::Part,
    part: &chipwise_cam::Part,
    bytes: &[u8],
    wcs: &str,
) {
    let input = chipwise::config::read_draft(serde_json::from_slice(bytes).unwrap()).unwrap();
    let job = input.prepare_for_plan(native_part.inner()).unwrap();
    assert_eq!(job.setups[0].work_offset, wcs);
    let document = Document::new(native_part.clone(), job);
    let plan = engine.plan(&document, &Default::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &Default::default())
        .unwrap();

    let (job, draft, machined) = crate::read_job_with_draft(part, bytes).unwrap();
    let part = machined.as_ref().unwrap_or(part);
    assert_eq!(job.setups[0].work_offset, wcs);
    let web_plan = crate::plan_for_part(part, "cube.step", job).unwrap();
    let planned = &web_plan;
    let mut draft = draft.unwrap();
    draft.reconcile(planned);

    let missing = "40000000-0000-4000-8000-000000000002";
    let finding = plan
        .planning_findings()
        .find(|f| f.op.as_deref() == Some(missing))
        .unwrap();
    assert_eq!(finding.setup.as_deref(), Some("top"));
    assert_eq!(finding.code.as_str(), "plan.no_tool");
    assert_eq!(finding.class, chipwise_finding::Class::Unsupported);
    assert_eq!(finding.severity, chipwise_finding::Severity::Warning);
    assert_eq!(
        planned
            .operation_outcomes
            .iter()
            .filter_map(|outcome| outcome.planning_finding.as_ref())
            .find(|f| f.op.as_deref() == Some(missing)),
        Some(finding)
    );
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
        let omitted = decision
            .operations
            .iter()
            .find(|op| op.id == missing)
            .unwrap();
        assert!(omitted.requested && !omitted.emitted && omitted.reason.is_some());
        assert_eq!(omitted.planning_finding, Some(finding.id()));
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
            let program = &library.files[0].text;
            let offset = program
                .lines()
                .map(|line| line.split(['(', ';']).next().unwrap())
                .flat_map(str::split_whitespace)
                .find(|word| matches!(*word, "G54" | "G55"));
            assert_eq!(offset, Some(wcs));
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
    // Fixture overlap is checked against the solid part. Replay only
    // needs to establish that the other setup has a releasable program.
    job.stock_accuracy = chipwise_cam::StockAccuracy::Custom(0.5);
    job.prefs.keep_operation_order = true;
    for op in &mut job.operations {
        op.enabled = op.kind == chipwise_cam::spec::targets::FACING;
    }
    let [x, y, z] = part.inner().bbox.min;
    let ids: Vec<_> = job.setups.iter().map(|setup| setup.id.clone()).collect();
    assert_eq!(ids.len(), 2, "two setups");
    let engine = Engine::new(EngineOptions::default());
    // Two fixtures inside the part, in the first setup and then in both: the
    // same words hold each setup they are in, and each held setup keeps both
    // of its holds apart.
    for held in [&ids[..1], &ids[..]] {
        job.fixtures = serde_json::from_value(json!({"items":[
            {"kind":"box", "id":"interference", "name":"Clamp", "setup":held, "frame":"model",
             "center":[x+1.5,y+1.5], "size":[1.,1.], "zMin":z+1., "zMax":z+2.},
            {"kind":"box", "id":"second", "name":"Clamp", "setup":held, "frame":"model",
             "center":[x+3.5,y+3.5], "size":[1.,1.], "zMin":z+1., "zMax":z+2.}
        ]}))
        .unwrap();
        let document = Document::new(part.clone(), job.clone());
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
        assert_eq!(web.decisions, library.decisions);
        // The planner's blocker holds by its kind, and holds nothing else.
        let fixture = |by: &chipwise::release::HeldBy| {
            matches!(
                &by.cause, chipwise::release::HoldCause::Blocker { kind, .. } if kind == "fixture"
            )
        };
        for decision in &library.decisions {
            let is_held = held.contains(&decision.setup);
            assert_eq!(decision.holds.iter().any(fixture), is_held, "{decision:?}");
            let fixture_rows: Vec<_> = decision.holds.iter().filter(|by| fixture(by)).collect();
            if is_held {
                assert_eq!(fixture_rows.len(), 2, "{fixture_rows:?}");
                assert_eq!(fixture_rows[0].text, fixture_rows[1].text);
                let targets: std::collections::BTreeSet<_> = fixture_rows
                    .iter()
                    .filter_map(|by| {
                        let chipwise::release::HoldCause::Blocker { target, .. } = &by.cause else {
                            return None;
                        };
                        target.fixture.as_deref()
                    })
                    .collect();
                assert_eq!(targets, ["interference", "second"].into_iter().collect());
            }
            assert_eq!(decision.held_for_cause(), is_held, "{decision:?}");
            assert!(!decision.awaits_verification(), "{decision:?}");
            assert_eq!(decision.eligible, !is_held, "{decision:?}");
        }
        let held_setups: Vec<_> = library
            .held
            .iter()
            .map(|setup| setup.setup.as_str())
            .collect();
        assert_eq!(held_setups, held);
        let free = ids.len() - held.len();
        assert_eq!(web.files.len(), free);
        assert_eq!(library.files.len(), free);
        if let (Some(web), Some(library)) = (web.files.first(), library.files.first()) {
            assert_eq!(web.1, library.text);
        }

        // Every host names each hold of each held setup, from the same
        // typed holds: the library's post error, the one-shot release
        // and its warnings.
        let labels = DiagnosticLabels::from_snapshot(&snapshot, planned);
        let lines: Vec<String> = library
            .held
            .iter()
            .flat_map(chipwise::HeldSetup::lines)
            .collect();
        for (setup, held) in library.held.iter().zip(held) {
            let prefix = format!("Setup {held}: ");
            assert_eq!(&setup.setup, held);
            assert!(
                setup.lines().all(|line| line.starts_with(&prefix)),
                "{lines:?}"
            );
        }
        assert!(lines.len() >= held.len(), "{lines:?}");
        let named: Vec<_> = lines.iter().map(|line| labels.text(line)).collect();
        let export = &web.response["export"];
        assert_eq!(export["blockedReasons"], json!(named));
        let rows = export["heldBy"].as_array().unwrap();
        assert_eq!(rows.len(), named.len());
        let sheet = output::setup_sheet(
            snapshot.clone(),
            Some(&report),
            Some(&web),
            "",
            crate::presentation::libraries(),
        )
        .unwrap();
        let lines_on_sheet: Vec<_> = sheet
            .status
            .sentences
            .iter()
            .filter(|line| line.contains("Clamp"))
            .collect();
        assert_eq!(lines_on_sheet.len(), held.len() * 2, "{:?}", sheet.status);
        let serialized = serde_json::to_value(&sheet).unwrap();
        let sheet_holds = serialized["holds"].as_array().unwrap();
        assert_eq!(sheet_holds.len(), rows.len(), "{sheet_holds:?}");
        for setup in held {
            for fixture in ["interference", "second"] {
                let matches: Vec<_> = sheet_holds
                    .iter()
                    .filter(|hold| {
                        hold["setup"]["id"] == *setup && hold["target"]["fixture"] == fixture
                    })
                    .collect();
                assert_eq!(matches.len(), 1, "{sheet_holds:?}");
                assert_eq!(matches[0]["code"], "fixture");
                assert!(matches[0]["text"].as_str().unwrap().contains(fixture));
            }
        }
        for file in export["held"].as_array().unwrap() {
            let expected: Vec<_> = rows
                .iter()
                .filter(|row| row["setup"]["id"] == file["setup"])
                .collect();
            assert!(!expected.is_empty());
            assert_eq!(file["holds"], json!(expected));
            assert_eq!(&file["heldBy"], expected[0]);
        }
        for setup in held {
            let targets: std::collections::BTreeSet<_> = rows
                .iter()
                .filter(|row| row["target"]["setup"] == *setup)
                .filter_map(|row| row["target"]["fixture"].as_str())
                .collect();
            assert_eq!(
                targets,
                ["interference", "second"].into_iter().collect(),
                "{rows:?}"
            );
        }
        let released = release(part, planned, &draft);
        if free == 0 {
            let Err(chipwise::Error::Blocked(blocked)) =
                engine.post(&document, &plan, &verification, &Default::default())
            else {
                panic!("every setup is held")
            };
            assert_eq!(blocked, library.held);
            let Err(error) = released else {
                panic!("every setup is held")
            };
            assert_eq!(
                error,
                format!("Export is blocked by verification\n{}", named.join("\n"))
            );
        } else {
            let released = released.unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(released.decisions, library.decisions);
            // The held file lists each of its setup's holds, both fixtures
            // among them, under one file name that was not released.
            let holds = &library.held[0].holds;
            assert!(
                holds.iter().filter(|by| fixture(by)).count() >= 2,
                "{holds:?}"
            );
            assert_eq!(released.held.len(), holds.len(), "{:?}", released.held);
            let mut files = std::collections::BTreeSet::new();
            for (line, by) in released.held.iter().zip(holds) {
                let (file, rest) = line.split_once(" is held by ").unwrap();
                assert_eq!(rest, labels.text(&by.located()));
                files.insert(file);
            }
            let files: Vec<_> = files.into_iter().collect();
            let [file] = files[..] else {
                panic!("one held file: {:?}", released.held)
            };
            assert!(released.files.iter().all(|(name, _)| name != file));
            // With several setups, each line of the export says which.
            let blocked = &released.response["export"]["blockedReasons"];
            let blocked: Vec<_> = blocked.as_array().unwrap().iter().collect();
            assert!(!blocked.is_empty());
            for line in blocked {
                assert!(
                    line.as_str()
                        .is_some_and(|line| line.starts_with(&format!("Setup {}: ", ids[0]))),
                    "{line}"
                );
            }
        }
    }
}
