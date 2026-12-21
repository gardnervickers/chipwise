//! Shared runner for the CLI, strategy tests, and integration consumers.

use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::{
    Case, Error,
    gate::{DEFAULT_SPACING_FACTOR, Gate, Threshold, standard_gates, validation_gate},
    metrics::{self, Metrics, ValidationFinding},
    mutation::run_mutations,
    posted::{self, L4Options, PostedCase},
    report::{CaseReport, REPORT_VERSION, Timing, TransformReport, quantize},
    sweep::{Level, posted as posted_sweep, sweep},
};

/// Standard oracle tiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Coarse coupons and registered mutations.
    #[default]
    Fast,
    /// Finer coupons and mutations, plus registered rigid replays.
    Full,
}

impl Tier {
    /// Requested stock sampling pitch in mm.
    pub const fn spacing_mm(self) -> f64 {
        match self {
            Self::Fast => 0.18,
            Self::Full => 0.08,
        }
    }
}

/// Oracle selection, baseline options and optional planner measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunOptions {
    /// Replay tier.
    pub tier: Tier,
    /// Verification level.
    pub level: Level,
    /// Optional positive pitch in mm, overriding the tier and case default.
    pub spacing_mm: Option<f64>,
    /// Prove each declared mutation in the reference setup.
    pub run_mutations: bool,
    /// Include wall-clock evidence in a separate timing object.
    pub include_timing: bool,
    /// Optional elapsed planning time in seconds.
    pub plan_time_s: Option<f64>,
    /// Optional planner point count.
    pub point_count: Option<usize>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            tier: Tier::Fast,
            level: Level::L3,
            spacing_mm: None,
            run_mutations: true,
            include_timing: false,
            plan_time_s: None,
            point_count: None,
        }
    }
}

#[derive(Clone, Copy)]
struct PostedRun<'a> {
    l4: L4Options<'a>,
    include_engagement: bool,
}

struct Evaluation {
    metrics: Option<Metrics>,
    validation: Vec<ValidationFinding>,
    gates: Vec<Gate>,
    sim_time_s: Option<f64>,
}

/// Run canonical validation, replay, standard gates, and configured proofs.
///
/// A rejected path is a report. Setup and simulator failures are execution
/// errors. Mutations that cannot be evaluated are recorded as failed proofs.
pub fn run_case(case: &Case, options: &RunOptions) -> Result<CaseReport, Error> {
    if options.level == Level::L4 {
        return Err(Error::LevelUnavailable);
    }
    run(case, options, None)
}

/// Run posted L4 verification and collect detailed engagement evidence.
pub fn run_case_with_l4(
    case: &Case,
    options: &RunOptions,
    l4: L4Options<'_>,
) -> Result<CaseReport, Error> {
    run_posted(case, options, l4, true)
}

/// Run posted L4 verification with all gates and configured proofs.
///
/// Engagement statistics and witnesses are left absent. Call
/// [`run_case_with_l4`] when the consumer needs a full report.
pub fn check_case_with_l4(
    case: &Case,
    options: &RunOptions,
    l4: L4Options<'_>,
) -> Result<CaseReport, Error> {
    run_posted(case, options, l4, false)
}

fn run_posted(
    case: &Case,
    options: &RunOptions,
    l4: L4Options<'_>,
    include_engagement: bool,
) -> Result<CaseReport, Error> {
    let options = RunOptions {
        level: Level::L4,
        ..*options
    };
    run(
        case,
        &options,
        Some(PostedRun {
            l4,
            include_engagement,
        }),
    )
}

fn run(case: &Case, options: &RunOptions, l4: Option<PostedRun<'_>>) -> Result<CaseReport, Error> {
    let default_spacing = options.tier.spacing_mm();
    let spacing = options.spacing_mm.unwrap_or(match options.tier {
        Tier::Fast => case.fast_replay_spacing_mm.unwrap_or(default_spacing),
        Tier::Full => case.full_replay_spacing_mm.unwrap_or(default_spacing),
    });
    if !spacing.is_finite()
        || spacing <= 0.0
        || options
            .plan_time_s
            .is_some_and(|t| !t.is_finite() || t < 0.0)
    {
        return Err(Error::Invalid(
            "expected positive spacing and nonnegative planning time".into(),
        ));
    }
    let start = Instant::now();
    let reference = evaluate(case, options, spacing, l4, None, true)?;
    let reference_pass = reference.gates.iter().all(|g| g.pass);
    let mutations = if options.run_mutations {
        let mut results = run_mutations(case, |mutated| {
            Ok(evaluate(mutated, options, spacing, l4, None, false)?.gates)
        });
        if !reference_pass {
            for result in &mut results {
                result.passed = false;
                if result.error.is_none() {
                    result.error = Some("Reference gates failed before mutation".into());
                }
            }
        }
        results
    } else {
        Vec::new()
    };
    let mut transforms = Vec::new();
    if options.tier == Tier::Full {
        for setup in &case.transforms {
            let mut evaluated = if l4.is_some() {
                match evaluate(case, options, spacing, l4, Some(setup.rigid), true) {
                    Ok(evaluated) => evaluated,
                    Err(Error::Lowering(message)) => {
                        // Use the existing gate shape so stable L3 report bytes and
                        // consumers of TransformReport keep the same contract.
                        transforms.push(TransformReport {
                            name: setup.name.clone(),
                            metrics: None,
                            gates: vec![Gate::at_least(
                                "rigid/lowering",
                                format!("Lowering failed: {message}"),
                                None,
                                1.0,
                                None,
                            )],
                            passed: false,
                        });
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                let transformed = case.transformed(&setup.rigid)?;
                evaluate(&transformed, options, spacing, None, None, true)?
            };
            let names_match = reference.gates.len() == evaluated.gates.len()
                && reference
                    .gates
                    .iter()
                    .zip(&evaluated.gates)
                    .all(|(a, b)| a.name == b.name && a.pass == b.pass);
            evaluated.gates.push(Gate::at_most(
                "rigid/gate-verdicts",
                "changed_gate_verdicts",
                Some(f64::from(!names_match)),
                0.0,
                None,
            ));
            if let (Some(a), Some(b)) = (&reference.metrics, &evaluated.metrics) {
                compare_scoped(case, a, b, spacing, &mut evaluated.gates);
            }
            transforms.push(TransformReport {
                name: setup.name.clone(),
                metrics: evaluated.metrics,
                passed: evaluated.gates.iter().all(|g| g.pass),
                gates: evaluated.gates,
            });
        }
    }
    let report = CaseReport {
        schema_version: REPORT_VERSION,
        case_id: case.id.clone(),
        tier: options.tier,
        level: options.level,
        spacing_mm: spacing,
        metrics: reference.metrics,
        validation: reference.validation,
        gates: reference.gates,
        passed: reference_pass
            && mutations.iter().all(|m| m.passed)
            && transforms.iter().all(|t| t.passed),
        mutations,
        transforms,
        timing: None,
    };
    let serialize_start = Instant::now();
    let mut report = quantize(&report)?;
    if std::env::var_os("CHIPWISE_PREVIEW_PROFILE").is_some_and(|value| value == "1") {
        eprintln!(
            "preview report serialization: {:.3} ms",
            serialize_start.elapsed().as_secs_f64() * 1000.0
        );
    }
    if options.include_timing || options.plan_time_s.is_some() {
        report.timing = Some(quantize(&Timing {
            plan_time_s: options.plan_time_s,
            sim_time_s: reference.sim_time_s,
            elapsed_s: start.elapsed().as_secs_f64(),
        })?);
    }
    Ok(report)
}

fn evaluate(
    case: &Case,
    options: &RunOptions,
    spacing: f64,
    l4: Option<PostedRun<'_>>,
    mounting: Option<chipwise_geom::Rigid<chipwise_geom::Part, chipwise_geom::Part>>,
    cross_check: bool,
) -> Result<Evaluation, Error> {
    let validation = metrics::validate(case)?;
    if !validation.is_empty() {
        return Ok(Evaluation {
            metrics: None,
            gates: vec![validation_gate(&validation)],
            validation,
            sim_time_s: None,
        });
    }
    let sim_start = Instant::now();
    if let Some(PostedRun {
        l4,
        include_engagement,
    }) = l4
    {
        let posted = if let Some(mounting) = mounting {
            posted::post_with_setup(case, l4, mounting)?
        } else {
            posted::post_case(case, l4)?
        };
        return evaluate_posted(
            case,
            options,
            spacing,
            cross_check,
            sim_start,
            &posted,
            include_engagement,
        );
    }
    let replay = sweep(case, options.level, spacing)?;
    let sim_time_s = Some(sim_start.elapsed().as_secs_f64());
    if std::env::var_os("CHIPWISE_PREVIEW_PROFILE").is_some_and(|value| value == "1") {
        eprintln!(
            "preview oracle replay: {:.3} ms",
            sim_start.elapsed().as_secs_f64() * 1000.0
        );
    }
    let metrics = metrics::measure(case, &replay, spacing, options.point_count)?;
    let gates = standard_gates(case, &metrics);
    Ok(Evaluation {
        metrics: Some(metrics),
        validation,
        gates,
        sim_time_s,
    })
}

fn evaluate_posted(
    case: &Case,
    options: &RunOptions,
    spacing: f64,
    cross_check: bool,
    start: Instant,
    posted: &PostedCase,
    include_engagement: bool,
) -> Result<Evaluation, Error> {
    let replay = posted.replay(case, spacing)?;
    let sim_time_s = Some(start.elapsed().as_secs_f64());
    let metrics = posted_sweep::measure(
        case,
        &replay,
        spacing,
        options.point_count,
        include_engagement,
    )?;
    let mut gates = standard_gates(case, &metrics);
    gates.extend(replay.fidelity_gates);
    if cross_check {
        gates.extend(posted_sweep::compare_stock(
            case, posted, &metrics, spacing,
        )?);
    }
    Ok(Evaluation {
        metrics: Some(metrics),
        validation: Vec::new(),
        gates,
        sim_time_s,
    })
}

fn compare_scoped(case: &Case, a: &Metrics, b: &Metrics, spacing: f64, gates: &mut Vec<Gate>) {
    let position = Threshold::with_spacing(0.0, DEFAULT_SPACING_FACTOR).limit(spacing);
    for op in &case.operations {
        let id = &op.path.op.0;
        for face in &op.target_faces {
            let (Some(a), Some(b)) = (
                a.per_operation.get(id).and_then(|m| m.faces.get(face)),
                b.per_operation.get(id).and_then(|m| m.faces.get(face)),
            ) else {
                continue;
            };
            let area: f64 = case.face_sets.get(face).map_or(0.0, |ids| {
                case.part
                    .face_of()
                    .iter()
                    .enumerate()
                    .filter(|(_, id)| ids.contains(id))
                    .filter_map(|(i, _)| case.part.triangle_area(i as u32))
                    .sum()
            });
            for (name, delta, limit) in [
                ("gouge_max_mm", b.gouge_max_mm - a.gouge_max_mm, position),
                (
                    "leftover_max_mm",
                    b.leftover_max_mm - a.leftover_max_mm,
                    position,
                ),
                (
                    "leftover_p95_mm",
                    b.leftover_p95_mm - a.leftover_p95_mm,
                    position,
                ),
                (
                    "gouge_volume_mm3",
                    b.gouge_volume_mm3 - a.gouge_volume_mm3,
                    position * area,
                ),
                (
                    "leftover_volume_mm3",
                    b.leftover_volume_mm3 - a.leftover_volume_mm3,
                    position * area,
                ),
            ] {
                gates.push(Gate::at_most(
                    format!("rigid/{id}/{face}/{name}"),
                    name,
                    Some(delta.abs()),
                    limit,
                    b.leftover_location.clone(),
                ));
            }
        }
    }
    for (face, reference) in &a.cusp_height_mm {
        let transformed = b.cusp_height_mm.get(face);
        for (name, before, after) in [
            (
                "cusp_max_mm",
                reference.max_mm,
                transformed.and_then(|stats| stats.max_mm),
            ),
            (
                "cusp_mean_mm",
                reference.mean_mm,
                transformed.and_then(|stats| stats.mean_mm),
            ),
        ] {
            if before.is_some() {
                gates.push(Gate::at_most(
                    format!("rigid/{face}/{name}"),
                    name,
                    before.zip(after).map(|(x, y)| (x - y).abs()),
                    position,
                    None,
                ));
            }
        }
    }
}
