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
    presentation::{self, MotionSummary},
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
    )
}

/// The released files and the decision that allowed them.
pub(crate) struct Released {
    pub files: Vec<(String, String)>,
    pub response: Value,
}

/// Verify and post a planned job in one step, as the CLI does. Reviewable
/// findings the draft has not accepted block, just as they need an explicit
/// override in the workbench.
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
        None,
        &|setup| simulations.completed(setup)?.lowering.clone(),
    )?;
    let export = &posted.response["export"];
    if export["eligible"] != true {
        let reasons: Vec<_> = export["blockedReasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        // Say where each blocking problem is: the reasons alone name only
        // its kind.
        let places: Vec<String> = verification["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|problem| problem["severity"] == "error")
            .map(|problem| {
                let at = problem["xyz"]
                    .as_array()
                    .filter(|xyz| xyz.len() == 3)
                    .map(|xyz| format!(" at X {}, Y {}, Z {} mm", xyz[0], xyz[1], xyz[2]))
                    .unwrap_or_default();
                format!(
                    "{} ({}, line {}){at}",
                    problem["text"].as_str().unwrap_or("Problem"),
                    problem["op"].as_str().unwrap_or("no operation"),
                    problem["line"],
                )
            })
            .collect();
        let detail = if places.is_empty() {
            reasons.join("\n")
        } else {
            places.join("\n")
        };
        return Err(if detail.is_empty() {
            "Export is blocked by verification".into()
        } else {
            format!("Export is blocked by verification\n{detail}")
        });
    }
    Ok(Released {
        files: posted.files,
        response: posted.response,
    })
}

#[cfg(test)]
mod tests {
    use chipwise_cam::{Planner, analyse_step, spec::targets};

    use super::*;

    /// A flip whose first setup produced no checked stock is a mandatory
    /// replay finding. The one-shot release refuses it with the same reason
    /// the workbench lists, so no NC leaves either way.
    #[test]
    fn a_flip_without_checked_stock_blocks_the_one_shot_release() {
        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let mut planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        assert!(!planned.programs[1].toolpaths.is_empty());
        planned.programs[0].toolpaths.clear();

        let verification = verify(
            &part,
            &planned,
            &draft,
            &Simulations::default(),
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap();
        let snapshot = snapshot(&part, &planned, &draft, &verification, ONE_SHOT_REV);
        let blocker = snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|blocker| blocker["kind"] == "missing_predecessor_stock")
            .expect("the workbench lists the missing stock");
        assert_eq!(blocker["postDisposition"], "resolve");

        let error = match release(&part, &planned, &draft) {
            Ok(_) => panic!("released a flip without checked stock"),
            Err(error) => error,
        };
        assert!(
            error.contains(blocker["text"].as_str().unwrap()),
            "{error}\n{blocker}"
        );
    }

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
                Draft::new("cube.step", "").prepare(&part).unwrap(),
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
        bar.stock = chipwise_cam::Stock::Bar {
            axis: chipwise_cam::BarAxis::Z,
            // 1.5 × the wider side exceeds the diagonal of the square section.
            diameter: 1.5 * size[0].max(size[1]),
            ends: 1.,
        };
        let warm_bar = checked(&part, &mut warm, bar.clone());
        let fresh_bar = checked(&part, &mut Planner::default(), bar);
        assert_eq!(warm_bar["evidence"], fresh_bar["evidence"]);
        assert_eq!(warm_bar["programs"], fresh_bar["programs"]);
        assert_eq!(decision(&warm_bar), decision(&fresh_bar));
        assert_ne!(warm_bar["evidence"], boxed["evidence"]);
    }

    /// The flip's evidence depends on the stock the first setup left, so a
    /// change to the first setup invalidates the flip's findings even when
    /// the flip's own program is unchanged.
    #[test]
    fn a_changed_first_setup_invalidates_the_flip_evidence() {
        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let mut planner = Planner::default();
        let job = draft.prepare(&part).unwrap();
        let before = planner.plan_preview(&part, job.clone()).unwrap();
        let [first, flip] = [0, 1].map(|i| before.programs[i].setup.clone());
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

        // Switch off the first setup's last toolpath. The flip receives
        // different stock, so its evidence changes although its program does not.
        let mut changed = before.job.clone();
        let last = changed
            .operations
            .iter_mut()
            .rev()
            .find(|op| op.setup == first && op.enabled)
            .expect("the first setup has a toolpath");
        last.enabled = false;
        let after = planner.plan_preview(&part, changed).unwrap();
        let replayed = report(&after);
        assert_ne!(original["programs"][&first], replayed["programs"][&first]);
        assert!(replayed["evidence"][&flip].is_string(), "{replayed}");
        assert_ne!(original["evidence"][&flip], replayed["evidence"][&flip]);
        assert_eq!(original["programs"][&flip], replayed["programs"][&flip]);

        // Same plan, same keys: nothing stale is reported as new.
        assert_eq!(report(&before)["evidence"], original["evidence"]);
    }

    /// From #133: a toolpath that cannot be lowered is an error on that
    /// toolpath alone. The rest of the setup still simulates, the setup has
    /// no "simulation unavailable" row, and nothing is released.
    #[test]
    fn a_toolpath_that_cannot_be_lowered_fails_alone_and_blocks_release() {
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(cube).unwrap();
        let draft = Draft::new("cube.step", "");
        let mut planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        let program = &mut planned.programs[0];
        let setup = program.setup.clone();
        assert!(
            program.toolpaths.len() > 1,
            "the cube has several toolpaths"
        );
        // Lowering refuses a toolpath with no motion.
        let broken = program.toolpaths.last_mut().unwrap();
        broken.spans.clear();
        let broken = broken.op.0.clone();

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
        let labels = presentation::DiagnosticLabels::new(Some(&draft), Some(&planned));
        let manifest = simulation.manifest(
            ONE_SHOT_REV,
            &setup,
            String::new(),
            crate::simulation::DEFAULT_RESOLUTION,
            &[],
            &labels,
        );
        assert_eq!(manifest["source"], "lowered");
        for op in manifest["ops"].as_array().unwrap() {
            let spans_time = op["t1"].as_f64().unwrap() > op["t0"].as_f64().unwrap();
            assert_eq!(spans_time, op["id"] != broken.as_str(), "{op}");
        }

        assert!(release(&part, &planned, &draft).is_err());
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
            for path in program.toolpaths.iter_mut().filter(|path| path.op.0 == op) {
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
        let draft = Draft::new("cube.step", "");
        let mut planner = Planner::default();
        let mut job = draft.prepare(&part).unwrap();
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
                .any(|problem| matches!(problem["kind"].as_str(), Some("gouge" | "left"))),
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
}
