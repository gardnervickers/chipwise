//! STEP sample planning and independent posted roughing acceptance.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use chipwise_camcheck::{
    Case, Fixture, L4Options, NamedTransform, ToolDefinition,
    benchmark::cold_plan_trials,
    gate::{Gate, standard_gates},
    posted::{PostedCase, post_case},
    roughing::{CycleSplit, MaterialSide},
};
use chipwise_camcore::{pattern::PatternCtx, pipeline::PlanError};
use chipwise_geom::{
    Point2, Region2, Rigid, Unit3, Vec3, plane2d::EdgeKind, tolerance::ToleranceBudget,
};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, RoughingLevel, RoughingParams,
};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{SpindleDirection, Toolpath, ValidateOptions};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    Job, Operation, Part, Planned, Planner, Setup, SetupFixture, Stock, analyse_step,
    effective_tool_library,
    engine::{NextRegistry, environment},
};

use super::super::trace::params_tests::assert_param_errors;
use super::super::{NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation};

mod bore_stock;
mod efficiency;
mod oracles;

const REPLAY_SPACING: f64 = 0.25;

struct ParameterFixture {
    has_tool: bool,
}

impl NextPlanner for ParameterFixture {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let part = Part {
            sha256: String::new(),
            bbox: input.part.bbox,
            analysis: Value::Null,
            mesh: json!({
                "positions": [0., 0., -1., 10., 0., -1., 0., 10., -1.],
                "indices": [0, 1, 2],
                "faces": [[0, 1]],
            }),
        };
        super::Planner::default().plan(
            NextPlanInput {
                part: &part,
                tool: input.tool.filter(|_| self.has_tool),
                ..input
            },
            chain,
        )
    }
}

fn roughing_parameter_baseline(strategy: &str) -> Value {
    json!({
        "calculated": {
            "strategy": strategy, "floor_z_mm": -1., "feed_mm_min": 100.,
            "plunge_mm_min": 50., "spindle_rpm": 1000., "stepdown_mm": 1.,
            "stepover_mm": 1., "radial_allowance_mm": 0.2, "bottom_allowance_mm": 0.1,
            "max_engagement_pct": 20., "cut_direction": "climb",
        },
    })
}

fn assert_roughing_parameter_errors(strategy: &str, geometry: &Value) {
    assert_param_errors(
        &ParameterFixture { has_tool: true },
        geometry,
        &roughing_parameter_baseline(strategy),
        &[
            (
                json!({"calculated": {"floor_z_mm": "bad"}}),
                "test-op: Roughing requires a finite floor_z_mm.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}}),
                "test-op: Roughing requires a finite feed_mm_min.",
            ),
            (
                json!({"params": {"plunge_mm_min": {"value": "bad"}}}),
                "test-op: Roughing requires a finite plunge_mm_min.",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: Roughing requires a finite spindle_rpm.",
            ),
            (
                json!({"calculated": {"feed_mm_min": 0.}}),
                "test-op: Roughing feeds and spindle speed must be positive.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": -1.}}),
                "test-op: Roughing feeds and spindle speed must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": 0.}}),
                "test-op: Roughing feeds and spindle speed must be positive.",
            ),
            (
                json!({"calculated": {"max_engagement_pct": "bad"}}),
                "test-op: max engagement must be greater than zero and at most 100 percent",
            ),
            (
                json!({"calculated": {"max_engagement_pct": 0.}}),
                "test-op: max engagement must be greater than zero and at most 100 percent",
            ),
            (
                json!({"calculated": {"max_engagement_pct": 101.}}),
                "test-op: max engagement must be greater than zero and at most 100 percent",
            ),
            (
                json!({"calculated": {"cut_direction": "unknown"}}),
                "test-op: Roughing cut direction must be climb or conventional.",
            ),
            (
                json!({"calculated": {"stepdown_mm": "bad"}}),
                "test-op: Roughing requires a finite stepdown_mm.",
            ),
            (
                json!({"calculated": {"stepover_mm": "bad"}}),
                "test-op: Roughing requires a finite stepover_mm.",
            ),
            (
                json!({"calculated": {"radial_allowance_mm": "bad"}}),
                "test-op: Roughing requires a finite radial_allowance_mm.",
            ),
            (
                json!({"calculated": {"bottom_allowance_mm": "bad"}}),
                "test-op: Roughing requires a finite bottom_allowance_mm.",
            ),
            (
                json!({"overrides": {"containment": "bad"}}),
                "test-op: Roughing containment requires selected pocket features or floor faces.",
            ),
            (
                json!({"calculated": {"strategy": "unknown"}}),
                "test-op: Select adaptive roughing or pocket clearing.",
            ),
            (
                json!({"calculated": {"clearance_z_mm": "bad"}}),
                "test-op: Roughing requires a finite clearance height.",
            ),
            (
                json!({"params": {"clearance_z_mm": {"value": "bad"}}}),
                "test-op: Roughing requires a finite clearance height.",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op: Roughing requires a finite clearance height.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: Roughing requires a finite feed_mm_min.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0., "spindle_rpm": "bad"}}),
                "test-op: Roughing requires a finite spindle_rpm.",
            ),
            (
                json!({
                    "params": {"feed_mm_min": {"value": null}},
                    "overrides": {"feed_mm_min": 100., "spindle_rpm": "bad"},
                }),
                "test-op: Roughing requires a finite feed_mm_min.",
            ),
        ],
    );
}

#[test]
fn adaptive_roughing_parameter_errors() {
    let strategy = "automatic";
    assert_roughing_parameter_errors(strategy, &Value::Null);
    let baseline = roughing_parameter_baseline(strategy);
    assert_param_errors(
        &ParameterFixture { has_tool: true },
        &Value::Null,
        &baseline,
        &[(
            json!({"overrides": {(crate::operation_targets::WORKBENCH_TARGETS): "bad"}}),
            "test-op: Selected roughing targets require a resolved floor footprint.",
        )],
    );
    assert_param_errors(
        &ParameterFixture { has_tool: true },
        &json!({"roughing_bores": [{"radius": 2.}]}),
        &baseline,
        &[
            (
                json!({"calculated": {"radial_allowance_mm": "bad", "floor_z_mm": "bad"}}),
                "test-op: Roughing requires a finite radial_allowance_mm.",
            ),
            (
                json!({"calculated": {"radial_allowance_mm": 0.5, "floor_z_mm": "bad"}}),
                "test-op: The selected tool cannot fit the picked Ø4 mm bore with the programmed radial allowance. Select a smaller tool or reduce the allowance.",
            ),
        ],
    );
    assert_param_errors(
        &ParameterFixture { has_tool: false },
        &Value::Null,
        &baseline,
        &[
            (
                json!({"calculated": {"notes": [false], "feed_mm_min": "bad"}}),
                "test-op: Select a roughing tool or resolve the operation's cutting data.",
            ),
            (
                json!({"calculated": {"notes": ["No roughing tool fits."], "feed_mm_min": "bad"}}),
                "test-op: No roughing tool fits.",
            ),
        ],
    );
}

#[test]
fn offset_roughing_parameter_errors() {
    assert_roughing_parameter_errors("offset", &Value::Null);
}

#[test]
fn generated_rest_roughing_parameter_errors() {
    let region = Region2::rectangle(Point2::ZERO, Point2::splat(5.0)).unwrap();
    assert_roughing_parameter_errors(
        "automatic",
        &json!({"generated_rest": true, "roughing_region": region}),
    );
}

pub(super) struct ClosedEdges<'a>(pub(super) &'a dyn LevelFamily);

impl LevelFamily for ClosedEdges<'_> {
    fn uses_chart_lift(&self) -> bool {
        self.0.uses_chart_lift()
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.0.levels(ctx, params)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let mut section = self.0.section(ctx, level, params)?;
        for edge in &mut section.edges {
            edge.kind = EdgeKind::Closed;
        }
        Ok(section)
    }
}

#[test]
#[ignore = "WP-22 full mold plan with the stock-edge classifications mutated"]
fn roughing_mold_all_closed_fails_air_entry_and_orbit_checks() {
    let part = analyse_step(include_bytes!("../../../../../cam/samples/mold.step")).unwrap();
    let (mut job, id) = sample_job("mold", &part);
    let mut registry = NextRegistry::default();
    registry.register(
        "roughing",
        super::Planner {
            close_stock_edges: true,
        },
    );
    let mut planner = Planner::default();
    let planned = planner
        .plan_preview_with_registry(&part, job.clone(), &registry)
        .unwrap();
    let failure = registry.plan_operation(&planned, &id).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("(Pattern) — No load-bounded roughing pass reaches material"),
        "{failure}",
    );

    // The full schedule refuses the exterior-only floor. Limit the same
    // mold and classifier mutation to the top two steps to replay its
    // enclosed-style entry on the exterior component before that refusal.
    let operation = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    let stepdown = parameter(operation, "stepdown_mm").unwrap();
    let bottom = parameter(operation, "bottom_allowance_mm")
        .unwrap_or(job.prefs.finish_allowance.values().1);
    operation
        .overrides
        .insert("stepdown_mm".into(), json!(stepdown));
    operation
        .overrides
        .insert("floor_z_mm".into(), json!(-2.0 * stepdown - bottom));
    let planned = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let path = registry.plan_operation(&planned, &id).unwrap();
    let levels = oracles::cut_levels(path);
    let geometry = oracles::geometry(&planned.job, operation, stock, path, &levels, 6.0, true);
    eprintln!(
        "Mold closed-edge mutation: {} side orbits, first cut air gap {:?}, {:?}",
        geometry.side_orbits, geometry.min_first_air_mm, geometry.failures,
    );
    assert_eq!(levels.len(), 2, "{levels:?}");
    assert!(geometry.min_first_air_mm.is_some_and(|gap| gap < 6.0));
    assert!(geometry.side_orbits > 0, "{:?}", geometry.failures);
}

#[test]
#[ignore = "STEP roughing plan, wall-clock limit and volumetric posted replay"]
fn roughing_sample_bracket() {
    check_sample(
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
        3.0,
        false,
    );
}

#[test]
#[ignore = "STEP roughing plan, wall-clock limit and volumetric posted replay"]
fn roughing_sample_manifold() {
    check_sample(
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
        3.0,
        false,
    );
}

#[test]
#[ignore = "STEP roughing plan, wall-clock limit and volumetric posted replay"]
fn roughing_sample_mold() {
    check_sample(
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
        5.0,
        false,
    );
}

#[test]
#[ignore = "mold fit trial with complete independent posted replay"]
fn roughing_mold_polyline_fit_trial() {
    check_sample(
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
        5.0,
        true,
    );
}

#[test]
#[ignore = "cold mold plan and adaptive stock commit profile"]
fn roughing_mold_stock_commit() {
    let part = analyse_step(include_bytes!("../../../../../cam/samples/mold.step")).unwrap();
    let (job, id) = sample_job("mold", &part);
    let planned = Planner::default()
        .plan_with_final_stock(&part, job)
        .unwrap();
    let stock = planned.committed_stock().expect("mold roughing committed");
    let record = stock.last_commit().unwrap();
    assert_eq!(record.op.0, id);
    assert!(record.collisions.is_empty());
    assert!(record.removed_mm3 > 0.0);
    eprintln!(
        "WP-22 mold committed {} moves, {:.6} mm³ removed",
        record.move_count, record.removed_mm3,
    );
}

#[test]
#[ignore = "cold mold planning and posting in independent one- and four-thread processes"]
fn roughing_mold_bytes_by_thread_count() {
    const WORKER: &str = "CHIPWISE_WP22_MOLD_DETERMINISM_WORKER";
    const DIGEST_PREFIX: &str = "WP-22 digests ";
    if std::env::var_os(WORKER).is_some() {
        let sample = "mold";
        let part = analyse_step(include_bytes!("../../../../../cam/samples/mold.step")).unwrap();
        let (job, id) = sample_job(sample, &part);
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let path = NextRegistry::production()
            .plan_operation(&planned, &id)
            .unwrap();
        let operation = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        let (_, posted) = post_sample(&part, &planned, operation, path).unwrap();
        println!(
            "{DIGEST_PREFIX}{:x} {:x}",
            Sha256::digest(serde_json::to_vec(path).unwrap()),
            Sha256::digest(posted.program.text),
        );
        return;
    }
    // Cargo can replace the test executable during either cold plan. Keep
    // both children on the same inode even when another check rebuilds it.
    let executable = std::env::current_exe().unwrap();
    let pinned = executable.with_file_name(format!(".wp22-determinism-{}", std::process::id()));
    fs::hard_link(executable, &pinned).unwrap();
    let digests = |threads: &str| {
        let output = Command::new(&pinned)
            .args([
                "engine::roughing::tests::roughing_mold_bytes_by_thread_count",
                "--ignored",
                "--exact",
                "--nocapture",
            ])
            .env(WORKER, "1")
            .env("RAYON_NUM_THREADS", threads)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success(),
            "mold planning with {threads} threads failed\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr),
        );
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(DIGEST_PREFIX))
            .unwrap()
            .to_owned()
    };
    let single = digests("1");
    let parallel = digests("4");
    fs::remove_file(pinned).unwrap();
    assert_eq!(single, parallel);
}

fn check_sample(sample: &str, step: &[u8], limit_s: f64, fit_trial: bool) {
    let mold = sample == "mold";
    let part = analyse_step(step).unwrap();
    let (job, id) = sample_job(sample, &part);

    let output = output_dir(if fit_trial { "mold-fit-trial" } else { sample });
    // Keep the job and refused-operation diagnostics available even when
    // a sample cannot yet produce a path.
    write_job(&output, sample, &job);
    let mut reference_digest = None;
    let (planned, timings) = cold_plan_trials(
        &format!("WP-22 {sample}:"),
        || Planner::default().plan_preview(&part, job.clone()).unwrap(),
        |planned| {
            let digest = Sha256::digest(serde_json::to_vec(planned).unwrap());
            assert_eq!(
                *reference_digest.get_or_insert(digest),
                digest,
                "{sample}: cold planning trials produced different plans",
            );
        },
    );
    let plan_s = timings.min_s;
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id);
    let op_ms = outcome
        .and_then(|outcome| outcome.planning)
        .map(|planning| planning.time_ms);
    let plan_bytes = serde_json::to_vec(&planned).unwrap();
    let digest = format!("{:x}", Sha256::digest(&plan_bytes));
    eprintln!(
        "WP-22 {sample}: cold plan {plan_s:.3} s min, {:.3} s median, {:?} s with {} workers, roughing {op_ms:?} ms, plan SHA-256 {digest}",
        timings.median_s, timings.trials_s, timings.rayon_threads,
    );
    fs::write(output.join("plan.json"), plan_bytes).unwrap();

    let record_failure = |stage: &str, message: String| -> ! {
        let summary = json!({
            "case":sample,
            "plan_seconds":plan_s,
            "plan_seconds_limit":limit_s,
            "plan_timing":timings,
            "operation_ms":op_ms,
            "plan_sha256":digest,
            "plan_complete": stage != "planning",
            "failure_stage": stage,
            "failures":[message],
        });
        fs::write(
            output.join("summary.json"),
            serde_json::to_vec_pretty(&summary).unwrap(),
        )
        .unwrap();
        panic!("{sample} {stage}: {message}");
    };
    let raw = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_or_else(|error| record_failure("planning", error.to_string()));
    assert!(
        planned.export.eligible,
        "{sample}: {:?}",
        planned.export.blocking_reasons
    );
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let budget = ToleranceBudget::finishing()
        .scaled_to(planned.job.finish_tolerance_mm)
        .unwrap();
    let fitted = fit_trial
        .then(|| oracles::fit_sample_cuts(raw, &part, &planned.job, operation, stock, budget));
    let path = fitted.as_ref().map_or(raw, |(path, _)| path);
    let raw_blocks = oracles::canonical_point_count(raw) - 1;
    if fit_trial {
        eprintln!(
            "WP-22 {sample} fit trial: {raw_blocks} raw blocks, {} trial blocks",
            oracles::canonical_point_count(path) - 1,
        );
        assert!(oracles::canonical_point_count(path) - 1 < raw_blocks);
        fs::write(
            output.join("fitted-path.json"),
            serde_json::to_vec(path).unwrap(),
        )
        .unwrap();
    }
    path.validate(&ValidateOptions {
        budget,
        ..ValidateOptions::default()
    })
    .unwrap_or_else(|errors| record_failure("validation", format!("{errors:?}")));
    let edges = oracles::cut_levels(path);
    if mold {
        oracles::write_level_plots(&output, path, &edges, stock);
    }
    let (case, posted) = post_sample(&part, &planned, operation, path)
        .unwrap_or_else(|error| record_failure("lowering and posting", error.to_string()));
    let mut moves = posted.lowered.moves();
    assert_ne!(
        moves.next().unwrap().feed,
        chipwise_toolpath::Feed::Rapid,
        "the first block runs from the controller's tool-change position"
    );
    assert!(moves.any(|motion| motion.feed == chipwise_toolpath::Feed::Rapid));
    let text = &posted.program.text;
    assert!(text.contains("M3") && !posted.program.decoded_moves.is_empty());
    fs::write(output.join(format!("{sample}.ngc")), text).unwrap();
    assert_setup_sheet(
        &output,
        &planned,
        sample,
        operation,
        case.tools[0].number(),
        &posted,
    );
    write_job(&output, sample, &planned.job);

    let replay = posted
        .replay(&case, REPLAY_SPACING)
        .unwrap_or_else(|error| record_failure("posted replay", error.to_string()));
    let cycle_split = CycleSplit::measure(&replay);
    let mut metrics = replay
        .measure(&case, REPLAY_SPACING)
        .unwrap_or_else(|error| record_failure("posted measurement", error.to_string()));
    metrics.point_count = Some(oracles::canonical_point_count(path));
    let tool = case.tools[0].simulator().unwrap();

    let mut gates = standard_gates(&case, &metrics)
        .into_iter()
        .chain(replay.fidelity_gates)
        .collect::<Vec<_>>();
    // Like every plan budget, the wall-clock gate applies only in budget runs
    // (scripts/timing.sh), so paired timing can rerun the test with it off.
    if !fit_trial && chipwise_camcheck::benchmark::enforce_plan_budget() {
        gates.push(Gate::at_most(
            "planning-time",
            "plan_seconds",
            Some(plan_s),
            limit_s,
            None,
        ));
    }
    let mut failures = gates
        .iter()
        .filter(|gate| !gate.pass)
        .map(|gate| format!("{gate:?}"))
        .collect::<Vec<_>>();
    if mold && (tool.diameter - 12.0).abs() > 1e-8 {
        failures.push(format!(
            "mold fixture needs a 12 mm tool, resolved {}",
            tool.diameter
        ));
    }
    let geometry = oracles::geometry(
        &planned.job,
        operation,
        stock,
        path,
        &edges,
        tool.diameter / 2.0,
        mold,
    );
    failures.extend(geometry.failures.iter().cloned());
    let cap_pct = parameter(operation, "max_engagement_pct")
        .or(planned.job.prefs.max_engagement_pct)
        .unwrap_or(15.0);
    let target = (1.0 - 2.0 * cap_pct / 100.0).acos().to_degrees();
    let engagement = oracles::engagement(
        &case,
        &tool,
        &replay.sweep.motion,
        &replay.physical_lines,
        stock,
        target,
        MaterialSide::for_milling(
            super::CUT_DIRECTION.decode(super::parameter(operation, &super::CUT_DIRECTION))
                != Some("conventional"),
            SpindleDirection::Cw,
        ),
    );
    metrics.engagement_max_deg = Some(engagement.max_deg);
    metrics.engagement_p95_deg = Some(engagement.p95_deg);
    metrics.air_cut_fraction = Some(engagement.air_cut_fraction);
    fs::write(
        output.join("posted-metrics.json"),
        serde_json::to_vec_pretty(&metrics).unwrap(),
    )
    .unwrap();
    let limit = target * 1.10;
    gates.push(Gate::at_most(
        "engagement",
        "engagement_max_deg",
        (engagement.samples > 0).then_some(engagement.max_deg),
        limit,
        None,
    ));
    if engagement.max_deg > limit {
        failures.push(format!(
            "engagement {:.2}° exceeds {:.2}° at NC line {:?}",
            engagement.max_deg, limit, engagement.worst_line
        ));
    }
    if engagement.samples == 0 {
        failures.push("posted replay measured no cutting engagement samples".into());
    }
    let wall = if mold {
        let wall = oracles::mold_wall(&part, &planned.job, operation, stock, &edges, &engagement);
        failures.extend(wall.failures.iter().cloned());
        Some(wall)
    } else {
        None
    };
    let coverage =
        oracles::sample_coverage(&case, operation, &planned.job, &replay.sweep.simulation);
    let shelf_stock =
        oracles::shelf_stock(sample, &planned.job, operation, &replay.sweep.simulation);
    if !shelf_stock.pass {
        failures.push(format!("{shelf_stock:?}"));
    }
    gates.push(shelf_stock);
    let allowance = parameter(operation, "radial_allowance_mm")
        .unwrap_or(planned.job.prefs.finish_allowance.values().0);
    let efficiency = efficiency::Efficiency::measure(
        &replay.sweep,
        &chipwise_geom::Bvh::new(&case.part),
        stock,
        tool.diameter / 2.0,
        allowance,
        &engagement.load_by_move,
    );
    let bores = bore_stock::measure(&part, &case, &replay.sweep, &tool);
    for bore in &bores {
        for gate in bore.gates(allowance) {
            if !gate.pass {
                failures.push(format!("{gate:?}"));
            }
            gates.push(gate);
        }
    }
    let cavity = mold.then(|| {
        oracles::mold_cavity_coverage(
            &case,
            operation,
            &planned.job,
            &replay.sweep.simulation,
            REPLAY_SPACING,
            tool.diameter / 2.0,
        )
    });
    if let Some(cavity) = &cavity {
        if !cavity.gate.pass {
            failures.push(format!("{:?}", cavity.gate));
        }
        gates.push(cavity.gate.clone());
    }
    eprintln!(
        "WP-22 {sample}: {} levels, {} motions, peak {:.2}°, p95 {:.2}°, aim {:.2}°, {} lifts ({:.2} s), {} small orbits in the side band, {:.3} mm gouge, {} collisions",
        edges.len(),
        replay.sweep.motion.moves.len(),
        engagement.max_deg,
        engagement.p95_deg,
        target,
        engagement.lifts,
        engagement.lift_time_s,
        geometry.side_orbits,
        metrics.gouge_max_mm,
        metrics.collisions.len(),
    );
    // The sample regression ceilings allow roughly twice the first measured
    // lift count and decoded time per case.
    let (lift_limit, lift_time_limit_s) = match sample {
        "bracket" => (20.0, 4.5),
        "manifold" => (42.0, 12.5),
        "mold" => (18.0, 4.0),
        _ => unreachable!("unknown WP-22 sample"),
    };
    // Intermediate shelf cuts have a lower axial engagement than bulk cuts.
    // Both MRR gates include this work. See the STEP roughing sample notes in
    // cam/acceptance/metrics/README.md for the measured rebaseline.
    let (light_cut_limit, cutting_mrr_floor, cycle_mrr_floor) = match sample {
        "bracket" => (0.32, 3_650.0, 1_900.0),
        "manifold" => (0.37, 2_500.0, 1_620.0),
        "mold" => (0.27, 3_400.0, 2_050.0),
        _ => unreachable!("unknown WP-22 sample"),
    };
    let quality = [
        Gate::at_most(
            "lifts",
            "lift_count",
            Some(engagement.lifts as f64),
            lift_limit,
            None,
        ),
        Gate::at_most(
            "lift-time",
            "lift_time_s",
            Some(engagement.lift_time_s),
            lift_time_limit_s,
            None,
        ),
        engagement.cutting_quality.air_gate(0.20),
        engagement.cutting_quality.air_distance_gate(0.20),
        engagement.cutting_quality.direction_gate(),
        engagement.cutting_quality.link_gate(),
        Gate::at_most(
            "light-cutting-time",
            "below_50_cut_time_fraction",
            efficiency.below_50_cut_time_fraction,
            light_cut_limit,
            None,
        ),
        Gate::at_least(
            "cutting-mrr",
            "cutting_mrr_mm3_min",
            efficiency.cutting_mrr_mm3_min,
            cutting_mrr_floor,
            None,
        ),
        Gate::at_least(
            "cycle-mrr",
            "cycle_mrr_mm3_min",
            efficiency.cycle_mrr_mm3_min,
            cycle_mrr_floor,
            None,
        ),
        Gate::at_most(
            "engagement-p95-error",
            "engagement_p95_absolute_error_deg",
            Some((engagement.p95_deg - target).abs()),
            5.0,
            None,
        ),
        Gate::at_most(
            "engagement-mean-error",
            "engagement_mean_absolute_error_deg",
            Some(engagement.mean_abs_error_deg),
            25.0,
            None,
        ),
    ];
    failures.extend(
        quality
            .iter()
            .filter(|gate| !gate.pass)
            .map(|gate| format!("{gate:?}")),
    );
    gates.extend(quality);
    let summary = json!({
        "case":sample,
        "plan_seconds":plan_s,
        "plan_seconds_limit": limit_s,
        "plan_timing":timings,
        "operation_ms":op_ms,
        "plan_sha256":digest,
        "posted_bytes":text.len(),
        "gouge_max_mm":metrics.gouge_max_mm,
        "collisions":metrics.collisions.len(),
        "removed_volume_mm3":metrics.removed_volume_mm3,
        "cycle_time_s":metrics.cycle_time_s,
        "cycle_split":cycle_split,
        "sweep_move_count":metrics.sweep_move_count,
        "canonical_motion_blocks":oracles::canonical_point_count(path) - 1,
        "raw_canonical_motion_blocks":raw_blocks,
        "fit_rejected_runs_outside_centre_domain":fitted.as_ref().map(|(_, rejected)| rejected),
        "levels_mm":edges,
        "stepdown_mm":parameter(operation, "stepdown_mm"),
        "cutter_radius_mm":tool.diameter / 2.0,
        "geometry":geometry,
        "engagement":engagement,
        "efficiency":efficiency,
        "engagement_deg_target":target,
        "engagement_deg_limit":limit,
        "wall":wall,
        "cavity":cavity,
        "coverage":coverage,
        "bores":bores,
        "gates":gates,
        "failures":failures,
    });
    fs::write(
        output.join("summary.json"),
        serde_json::to_vec_pretty(&summary).unwrap(),
    )
    .unwrap();
    if fit_trial {
        eprintln!("WP-22 {sample} fit trial gates: {failures:#?}");
    } else {
        assert!(failures.is_empty(), "{sample}:\n{}", failures.join("\n"));
    }
}

fn sample_job(sample: &str, part: &Part) -> (Job, String) {
    let mut job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    job.step.filename = format!("{sample}.step");
    if sample == "mold" {
        // The open-edge acceptance blank and vise from the WP-22 brief.
        job.setups[0].fixture = Some(SetupFixture::Vise);
        job.stock = Stock::Offsets {
            min: [2.0, 2.0, 0.0],
            max: [2.0, 2.0, 2.0],
        };
    }
    let mut job = Planner::default()
        .plan_preview_with_registry(part, job, &NextRegistry::default())
        .unwrap()
        .job;
    let id = job
        .operations
        .iter()
        .find(|op| op.kind == "roughing")
        .unwrap_or_else(|| panic!("No default roughing operation on {sample}"))
        .id
        .clone();
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }
    (job, id)
}

fn parameter(operation: &Operation, key: &str) -> Option<f64> {
    operation.params[key]["value"]
        .as_f64()
        .or_else(|| {
            operation
                .overrides
                .get(key)
                .and_then(serde_json::Value::as_f64)
        })
        .or_else(|| operation.calculated.as_ref()?.get(key)?.as_f64())
}

fn post_sample(
    part: &Part,
    planned: &Planned,
    operation: &Operation,
    path: &Toolpath,
) -> Result<(Case, PostedCase), chipwise_camcheck::Error> {
    let setup = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == operation.setup)
        .unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mesh = environment::part_mesh(part).unwrap();
    let mut case = Case::from_mesh(
        "wp22/adaptive-sample",
        &planned.job.step.filename,
        mesh,
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = environment::fixture_meshes(setup, &[&operation.id])
        .unwrap()
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == operation.setup)
        .unwrap();
    case.operations.push(chipwise_camcheck::Operation {
        path: path.clone(),
        allowance_mm: program.allowances[&path.op.0],
        target_faces: Vec::new(),
    });

    let library =
        environment::import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let definition = environment::tool_definition(&library, operation, &path.tool.0).unwrap();
    case.tools.push(ToolDefinition {
        tool_number: definition.number.unwrap(),
        holder: library.holder_for(&definition).cloned(),
        definition,
    });
    let mount = environment::setup_mount(setup).unwrap();
    let [a, b, _, x, d, e, _, y, g, h, _, z, ..] = mount.work_from_part;
    case.transforms.push(NamedTransform {
        name: "sample".into(),
        rigid: Rigid::from_axes(
            Vec3::new(x, y, z),
            Unit3::new(Vec3::new(a, d, g)).unwrap(),
            Unit3::new(Vec3::new(b, e, h)).unwrap(),
            1e-8,
        )
        .unwrap(),
    });
    let options = L4Options {
        machine: "xyz",
        dialect: "linuxcnc-tcp",
        setup: Some("sample"),
        native_splines: false,
    };
    let posted = post_case(&case, options)?;
    Ok((case, posted))
}

fn assert_setup_sheet(
    output: &Path,
    planned: &Planned,
    sample: &str,
    op: &Operation,
    number: u32,
    posted: &PostedCase,
) {
    let file = format!("{sample}.ngc");
    let program = &posted.program;
    let first = program.decoded_moves.first().unwrap().line;
    let last = program.decoded_moves.last().unwrap().line;
    let input = json!({
        "job": {"file": {"name": planned.job.step.filename, "sha256": planned.job.step.sha256},
            "setups": [{"id":op.setup, "wcs":"G54", "ops":[{
                "id":op.id, "name":op.name, "kind":op.kind, "status":op.status,
                "enabled":op.enabled, "toolId":op.tool_ids[0], "toolNumber":number, "params":op.params,
            }]}]},
        "post": {"files":[{"name":file, "setup":op.setup, "lines":program.text.lines().count(), "bytes":program.text.len()}],
            "sections":[{"op":op.id, "setup":op.setup, "file":file, "startLine":first, "endLine":last, "toolNumbers":[number]}]},
        "programs": {(file):program.text},
    });
    let sheet = chipwise_report::build_model(&serde_json::from_value(input).unwrap());
    assert_eq!(sheet.total_ops, 1);
    let text = chipwise_report::render_text(&sheet);
    assert!(text.contains(&op.name));
    fs::write(output.join("setup-sheet.txt"), text).unwrap();
}

fn output_dir(sample: &str) -> PathBuf {
    let target = option_env!("CARGO_TARGET_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"),
        PathBuf::from,
    );
    let output = target.join("wp22").join(sample);
    fs::create_dir_all(&output).unwrap();
    output
}

fn write_job(output: &Path, sample: &str, job: &Job) {
    let stock = match job.stock {
        Stock::Offsets { min, max } => json!({
            "mode":"offset", "sides":min[0], "top":max[2], "bottom":min[2],
        }),
        _ => panic!("The WP-22 samples use offset stock."),
    };
    let file = json!({"name":job.step.filename, "sha256":job.step.sha256});
    let envelope = json!({
        "format":"chipwise-workbench", "version":1, "file":file, "sample":sample,
        "job": {
            "engine":job,
            "settings": {
                "material":job.material, "machine":{"profileId":job.machine},
                "post":job.postprocessor, "coolant":job.coolant, "wcs":"G54",
                "origin":{"x":"min", "y":"min", "z":"stockTop"},
                "stock":stock,
                "prefs":job.prefs, "tools":job.tools,
                "simulation":{"tolerance":job.finish_tolerance_mm},
            },
            "fixtures":{"items":[]},
        },
    });
    fs::write(
        output.join(format!("{sample}-roughing.chipwise.json")),
        serde_json::to_vec_pretty(&envelope).unwrap(),
    )
    .unwrap();
}

#[test]
fn adaptive_clears_only_a_picked_pocket() {
    // Picking a recognised pocket for adaptive clearing must be accepted and
    // must keep every cut beside that pocket (trial goal-r1 B5).
    let part = analyse_step(include_bytes!("../../../../../cam/samples/bracket.step")).unwrap();
    let (mut job, rough) = sample_job("bracket", &part);
    let setup = job
        .operations
        .iter()
        .find(|op| op.id == rough)
        .unwrap()
        .setup
        .clone();
    // The open pocket at part X -60..-29, Y -6..6, 12 mm wide.
    let id = job
        .add_operation(
            "adaptive",
            &setup,
            crate::OperationTargets {
                features: vec!["pockets:4.8".into()],
                ..Default::default()
            },
            None,
            [("tool".to_string(), json!("em8"))].into_iter().collect(),
        )
        .unwrap();
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_or_else(|error| panic!("{error}"));
    let cuts: Vec<_> = oracles::moves(path)
        .filter(|motion| motion.kind == chipwise_toolpath::MoveKind::Cut)
        .map(|motion| motion.curve.end())
        .collect();
    let in_pocket = cuts
        .iter()
        .filter(|p| p.x > -60.0 && p.x < -29.0 && p.y.abs() < 6.0)
        .count();
    // Air entry can extend from the open end in negative X.
    let reach = 4.0 + 0.5;
    let stray: Vec<_> = cuts
        .iter()
        .filter(|p| p.x > -29.0 + reach || p.y.abs() > 6.0 + reach)
        .collect();
    assert!(in_pocket > 0, "no cuts inside the picked pocket");
    assert!(
        stray.is_empty(),
        "{} cuts away from the pocket, first {:?}",
        stray.len(),
        stray.first()
    );
}

#[test]
fn prepared_roughing_seeds_local_stock_only_when_opted_in() {
    use chipwise_camcore::{
        link::{OrderingMode, StockLinking},
        pattern::{Pass, Pattern},
        pipeline::{OpInput, PlanErrorKind, Stage},
    };

    struct StockProbe(bool);
    impl Pattern for StockProbe {
        fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            use chipwise_stockview::{CommitOptions, StockError, ToolTable};
            use chipwise_toolpath::ToolId;

            // The analytic blank rejects any attempt to replay. A dexel
            // snapshot reaches tool validation on this intentionally empty probe.
            let replay = ctx.stock.unwrap().commit(
                &Toolpath {
                    op: ctx.op.clone(),
                    tool: ToolId("stock-probe".into()),
                    spans: Vec::new(),
                    tolerance: Default::default(),
                },
                &ToolTable::default(),
                CommitOptions::default(),
            );
            assert!(matches!(
                (self.0, replay),
                (false, Err(StockError::AnalyticCommit)) | (true, Err(StockError::UnknownTool(_)))
            ));
            Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                "Initial stock probe complete",
            ))
        }
    }
    impl NextPlanner for StockProbe {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            super::Planner::default().plan(input, &|op, mut options| {
                options.ordering = OrderingMode::AsPrepared;
                options.stock_linking = StockLinking::Rolling;
                options.prepared_roughing = self.0;
                chain(
                    &OpInput {
                        pattern: self,
                        ..op.clone()
                    },
                    options,
                )
            })
        }
    }

    let part = analyse_step(include_bytes!("../../../../../cam/samples/bracket.step")).unwrap();
    let (job, id) = sample_job("stock-probe", &part);
    for enabled in [false, true] {
        let mut registry = NextRegistry::default();
        registry.register(crate::engine::spec::targets::ROUGHING, StockProbe(enabled));
        let planned = Planner::default()
            .plan_preview_with_registry(&part, job.clone(), &registry)
            .unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id)
            .unwrap();
        assert!(
            outcome["reason"]
                .as_str()
                .unwrap()
                .contains("Initial stock probe complete")
        );
    }
}
