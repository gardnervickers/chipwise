//! One release decision for the workbench and the CLI.
//!
//! Both export paths replay the setup programs, list findings, apply the
//! operator's saved reviews and ask [output::post] for the export decision.
//! Identical authored inputs therefore give identical decision classes and
//! reasons whichever way the program leaves Chipwise.

use chipwise_cam::{Part, Planned};
use serde_json::{Value, json};

use crate::{
    draft::Draft,
    output,
    presentation::{self, DiagnosticLabels, MotionSummary},
    sessions::apply_acceptances,
    simulation::Simulations,
};

/// The revision a one-shot release uses for its plan, report and post.
pub(crate) const ONE_SHOT_REV: u64 = 1;

/// Replay the plan and return its findings with the draft's reviews applied.
/// `None` means the replay was canceled.
pub(crate) fn verify(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    simulations: &Simulations,
    rev: u64,
    deviation_url: &str,
    progress: impl Fn(u8) + Sync,
) -> Option<Value> {
    let evidence = output::simulation_evidence(part, planned, simulations, rev, progress)?;
    let mut report =
        output::format_verification(part, planned, draft, rev, deviation_url, &evidence);
    apply_acceptances(draft, &mut report);
    Some(report)
}

/// Plan-level snapshot that [output::post] reads its blockers from.
pub(crate) fn snapshot(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    verification: &Value,
    rev: u64,
) -> Value {
    presentation::snapshot(
        "release",
        rev,
        draft,
        Some(part),
        Some(planned),
        false,
        false,
        &MotionSummary::default(),
        Some(verification),
        false,
        None,
        None,
    )
}

/// The released files and the decision that allowed them.
pub(crate) struct Released {
    pub files: Vec<(String, String)>,
    pub response: Value,
    /// Each setup's decision, held or not.
    #[cfg(test)]
    pub decisions: Vec<chipwise::release::SetupDecision>,
    /// One line for each hold of each program held back, naming its file.
    pub held: Vec<String>,
}

/// Verify and post a planned job in one step, as the CLI does, with the
/// same release rule as the workbench: what holds a post there holds it
/// here, and warnings are posted past.
pub(crate) fn release(part: &Part, planned: &Planned, draft: &Draft) -> Result<Released, String> {
    let rev = ONE_SHOT_REV;
    let simulations = Simulations::default();
    let verification = verify(part, planned, draft, &simulations, rev, "", |_| {})
        .ok_or("Verification was canceled")?;
    let snapshot = snapshot(part, planned, draft, &verification, rev);
    let request = json!({"post": planned.job.postprocessor});
    let posted = output::post(
        part,
        planned,
        &snapshot,
        &request,
        rev,
        "",
        Some(&verification),
        &|setup| simulations.completed(setup)?.lowering.clone(),
    )?;
    let labels = DiagnosticLabels::from_snapshot(&snapshot, planned);
    if posted.files.is_empty() {
        // Each hold of each setup, by its own cause and place.
        let lines = held_lines(&labels, &posted.decisions);
        return Err(if lines.is_empty() {
            "Export is blocked by verification".into()
        } else {
            format!("Export is blocked by verification\n{}", lines.join("\n"))
        });
    }
    let held = posted
        .held
        .iter()
        .flat_map(|file| {
            file.setup
                .holds
                .iter()
                .map(|by| format!("{} is held by {}", file.name, labels.text(&by.located())))
        })
        .collect();
    Ok(Released {
        files: posted.files,
        response: posted.response,
        #[cfg(test)]
        decisions: posted.decisions,
        held,
    })
}

/// One line for each hold of each held setup, as the library's
/// [chipwise::HeldSetup::lines] gives them, with operations and tools by
/// their names.
fn held_lines(
    labels: &DiagnosticLabels,
    decisions: &[chipwise::release::SetupDecision],
) -> Vec<String> {
    decisions
        .iter()
        .filter_map(chipwise::HeldSetup::of)
        .flat_map(|held| {
            held.lines()
                .map(|line| labels.text(&line))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_cam::{Planner, analyse_step, spec::targets};

    use super::*;

    /// The decision classes a report gives, without display ids.
    fn decision(report: &Value) -> Vec<Value> {
        let mut classes: Vec<_> = report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|problem| {
                json!([
                    problem["setup"],
                    problem["op"],
                    problem["kind"],
                    problem["severity"],
                    problem["text"],
                    output::blocks_post(problem)
                ])
            })
            .collect();
        classes.sort_by_key(Value::to_string);
        classes
    }

    fn checked(part: &Part, planner: &mut Planner, job: chipwise_cam::Job) -> Value {
        let draft = Draft::new("cube.step", "");
        let planned = planner.plan_preview(part, job).unwrap();
        verify(
            part,
            &planned,
            &draft,
            &Simulations::default(),
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap()
    }

    /// `path` deviating 1 mm in contact, published under its own limits
    /// widened to allow that: a valid toolpath, which lowering refuses as
    /// invalid at the job's tolerance, as it would a planner defect.
    fn unlowerable(
        mut path: chipwise_toolpath::Toolpath,
        options: &chipwise_toolpath::ValidateOptions,
    ) -> chipwise_cam::ValidatedToolpath {
        use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
        path.tolerance.record(ToleranceStage::Contact, 1.0).unwrap();
        let options = chipwise_toolpath::ValidateOptions {
            budget: ToleranceBudget::new(10.0, [2.0; 5]).unwrap(),
            ..*options
        };
        assert!(
            path.validate(&chipwise_toolpath::ValidateOptions::default())
                .is_err()
        );
        chipwise_cam::ValidatedToolpath::restore(path, &options).unwrap()
    }

    /// Changing the blank from a box to a bar in a warm planner gives the
    /// same evidence and decisions as planning the bar from scratch.
    #[test]
    fn a_warm_box_to_bar_replay_matches_a_fresh_one() {
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        // Facing cuts what the blank adds over the part, which is all this
        // needs. The other operations only add planning time: the outside
        // profile alone plans for about 19 s on the bar.
        let mut job = Planner::default()
            .outline(
                &part,
                crate::authored::draft("cube.step", &part, false)
                    .prepare_for_plan(&part)
                    .unwrap(),
                chipwise_cam::engine::NextRegistry::production(),
            )
            .unwrap()
            .job;
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = op.kind == targets::FACING;
        }
        assert_eq!(job.operations.iter().filter(|op| op.enabled).count(), 1);
        let mut warm = Planner::default();
        let boxed = checked(&part, &mut warm, job.clone());
        for programs in [&boxed["programs"], &boxed["evidence"]] {
            assert!(
                programs.as_object().is_some_and(|map| !map.is_empty()),
                "{boxed}"
            );
        }
        assert_eq!(boxed, checked(&part, &mut Planner::default(), job.clone()));

        let mut bar = job;
        let size: [f64; 3] = std::array::from_fn(|i| part.bbox.max[i] - part.bbox.min[i]);
        bar.stock = chipwise_cam::Stock::Round {
            axis: chipwise_cam::BarAxis::Z,
            // 1.5 × the wider side exceeds the diagonal of the square section.
            diameter: chipwise_cam::Size::Fixed(1.5 * size[0].max(size[1])),
            length: chipwise_cam::Size::Grow(1.),
            stick_out: [0.; 2],
            place: None,
        };
        let warm_bar = checked(&part, &mut warm, bar.clone());
        let fresh_bar = checked(&part, &mut Planner::default(), bar);
        assert_eq!(warm_bar["evidence"], fresh_bar["evidence"]);
        assert_eq!(warm_bar["programs"], fresh_bar["programs"]);
        assert_eq!(decision(&warm_bar), decision(&fresh_bar));
        assert_ne!(warm_bar["evidence"], boxed["evidence"]);
    }

    /// A second setup's evidence depends on the stock the first setup left,
    /// so a change to the first setup invalidates the second's findings.
    #[test]
    fn a_changed_first_setup_invalidates_the_second_setup_evidence() {
        // A pocket on each side: two setups that plan in seconds.
        let flip = include_bytes!("../../../cam/fixtures/coupons/flip.step");
        let part = analyse_step(flip).unwrap();
        let mut draft = crate::authored::draft("flip.step", &part, false);
        let mut planner = Planner::default();
        let mut job = planner
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                chipwise_cam::engine::NextRegistry::production(),
            )
            .unwrap()
            .job;
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = op.kind == targets::FACING;
        }
        draft.engine = job.clone();
        let before = planner.plan_preview(&part, job).unwrap();
        let [first, second] = [0, 1].map(|i| before.programs[i].setup.clone());
        let report = |planned: &Planned| {
            verify(
                &part,
                planned,
                &draft,
                &Simulations::default(),
                ONE_SHOT_REV,
                "",
                |_| {},
            )
            .unwrap()
        };
        let original = report(&before);

        // Turn only the first setup's facing passes. The second setup
        // receives stock from a different program but emits identical NC.
        let mut changed = before.job.clone();
        let top = changed
            .operations
            .iter_mut()
            .find(|op| op.setup == first && op.enabled)
            .unwrap();
        top.overrides.insert("pass_angle_deg".into(), json!(90.));
        let after = planner.plan_preview(&part, changed).unwrap();
        let replayed = report(&after);
        assert!(replayed["programs"][&first].is_string());
        assert_ne!(original["programs"][&first], replayed["programs"][&first]);
        assert_eq!(original["programs"][&second], replayed["programs"][&second]);
        assert!(replayed["evidence"][&second].is_string(), "{replayed}");
        assert_ne!(original["evidence"][&second], replayed["evidence"][&second]);

        // Same plan, same keys: nothing stale is reported as new.
        assert_eq!(report(&before)["evidence"], original["evidence"]);

        // The second key must not stand on its own if the first goes
        // missing, even if the revision and both programs still match.
        assert_eq!(
            original["replays"][&second]["coverage"]["transferred"],
            true
        );
        let mut missing = original;
        missing["evidence"].as_object_mut().unwrap().remove(&first);
        let view = snapshot(&part, &before, &draft, &missing, ONE_SHOT_REV);
        let posted = output::post(
            &part,
            &before,
            &view,
            &json!({"fileName":"flip"}),
            ONE_SHOT_REV,
            "",
            Some(&missing),
            &|_| None,
        )
        .unwrap();
        assert!(posted.files.is_empty());
        for id in [first, second] {
            assert!(
                posted
                    .decisions
                    .iter()
                    .any(|d| d.setup == id && d.awaits_verification())
            );
        }
    }

    /// From #133: a toolpath that cannot be lowered is an error on that
    /// toolpath alone. The rest of the setup still simulates, the setup has
    /// no "simulation unavailable" row, and nothing is released.
    #[test]
    fn a_toolpath_that_cannot_be_lowered_fails_alone_and_blocks_release() {
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let draft = crate::authored::draft("cube.step", &part, false);
        let mut planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
            .unwrap();
        let program = &mut planned.programs[0];
        let setup = program.setup.clone();
        assert!(
            program.toolpaths.len() > 1,
            "the cube has several toolpaths"
        );
        // Lowering refuses a toolpath beyond the job's tolerance.
        let last = program.toolpaths.len() - 1;
        let options = program.toolpaths.options()[last];
        let path = unlowerable(program.toolpaths.remove(last), &options);
        let broken = path.op.0.clone();
        program.toolpaths.push(path);

        let simulations = Simulations::default();
        let report = verify(
            &part,
            &planned,
            &draft,
            &simulations,
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap();
        let problems = report["problems"].as_array().unwrap();
        let failure = problems
            .iter()
            .find(|problem| problem["op"] == broken.as_str() && problem["severity"] == "error")
            .unwrap_or_else(|| panic!("the broken toolpath has an error: {report:#}"));
        assert_eq!(failure["code"], "lower.invalid_toolpath", "{failure}");
        assert_eq!(failure["setup"], setup.as_str());
        assert!(output::blocks_post(failure));
        assert!(
            problems
                .iter()
                .all(|problem| problem["code"] != "replay.unavailable"),
            "{report:#}"
        );
        // Only the broken toolpath carries an error from lowering.
        assert_eq!(
            problems
                .iter()
                .filter(|problem| {
                    problem["code"]
                        .as_str()
                        .is_some_and(|code| code.starts_with("lower."))
                })
                .count(),
            1,
            "{report:#}"
        );

        let simulation = simulations
            .completed(&setup)
            .expect("the setup still simulates");
        assert!(simulation.program.is_none(), "it was not posted");
        for op in simulation.operations() {
            assert_eq!(op.t1 > op.t0, op.id != broken, "{}", op.id);
        }

        // The export holds the setup with lowering's own refusal, on the
        // broken toolpath, and not only its words.
        let posted = output::post(
            &part,
            &planned,
            &snapshot(&part, &planned, &draft, &report, ONE_SHOT_REV),
            &json!({"post": planned.job.postprocessor}),
            ONE_SHOT_REV,
            "",
            Some(&report),
            &|setup| simulations.completed(setup)?.lowering.clone(),
        )
        .unwrap();
        let export = &posted.response["export"];
        assert_eq!(export["state"], "blocked", "{export:#}");
        let decision = export["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|decision| decision["setup"] == setup.as_str())
            .unwrap();
        assert!(
            decision["holds"].as_array().unwrap().iter().any(|held| {
                held["type"] == "finding"
                    && held["finding"]["code"] == "lower.invalid_toolpath"
                    && held["finding"]["op"] == broken.as_str()
            }),
            "{decision:#}"
        );
        let check = posted.response["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == format!("{setup}-post"))
            .unwrap_or_else(|| panic!("no post check: {:#}", posted.response["checks"]));
        assert_eq!(check["finding"]["code"], "lower.invalid_toolpath");
        assert_eq!(check["finding"]["op"], broken.as_str());
        assert_eq!(check["finding"]["setup"], setup.as_str());
        assert!(check["finding"]["id"].is_string());

        // The one-shot release names the refusal's toolpath from its
        // finding, on the setup it holds.
        let Err(error) = release(&part, &planned, &draft) else {
            panic!("nothing is released")
        };
        let labels = DiagnosticLabels::from_snapshot(
            &snapshot(&part, &planned, &draft, &report, ONE_SHOT_REV),
            &planned,
        );
        let name = labels.operation(&broken).unwrap();
        assert!(
            error.lines().any(|line| {
                line.starts_with(&format!("Setup {setup}: "))
                    && line.contains(&format!(" in {name}"))
            }),
            "{error}"
        );
    }

    /// From #152, on the cube with two toolpaths. The first cuts a channel
    /// through the stock above the part and the second rapids along it,
    /// which is clear air once the channel is cut. With the first left out,
    /// that rapid meets the stock it would have removed, and names the first
    /// toolpath's failure as its cause.
    #[test]
    fn contact_with_stock_a_left_out_toolpath_would_have_removed_names_its_cause() {
        use chipwise_geom::{Curve3, Point3, Unit3};
        use chipwise_toolpath::{Feed, Move, MoveKind, Span};

        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let draft = crate::authored::draft("cube.step", &part, false);
        let mut planned = Planner::default()
            .plan_preview(&part, draft.prepare_for_plan(&part).unwrap())
            .unwrap();
        let (min, max) = (part.bbox.min, part.bbox.max);
        let station = |x: f64| Point3::new(x, 0.5 * (min[1] + max[1]), max[2] + 0.2);
        let line = |from: f64, to: f64, kind, feed| Move {
            curve: Curve3::Line {
                from: station(from),
                to: station(to),
            },
            kind,
            feed,
            tag: Default::default(),
        };
        let along = |moves: Vec<Move>| {
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }]
        };
        let (start, end) = (min[0] - 30., max[0] + 28.);
        let published = &planned.programs[0].toolpaths;
        assert!(published.len() > 1, "the cube has several toolpaths");
        let options = published.options()[..2].to_vec();
        let mut paths = published[..2].to_vec();
        paths[0].spans = along(vec![line(start, end, MoveKind::Cut, Feed::PerMinute(600.))]);
        // Each keeps its own tool. The second runs inside the channel only
        // if its tool is no wider than the first's, which the clean whole
        // program below shows.
        paths[1].spans = along(vec![
            line(start, start + 2., MoveKind::Cut, Feed::PerMinute(600.)),
            line(start + 2., end, MoveKind::Rapid, Feed::Rapid),
        ]);
        let [channel, rapid] = [0, 1].map(|index| paths[index].op.0.clone());
        // Each published under the limits its operation's path passed.
        let restore = |index: usize| {
            chipwise_cam::ValidatedToolpath::restore(paths[index].clone(), &options[index]).unwrap()
        };
        planned.programs[0].toolpaths = [restore(0), restore(1)].into_iter().collect();
        let report = |planned: &Planned| {
            verify(
                &part,
                planned,
                &draft,
                &Simulations::default(),
                ONE_SHOT_REV,
                "",
                |_| {},
            )
            .unwrap()
        };
        let contacts = |report: &Value| -> Vec<Value> {
            report["problems"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|problem| problem["kind"] == "rapid_into_stock" && problem["op"] == *rapid)
                .cloned()
                .collect()
        };

        let whole = report(&planned);
        assert!(
            contacts(&whole).is_empty(),
            "with the channel cut, the rapid is clear: {whole:#}"
        );

        // Lowering refuses a toolpath beyond the job's tolerance, and the
        // replay goes on without it.
        planned.programs[0].toolpaths = [unlowerable(paths[0].clone(), &options[0]), restore(1)]
            .into_iter()
            .collect();
        let partial = report(&planned);
        let failure = partial["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|problem| {
                problem["op"] == *channel && problem["code"] == "lower.invalid_toolpath"
            })
            .unwrap_or_else(|| panic!("the first toolpath has an error: {partial:#}"));
        assert!(failure["finding"].is_string());
        assert!(failure.get("causedByFinding").is_none());
        let contacts = contacts(&partial);
        assert!(!contacts.is_empty(), "{partial:#}");
        for contact in &contacts {
            assert_eq!(contact["causedByFinding"], failure["finding"], "{contact}");
            assert!(output::blocks_post(contact), "it still blocks posting");
        }
    }

    /// Move the finish's motion at the face height to `z` in the planned
    /// program, as a planner or post defect would.
    fn move_face_cuts(mut planned: Planned, op: &str, face: f64, z: f64) -> Planned {
        use chipwise_geom::Curve3;
        use chipwise_toolpath::Span;
        let lower = |point: &mut chipwise_geom::Point3| {
            if (point.z - face).abs() < 1e-6 {
                point.z = z;
            }
        };
        for program in &mut planned.programs {
            // The moved path still passes its own limits; only the cut is wrong.
            program.toolpaths = program
                .toolpaths
                .iter()
                .zip(program.toolpaths.options())
                .map(|(path, options)| {
                    let mut path = path.clone();
                    if path.op.0 == op {
                        for span in &mut path.spans {
                            let Span::ConstantAxis { moves, .. } = span else {
                                continue;
                            };
                            for movement in moves.iter_mut() {
                                if let Curve3::Line { from, to } = &mut movement.curve {
                                    lower(from);
                                    lower(to);
                                }
                            }
                        }
                    }
                    chipwise_cam::ValidatedToolpath::restore(path, options).unwrap()
                })
                .collect();
        }
        planned
    }

    /// From #64 slice G, on the cube's top-face finish at a 0.05 mm
    /// tolerance: a 0.20 mm overcut is found and located (or marked
    /// unresolved) and is not released.
    #[test]
    fn an_overcut_beyond_tolerance_is_located_and_blocks_release() {
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let draft = crate::authored::draft("cube.step", &part, false);
        let mut planner = Planner::default();
        let mut job = draft.prepare_for_plan(&part).unwrap();
        job.finish_tolerance_mm = 0.05;
        let mut plan = || planner.plan_preview(&part, job.clone()).unwrap();
        let planned = plan();
        let id = planned
            .job
            .operations
            .iter()
            .find(|op| op.kind == chipwise_cam::spec::targets::FLAT_FINISH)
            .expect("the cube finishes its top face")
            .id
            .clone();
        let face = part.bbox.max[2];
        let report = |planned: &Planned| {
            verify(
                &part,
                planned,
                &draft,
                &Simulations::default(),
                ONE_SHOT_REV,
                "",
                |_| {},
            )
            .unwrap()
        };
        let finding = |report: &Value, kind: &str| {
            report["problems"]
                .as_array()
                .unwrap()
                .iter()
                .find(|problem| problem["kind"] == kind)
                .cloned()
                .unwrap_or_else(|| panic!("no {kind} finding: {report:#}"))
        };
        assert!(
            !report(&planned)["problems"]
                .as_array()
                .unwrap()
                .iter()
                // The cube's one setup leaves its sides and bottom in the
                // stock; that is no fault of the top-face finish.
                .any(|problem| problem["kind"] == "gouge"
                    || (problem["kind"] == "left" && problem["op"] == id.as_str())),
            "the unchanged finish is clean"
        );

        let overcut = move_face_cuts(plan(), &id, face, face - 0.2);
        let gouge = finding(&report(&overcut), "gouge");
        assert_eq!(gouge["op"], id.as_str(), "{gouge}");
        assert!(gouge["xyz"].is_array(), "{gouge}");
        assert!(gouge["depth"].as_f64().unwrap() > 0.1, "{gouge}");
        assert!(
            output::blocks_post(&gouge) || gouge["contactStatus"] == "unresolved",
            "{gouge}"
        );
        assert!(release(&part, &overcut, &draft).is_err());
    }

    /// The release rule on the cube (Gardner, 2026-12-09: surface warnings
    /// rather than block). A gouge that was found holds the post. A doubt
    /// where nothing was found, a toolpath the planner refused and a chamfer
    /// that cut none of its edges each leave posting allowed: they are
    /// listed as warnings the post names, and readiness counts them, so the
    /// job never reads plainly ready.
    #[test]
    fn only_what_was_found_holds_the_post_and_the_rest_is_a_warning() {
        use chipwise_finding::{At, Class, Finding, Frame, Severity, code};
        use chipwise_verify::clearance::FIXTURE_CLEARANCE_UNRESOLVED;

        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let mut draft = crate::authored::draft("cube.step", &part, false);
        let mut job = Planner::default()
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                chipwise_cam::engine::NextRegistry::production(),
            )
            .unwrap()
            .job;
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = matches!(op.kind, targets::FACING | targets::FLAT_FINISH);
        }
        // The job's readiness lists the draft's toolpaths.
        draft.engine = job.clone();
        let draft = draft;
        // A warm planner gives each variant below its own plan quickly.
        let mut planner = Planner::default();
        let planned = planner.plan_preview(&part, job.clone()).unwrap();
        let ids = |kind: chipwise_cam::spec::OpKind| -> Vec<String> {
            planned
                .job
                .operations
                .iter()
                .filter(|op| op.enabled && op.kind == kind)
                .map(|op| op.id.clone())
                .collect()
        };
        let (facing, floor) = (ids(targets::FACING), ids(targets::FLAT_FINISH));
        assert!(
            !facing.is_empty() && !floor.is_empty(),
            "{:?}",
            planned.job.operations
        );
        let setup = planned.programs[0].setup.clone();

        let simulations = Simulations::default();
        let post = |planned: &Planned, report: &Value, simulations: &Simulations| {
            let snapshot = snapshot(&part, planned, &draft, report, ONE_SHOT_REV);
            let posted = output::post(
                &part,
                planned,
                &snapshot,
                &json!({"post": planned.job.postprocessor}),
                ONE_SHOT_REV,
                "",
                Some(report),
                &|setup| simulations.completed(setup)?.lowering.clone(),
            )
            .unwrap();
            (snapshot, posted.response["export"].clone())
        };
        let report = verify(
            &part,
            &planned,
            &draft,
            &simulations,
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap();
        let (clean, export) = post(&planned, &report, &simulations);
        assert_eq!(export["eligible"], true, "{export}");
        // Only the top is faced: the sides and the bottom are still in the
        // stock. That is not reported and takes nothing from ready; the
        // stock view shows it.
        assert_eq!(
            clean["readiness"]["state"], "ready",
            "{}",
            clean["readiness"]
        );
        assert_eq!(clean["readiness"]["warnings"], 0);
        // Without an explicit load calculation the seating geometry is
        // still available, but a holding margin cannot be inferred.
        let holding = &clean["setups"][0]["workholdingAdequacy"];
        assert_eq!(holding["classification"], "UNRATED", "{holding}");
        assert!(holding["safetyFactor"].is_null(), "{holding}");
        assert!(holding["supportPercent"].is_number(), "{holding}");

        // One finding added to the replay's report, as the replay words it.
        let with = |finding: Finding| {
            let mut row = crate::simulation::issue(&Finding {
                setup: Some(setup.clone()),
                op: Some(facing[0].clone()),
                at: Some(At {
                    frame: Frame::Setup,
                    xyz: [1., 2., 3.],
                }),
                ..finding
            });
            let mut report = report.clone();
            let problems = report["problems"].as_array_mut().unwrap();
            row["id"] = json!(problems.len() + 1);
            row["text"] = row["message"].clone();
            row["setup"] = json!(setup);
            row["accepted"] = json!(false);
            problems.push(row);
            report
        };

        // A gouge that was found holds the post, and the post names it.
        let gouge = with(Finding::new(code::GOUGE, Class::Gouge, Severity::Error));
        let (held, export) = post(&planned, &gouge, &simulations);
        assert_eq!(held["readiness"]["state"], "blocked");
        assert_eq!(export["eligible"], false, "{export}");
        assert!(
            export["heldBy"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["target"]["op"] == facing[0].as_str()),
            "{export}"
        );

        // A doubt where nothing was found is posted past and listed.
        let doubt = with(Finding {
            detail: Some("Clearance from the fixtures could not be confirmed here".into()),
            ..Finding::new(
                FIXTURE_CLEARANCE_UNRESOLVED,
                Class::Inconclusive,
                Severity::Warning,
            )
        });
        let (warned, export) = post(&planned, &doubt, &simulations);
        assert_ne!(warned["readiness"]["state"], "blocked");
        assert!(warned["readiness"]["warnings"].as_u64().unwrap() > 0);
        assert_eq!(export["eligible"], true, "{export}");
        assert!(
            export["warnings"].as_array().unwrap().iter().any(|entry| {
                entry["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("could not be confirmed"))
            }),
            "{export}"
        );

        // The planner left the floor finish out: refused, or a chamfer-like
        // skip that names what it could not cut. The program is posted
        // without it, and the warning says it is not in the program.
        let mut without_floor = |outcome: Value| {
            let mut left = planner.plan_preview(&part, job.clone()).unwrap();
            let mut outcomes = serde_json::to_value(&left.operation_outcomes).unwrap();
            for row in outcomes.as_array_mut().unwrap() {
                if row["id"] == floor[0].as_str() {
                    for (key, value) in outcome.as_object().unwrap() {
                        row[key] = value.clone();
                    }
                }
            }
            left.operation_outcomes = serde_json::from_value(outcomes).unwrap();
            for program in &mut left.programs {
                program.toolpaths.retain(|path, _| path.op.0 != floor[0]);
            }
            left
        };
        let reason = "Cut clearance: Cutter could not be certified clear of Part on pass 1.";
        for outcome in [
            json!({"status":"refused", "reason":reason}),
            json!({"status":"skipped", "reason":reason, "chamfer_notes":[
                {"edge":"edge-7", "location":[0.0, 0.0, 0.0], "reason":"clearance", "message":reason}]}),
        ] {
            let left = without_floor(outcome.clone());
            // A different program: a replay of its own.
            let simulations = Simulations::default();
            let report =
                verify(&part, &left, &draft, &simulations, ONE_SHOT_REV, "", |_| {}).unwrap();
            let (snapshot, export) = post(&left, &report, &simulations);
            let readiness = &snapshot["readiness"];
            assert_eq!(readiness["state"], "incomplete", "{outcome}: {readiness}");
            assert!(readiness["warnings"].as_u64().unwrap() > 0, "{readiness}");
            assert_eq!(readiness["coverage"]["leftOut"], 1, "{readiness}");
            assert_eq!(export["eligible"], true, "{outcome}: {export}");
            assert!(
                export["warnings"].as_array().unwrap().iter().any(|entry| {
                    entry["target"]["op"] == floor[0].as_str()
                        && entry["text"]
                            .as_str()
                            .is_some_and(|text| text.ends_with("so it is not in the program"))
                }),
                "{outcome}: {export}"
            );
        }
    }

    /// A gouge found in one setup holds that setup's program only. The flip
    /// coupon (a pocket on each side) faced from the top and from the
    /// bottom: the other setup is posted, and the held one is named with
    /// what holds it.
    #[test]
    fn a_setup_with_nothing_holding_it_is_posted_beside_a_held_one() {
        use chipwise_finding::{At, Class, Finding, Frame, Severity, code};

        let flip = include_bytes!("../../../cam/fixtures/coupons/flip.step");
        let part = analyse_step(flip).unwrap();
        let mut draft = crate::authored::draft("flip.step", &part, false);
        let mut job = Planner::default()
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                chipwise_cam::engine::NextRegistry::production(),
            )
            .unwrap()
            .job;
        job.prefs.keep_operation_order = true;
        for op in &mut job.operations {
            op.enabled = op.kind == targets::FACING;
        }
        draft.engine = job.clone();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let setups: Vec<_> = planned
            .programs
            .iter()
            .filter(|program| !program.toolpaths.is_empty())
            .collect();
        assert_eq!(setups.len(), 2, "{}", planned.readiness);
        let (held, clean) = (&setups[0].setup, &setups[1].setup);
        let op = setups[0].toolpaths[0].op.0.clone();

        let simulations = Simulations::default();
        let mut report = verify(
            &part,
            &planned,
            &draft,
            &simulations,
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap();
        let mut row = crate::simulation::issue(&Finding {
            setup: Some(held.clone()),
            op: Some(op.clone()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1., 2., 3.],
            }),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        });
        let problems = report["problems"].as_array_mut().unwrap();
        row["id"] = json!(problems.len() + 1);
        row["text"] = row["message"].clone();
        row["setup"] = json!(held);
        row["accepted"] = json!(false);
        problems.push(row);

        let snapshot = snapshot(&part, &planned, &draft, &report, ONE_SHOT_REV);
        let posted = output::post(
            &part,
            &planned,
            &snapshot,
            &json!({"post": planned.job.postprocessor}),
            ONE_SHOT_REV,
            "",
            Some(&report),
            &|setup| simulations.completed(setup)?.lowering.clone(),
        )
        .unwrap();
        let export = &posted.response["export"];
        assert_eq!(export["eligible"], true, "{export}");
        let released: Vec<_> = posted.response["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["setup"].as_str().unwrap())
            .collect();
        assert_eq!(released, [clean.as_str()], "{}", posted.response);
        assert_eq!(posted.files.len(), 1);
        let kept = export["held"].as_array().unwrap();
        assert_eq!(kept.len(), 1, "{export}");
        assert_eq!(kept[0]["setup"], held.as_str());
        assert_eq!(kept[0]["heldBy"]["target"]["op"], op.as_str(), "{export}");
    }
}

#[cfg(test)]
#[path = "release_parity.rs"]
mod parity;
