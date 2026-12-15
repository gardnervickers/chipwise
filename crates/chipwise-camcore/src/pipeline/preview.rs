//! Inspect linked cutting motion that failed a clearance check. The normal
//! linker still has to find a complete route and check its entries, links
//! and exits against stock.

use chipwise_contact::{
    Contact, ObstacleKind, PoseCurve, SweepStatus, swept_clearance, swept_gouge,
};
use chipwise_cutter::ComponentKind;
use chipwise_toolpath::{Span, Toolpath};

use crate::link::StandardLinker;

use super::{
    FixedAxisCurve, Linked, Linker, OpInput, PathCollision, PlanEnv, PlanError, PlanErrorKind,
    PlanOptions, Stage,
    prepared::{part_gouge, part_gouge_unverified},
    resolve::{confirmed_body_collision, linear_move, pose, resolve_passes, sweep_options},
    validation_options,
};

/// Recover an inspectable route for a refusing pass-based operation. The
/// linker checks its entries, links, stock and exits as usual. Recheck final
/// cuts after ordering so the witnesses refer to the actual emitted motion.
pub fn preview_linked_cuts(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    linker: &StandardLinker<'_>,
    options: &PlanOptions,
) -> Result<(Linked<Toolpath>, Vec<PathCollision>), PlanError> {
    let resolved = resolve_passes(
        job,
        env,
        options,
        true,
        linker.scheduling_constraints(),
        None,
    )?;
    // The linker locates where a cut cannot be certified clear of the stock
    // it met; the sweeps below cover the fixed scene and the machine.
    let (spans, report, mut collisions) = linker.link_for_preview(&resolved.passes, job, env)?;
    let error = |message| {
        PlanError::new(
            &job.op,
            Stage::Clearance,
            None,
            PlanErrorKind::CollisionUnresolved,
            message,
        )
    };
    if report.pieces.len() != resolved.passes.len() {
        return Err(error("The linker could not connect every cutting piece."));
    }
    let path = Toolpath {
        op: job.op.clone(),
        tool: job.tool.clone(),
        spans,
        tolerance: resolved.tolerance,
    };
    path.validate(&validation_options(env)).map_err(|errors| {
        let first = &errors[0];
        PlanError::new(
            &job.op,
            Stage::Validation,
            first.location,
            PlanErrorKind::Validation,
            first.to_string(),
        )
    })?;
    for (span, motion) in path.spans.iter().enumerate() {
        let mut audit = |item: usize, curve: &dyn PoseCurve| -> Result<(), PlanError> {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            let location = |fraction| curve.pose(fraction).tip;
            let mut record = |fraction, text: String, mut cause: chipwise_finding::Finding| {
                if matches!(motion, Span::Cycle { .. }) {
                    cause.cycle_stroke = Some(chipwise_finding::CycleStroke {
                        phase: chipwise_finding::CyclePhase::Plunge,
                        visit: None,
                    });
                }
                collisions.push(PathCollision::new(
                    span,
                    item,
                    fraction,
                    location(fraction),
                    text,
                    cause,
                ))
            };
            // The cause the refusal of this contact would carry.
            let refused = |fraction, text: &str, contact: Option<Contact>| {
                let mut error = PlanError::new(
                    &job.op,
                    Stage::Clearance,
                    Some(location(fraction)),
                    PlanErrorKind::CollisionUnresolved,
                    text,
                );
                error.assembly_contact = contact.map(Box::new);
                error.finding()
            };
            let options = sweep_options(env);
            let query_error =
                |why| PlanError::contact(&job.op, Stage::Clearance, Some(location(0.0)), why);
            let clearance =
                swept_clearance(env.scene, env.assembly, curve, options).map_err(query_error)?;
            match clearance.status {
                SweepStatus::Clear => (),
                SweepStatus::Violation { s, report } => {
                    let text = report.worst.as_ref().map_or_else(
                        || "Tool assembly has insufficient clearance.".into(),
                        assembly_collision_text,
                    );
                    let cause = refused(s, &text, report.worst);
                    record(s, text, cause);
                }
                SweepStatus::Unknown { s_range: [a, b] } => {
                    let text = "Cutting clearance could not be certified.";
                    let s = a.midpoint(b);
                    record(s, text.into(), refused(s, text, None));
                }
            }
            let gouge = swept_gouge(
                env.scene,
                env.assembly,
                curve,
                chipwise_contact::SweepOptions {
                    tolerance: env.tolerance.total(),
                    ..options
                },
            )
            .map_err(query_error)?;
            match gouge.status {
                SweepStatus::Clear => (),
                SweepStatus::Violation { s, report } => record(
                    s,
                    "Cutter gouges the part.".into(),
                    part_gouge(report.depth.max(0.0)),
                ),
                SweepStatus::Unknown { s_range: [a, b] } => {
                    record(
                        a.midpoint(b),
                        "Cutter contact could not be certified.".into(),
                        part_gouge_unverified(),
                    );
                }
            }
            if let Some(obstacles) = env.pose_obstacles {
                let start = curve.pose(0.0);
                let end = curve.pose(1.0);
                if let Some(hit) = obstacles
                    .motion_hit(start, end)
                    .or_else(|| obstacles.pose_hit(start.tip, start.axis))
                    .or_else(|| obstacles.pose_hit(end.tip, end.axis))
                {
                    let delta = end.tip - start.tip;
                    let fraction = if hit.location == start.tip {
                        0.0
                    } else if hit.location == end.tip {
                        1.0
                    } else {
                        ((hit.location - start.tip).dot(delta) / delta.length_squared())
                            .clamp(0.0, 1.0)
                    };
                    if !confirmed_body_collision(&hit)
                        || !fraction.is_finite()
                        || location(fraction).distance(hit.location) > 1e-8
                    {
                        return Err(PlanError::machine(&job.op, Stage::Clearance, hit));
                    }
                    let text = format!("{hit}.");
                    let cause = PlanError::machine(&job.op, Stage::Clearance, hit).finding();
                    record(fraction, text, cause);
                }
            }
            Ok(())
        };
        match motion {
            Span::ConstantAxis { axis, moves } => {
                for (item, movement) in moves
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.kind.is_cutting())
                {
                    audit(item, &FixedAxisCurve::new(movement.curve, *axis))?;
                }
            }
            Span::Simultaneous { samples, .. } => {
                for (item, pair) in samples
                    .windows(2)
                    .enumerate()
                    .filter(|(_, pair)| pair[1].kind.is_cutting())
                {
                    audit(
                        item + 1,
                        &linear_move(job, env, Stage::Clearance, pose(&pair[0]), pose(&pair[1]))?,
                    )?;
                }
            }
            Span::Cycle { axis, holes, .. } => {
                // Each withdrawal and peck retraces a subset of this stroke.
                for (item, hole) in holes.iter().enumerate() {
                    let stroke = chipwise_geom::Curve3::Line {
                        from: hole.top,
                        to: hole.top - axis.get() * hole.depth,
                    };
                    audit(item, &FixedAxisCurve::new(stroke, *axis))?;
                }
            }
            Span::Spline {
                kind, curve, axis, ..
            } if kind.is_cutting() => {
                audit(0, &crate::link::SplinePoseCurve::new(*curve, *axis))?;
            }
            _ => (),
        }
    }
    collisions.sort_by(|a, b| {
        (a.span, a.item)
            .cmp(&(b.span, b.item))
            .then_with(|| a.fraction.total_cmp(&b.fraction))
    });
    if collisions.is_empty() {
        return Err(error(
            "The linked path did not reproduce the clearance refusal.",
        ));
    }
    Ok((
        Linked {
            path,
            omitted: report.omitted,
        },
        collisions,
    ))
}

pub(super) fn assembly_collision_text(hit: &Contact) -> String {
    let component = match hit.tool_component {
        ComponentKind::Cutter => "Cutter",
        ComponentKind::Neck => "Tool neck",
        ComponentKind::Shank => "Shank",
        ComponentKind::Holder => "Holder",
        ComponentKind::SpindleNose => "Spindle nose",
    };
    let obstacle = match hit.obstacle_kind {
        ObstacleKind::Part => "the part",
        ObstacleKind::Fixture => "a fixture",
        ObstacleKind::Stock => "remaining stock",
        ObstacleKind::Machine => "the machine",
    };
    format!("{component} cannot clear {obstacle}.")
}
