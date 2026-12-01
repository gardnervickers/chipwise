//! Compose the requested direction, a collision proposal, the operation cone
//! and finally the machine projection. Callers re-locate and re-check the
//! final pose whenever a stage moved the axis.

use chipwise_contact::{LocateContact, LocateQuery, Locator};
use chipwise_geom::{Point3, Unit3, tolerance::ToleranceStage};

use crate::axis::{
    AxisCtx, AxisDecision, AxisEnv, AxisFreedom, AxisPriority, AxisRequest, PassPoint,
};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, Stage, orientation::slerp,
    policy_normal::ContactNormals, stats,
};

const ROUND_OFF_RAD: f64 = 1.0e-12;
const MAX_CONTACT_ITERATIONS: usize = 24;
pub(super) const CONTACT_CONVERGENCE_FRACTION: f64 = 0.125;

#[derive(Clone, Copy)]
pub(super) struct PolicySolution {
    pub axis: Unit3,
    pub selection: Selection,
    pub residual_mm: f64,
}

#[derive(Clone, Copy)]
pub(super) enum Solve {
    Converge(Option<Unit3>),
    Probe(Unit3),
    Resume {
        trial: PolicySolution,
        target_mm: f64,
    },
}

#[derive(Debug, Clone, Copy)]
pub(super) enum GuideCast {
    ToolAxis,
    Direction(Unit3),
    CheckOnly,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub decision: AxisDecision,
    pub request: AxisRequest,
    pub machine_error_rad: f64,
    pub exact_mm: f64,
}

pub(super) fn request(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    point: &PassPoint,
) -> Result<AxisRequest, PlanError> {
    stats::record(|work| work.axis_policy_queries += 1);
    job.policy.try_axis(point, &axis_ctx(env)).map_err(|error| {
        PlanError::new(
            &job.op,
            Stage::AxisPolicy,
            Some(point.guide),
            PlanErrorKind::InvalidInput,
            error.to_string(),
        )
    })
}

fn axis_ctx<'a>(env: &'a PlanEnv<'a>) -> AxisCtx<'a> {
    AxisCtx {
        cutter: env.assembly.cutter(),
        tolerance: &env.tolerance,
        env: Some(AxisEnv {
            part_bvh: env.part_bvh,
            scene: env.scene,
            admissible: env.admissible,
        }),
    }
}

pub(super) fn contact_floor(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    point: &PassPoint,
    axis: Unit3,
    projection: GuideCast,
) -> Result<(Point3, GuideCast), PlanError> {
    if !job.policy.controls_contact(env.assembly.cutter())
        || matches!(projection, GuideCast::CheckOnly)
    {
        return Ok((point.guide, projection));
    }
    stats::record(|work| work.policy_contact_seeds += 1);
    let seed = job
        .policy
        .contact_seed(point, &axis_ctx(env), axis)
        .map_err(|error| {
            PlanError::new(
                &job.op,
                Stage::AxisPolicy,
                Some(point.guide),
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        })?;
    Ok((
        seed.tip - seed.normal.get() * (env.tolerance.total() + job.allowance),
        GuideCast::Direction(seed.normal),
    ))
}

pub(super) fn select(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    point: Point3,
    request: AxisRequest,
    avoidance: Option<Unit3>,
) -> Result<Selection, PlanError> {
    let requested = request.desired;
    let after_collision = avoidance.unwrap_or(requested);
    let mut binding = if avoidance.is_some() {
        AxisPriority::CollisionAvoidance
    } else {
        AxisPriority::Primary
    };
    let share = env.tolerance.share(ToleranceStage::Orientation);
    let exact = request.freedom == AxisFreedom::Exact;
    let offset = |axis| displacement(env.assembly.reach(), requested.angle_to(&axis));
    let avoidance_mm = if exact { offset(after_collision) } else { 0.0 };
    if avoidance_mm > share {
        return Err(PlanError::new(
            &job.op,
            Stage::Clearance,
            Some(point),
            PlanErrorKind::CollisionUnresolved,
            "Avoiding the obstacle would move an exact tool axis outside its orientation allowance.",
        ));
    }
    let limited = if let Some(cone) = job.policy.tilt_limit() {
        let p = cone.project(after_collision);
        if !p.error_rad.is_finite() {
            return Err(PlanError::new(
                &job.op,
                Stage::AxisPolicy,
                Some(point),
                PlanErrorKind::InvalidInput,
                "Supply a valid operation tilt limit.",
            ));
        }
        if p.error_rad > ROUND_OFF_RAD {
            binding = AxisPriority::OperationTiltLimits;
            p.axis
        } else {
            after_collision
        }
    } else {
        after_collision
    };
    let projected = env.admissible.project(limited);
    let machine_error_rad = projected.error_rad;
    let final_axis = if machine_error_rad > ROUND_OFF_RAD {
        binding = AxisPriority::MachineLimits;
        projected.axis
    } else {
        limited
    };
    let error_rad = requested.angle_to(&final_axis);
    let limits_mm = if exact {
        offset(limited).max(offset(final_axis))
    } else {
        0.0
    };
    if !(0.0..=std::f64::consts::PI).contains(&machine_error_rad) || limits_mm > share {
        let error_rad = machine_error_rad
            .max(error_rad)
            .max(requested.angle_to(&limited));
        return Err(PlanError::new(
            &job.op,
            Stage::Admissibility,
            Some(point),
            PlanErrorKind::UnreachableOrientation { error_rad },
            format!(
                "The tool cannot reach the requested direction within tolerance ({error_rad:.6} rad)."
            ),
        ));
    }
    Ok(Selection {
        decision: AxisDecision {
            requested,
            after_collision,
            final_axis,
            binding,
            collision_obstacle: None,
            error_rad,
        },
        request,
        machine_error_rad,
        exact_mm: avoidance_mm.max(limits_mm),
    })
}

pub(super) fn displacement(reach: f64, angle: f64) -> f64 {
    2.0 * reach * (angle / 2.0).sin()
}

pub(super) fn cast(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    locator: &Locator<'_>,
    guide: Point3,
    axis: Unit3,
    projection: GuideCast,
) -> Result<LocateContact, PlanError> {
    env.cancellation.check(&job.op, Stage::Contact)?;
    // The per-point locator queries only the finished part.
    let bounds = env.part.bounds();
    let direction = match projection {
        GuideCast::Direction(direction) => direction,
        _ => axis,
    };
    let delta = direction.get();
    let top = (bounds.center() - guide).dot(delta) + bounds.extent().dot(delta.abs()) / 2.0;
    let query = LocateQuery {
        guide,
        axis,
        direction,
        t_min: 0.0,
        t_max: top.max(0.0)
            + job.clearance_margin
            + job.allowance
            + if job.policy.controls_contact(env.assembly.cutter()) {
                env.assembly.reach()
            } else {
                0.0
            },
    };
    stats::record(|work| work.locate_calls += 1);
    locator
        .locate(&query)
        .map_err(|error| PlanError::contact(&job.op, Stage::Contact, Some(guide), error))
}

/// Solve the constrained policy before sampling its guide field. Keep the
/// evaluated axis and its residual so the sampler can budget both.
pub(super) fn iterate(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    locator: Option<&Locator<'_>>,
    normals: &ContactNormals,
    mut point: PassPoint,
    solve: Solve,
    projection: GuideCast,
) -> Result<PolicySolution, PlanError> {
    let Some(locator) = locator.filter(|_| {
        job.policy.needs_contact() && !job.policy.controls_contact(env.assembly.cutter())
    }) else {
        let selection = select(job, env, point.guide, request(job, env, &point)?, None)?;
        return Ok(PolicySolution {
            axis: selection.decision.final_axis,
            selection,
            residual_mm: 0.0,
        });
    };
    let guide = point.guide;
    let constrain = |axis| {
        select(
            job,
            env,
            guide,
            AxisRequest::new(axis, AxisFreedom::Flexible),
            None,
        )
        .map(|selected| selected.decision.final_axis)
    };
    let mut axis = match solve {
        Solve::Converge(Some(axis)) | Solve::Probe(axis) => constrain(axis)?,
        Solve::Resume { trial, .. } => trial.axis,
        Solve::Converge(None) if job.policy.needs_contact_normal() => {
            constrain(point.chart_normal)?
        }
        Solve::Converge(None) => {
            select(job, env, point.guide, request(job, env, &point)?, None)?
                .decision
                .final_axis
        }
    };
    let threshold = match solve {
        Solve::Resume { target_mm, .. } => target_mm,
        _ => CONTACT_CONVERGENCE_FRACTION * env.tolerance.share(ToleranceStage::Orientation),
    };
    let mut previous_step = None;
    let mut best: Option<PolicySolution> = None;
    let mut recent: [Option<PolicySolution>; 2] = [None; 2];
    let mut evaluations = usize::from(matches!(solve, Solve::Resume { .. }));
    for iteration in 1..=MAX_CONTACT_ITERATIONS {
        let prior = recent
            .iter()
            .copied()
            .flatten()
            .chain(best)
            .find(|trial| trial.axis == axis);
        let solution = if let (1, Solve::Resume { trial, .. }) = (iteration, solve) {
            trial
        } else if let Some(trial) = prior {
            trial
        } else {
            evaluations += 1;
            stats::record(|work| {
                work.contact_policy_iterations += 1;
                work.max_contact_policy_iterations =
                    work.max_contact_policy_iterations.max(evaluations);
            });
            let contact = cast(job, env, locator, point.guide, axis, projection)?;
            point.tip = Some(contact.tip);
            point.contact_normal = normals.at(env.part, axis, &contact);
            let selection = select(job, env, point.guide, request(job, env, &point)?, None)?;
            PolicySolution {
                axis,
                residual_mm: displacement(
                    env.assembly.reach(),
                    axis.angle_to(&selection.decision.final_axis),
                ),
                selection,
            }
        };
        let next = solution.selection.decision.final_axis;
        let residual_mm = solution.residual_mm;
        if residual_mm <= threshold || matches!(solve, Solve::Probe(_)) {
            return Ok(solution);
        }
        if best
            .as_ref()
            .is_none_or(|best| residual_mm < best.residual_mm)
        {
            best = Some(solution);
        }
        if iteration == MAX_CONTACT_ITERATIONS {
            break;
        }
        recent = [Some(solution), recent[0]];
        let step = next.get() - axis.get();
        // A reversing update overshot along the previous update direction.
        // Half steps retain the ordinary fixed-point speed on monotone fields.
        let trial = if previous_step.is_some_and(|previous| step.dot(previous) < 0.0)
            && let Some(halfway) = slerp(axis, next, 0.5)
        {
            let limited = constrain(halfway)?;
            if limited == axis {
                next
            } else {
                if limited != next {
                    stats::record(|work| work.contact_policy_damping_steps += 1);
                }
                limited
            }
        } else {
            next
        };
        axis = trial;
        previous_step = Some(step);
    }
    best.ok_or_else(|| {
        PlanError::new(
            &job.op,
            Stage::AxisPolicy,
            Some(point.guide),
            PlanErrorKind::ToleranceNotAchievable,
            "The contact-dependent axis policy could not be evaluated.",
        )
    })
}
