//! A physical refusal can be specific to the chosen link or to the winding
//! left by its predecessor. Replan from immutable job inputs, including
//! downstream stock. Never splice a new lowering onto old planning stock.
use super::*;
use crate::program::{Qualification, RotaryBindings, qualify_rotary};

const RETRIES: usize = 4;

fn complete(plan: &Planned) -> bool {
    plan.operation_outcomes.iter().all(|o| {
        // A geometric tool limit cannot be repaired or caused by a link.
        // Only compare such candidates with the identical witness below.
        o.planning_finding.as_ref().is_none_or(|f| {
            f.code == chipwise_finding::code::BALL_OBSTRUCTION
                && f.class == chipwise_finding::Class::Unreachable
                && f.severity == chipwise_finding::Severity::Warning
                && f.at
                    .is_some_and(|at| at.frame == chipwise_finding::Frame::Part)
                && f.face.is_some()
                && f.body == Some(chipwise_finding::Body::Part)
                && f.tool_part == Some(chipwise_finding::ToolPart::Cutter)
                && f.source.is_none()
                && f.line.is_none()
                && f.observed
                    .zip(f.limit)
                    .is_some_and(|(d, l)| d.is_finite() && d > l && l >= 0.)
                && o.intent().is_some_and(|target| {
                    f.op.as_ref() == Some(&target.operation)
                        && f.setup.as_ref() == Some(&target.setup)
                })
                && o["status"] == "planned"
        }) && !o.holds_collision()
            && !o.declares_cuts_left_out()
            && o.adaptive_gaps().is_empty()
    }) && plan
        .programs
        .iter()
        .all(|p| p.omitted.values().all(Vec::is_empty))
}

fn limit_evidence(o: &chipwise_cam::OperationOutcome) -> Option<chipwise_finding::Finding> {
    let mut evidence = o.planning_finding.clone()?;
    evidence.detail = None;
    Some(evidence)
}

fn same_work(a: &Planned, b: &Planned) -> bool {
    a.operation_outcomes
        .iter()
        .map(|op| (op.intent(), limit_evidence(op)))
        .eq(b
            .operation_outcomes
            .iter()
            .map(|op| (op.intent(), limit_evidence(op))))
        && a.programs.len() == b.programs.len()
        && a.programs.iter().zip(&b.programs).all(|(x, y)| {
            x.setup == y.setup
                && x.authorized_removal == y.authorized_removal
                && x.work_offset == y.work_offset
                && x.rotary_indexes == y.rotary_indexes
                && x.allowances == y.allowances
                && x.toolpaths
                    .iter()
                    .map(|p| (&p.op, &p.tool))
                    .eq(y.toolpaths.iter().map(|p| (&p.op, &p.tool)))
        })
}

pub(super) fn select(
    cancel: &CancellationToken,
    memo: &crate::replay::ReplayMemo,
    part: &chipwise_cam::Part,
    planner: &mut Planner,
    plan: impl Fn(&mut Planner) -> Result<Planned, String>,
) -> Result<(Planned, RotaryBindings), Error> {
    select_with(cancel, planner, plan, |p| {
        qualify_rotary(part, p, cancel.flag(), memo)
    })
}
fn select_with(
    cancel: &CancellationToken,
    planner: &mut Planner,
    plan: impl Fn(&mut Planner) -> Result<Planned, String>,
    mut qualify: impl FnMut(&Planned) -> Qualification,
) -> Result<(Planned, RotaryBindings), Error> {
    let initial = plan(planner).map_err(Error::plan)?;
    if cancel.is_cancelled() {
        return Err(Error::Canceled);
    }
    if !initial.requires_motion() {
        return Ok((initial, Default::default()));
    }

    let (setup, operation) = match qualify(&initial) {
        Qualification::Accepted(binding) => return Ok((initial, binding)),
        Qualification::Canceled => return Err(Error::Canceled),
        Qualification::Incomplete => return Ok((initial, Default::default())),
        Qualification::Retry { setup, operation } => (setup, operation),
    };
    // Even a plan with reported omissions can have a checked winding.
    // That binding cannot authorize replacing its work with a new route.
    if !complete(&initial) {
        return Ok((initial, Default::default()));
    }
    let Some(program) = initial.programs.iter().find(|p| p.setup == setup) else {
        return Ok((initial, Default::default()));
    };
    let Some(index) = program.toolpaths.iter().position(|p| p.op.0 == operation) else {
        return Ok((initial, Default::default()));
    };
    let mut choices = (0..=index)
        .rev()
        .filter(|&i| initial.has_route_choices(&program.toolpaths[i].op.0))
        .take(2);
    let Some(nearest) = choices.next() else {
        return Ok((initial, Default::default()));
    };
    let prior = choices.next();
    let mut tried = Vec::new();
    for k in 0..RETRIES {
        // Try two other connections into this operation before changing
        // the preceding operation's exit. Never reorder operations.
        let previous = k == 2 && prior.is_some();
        let i = if previous { prior.unwrap() } else { nearest };
        let rank = if previous {
            1
        } else {
            k + 1 - usize::from(k > 2 && prior.is_some())
        };
        let mut fresh = planner.machine_alternative(&program.toolpaths[i].op.0, rank);
        let trial = plan(&mut fresh);
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        let Ok(trial) = trial else {
            continue;
        };
        if !complete(&trial) || !same_work(&initial, &trial) {
            continue;
        }
        let candidate = &trial
            .programs
            .iter()
            .find(|p| p.setup == setup)
            .unwrap()
            .toolpaths[i];
        if *candidate == program.toolpaths[i] || tried.contains(candidate) {
            continue;
        }
        match qualify(&trial) {
            Qualification::Accepted(binding) => return Ok((trial, binding)),
            Qualification::Canceled => return Err(Error::Canceled),
            Qualification::Incomplete | Qualification::Retry { .. } => {
                tried.push(candidate.clone())
            }
        }
    }
    // Preserve the original machine refusal and its diagnostic geometry.
    // Bounded search is not evidence that the operation is impossible.
    Ok((initial, Default::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_toolpath::{MoveKind, Span};

    const OP: &str = "40000000-0000-4000-8000-000000000001";

    fn facing() -> Document {
        Document::new(
            crate::Part::from_step(include_bytes!("../../../../cam/fixtures/coupons/small-pocket.step")).unwrap(),
            serde_json::from_value(serde_json::json!({
                "schema_version":2, "machine":"xyza-table", "material":"aluminum","workholding":"none",
                "stock":{"kind":"relative","xMin":0.0,"xMax":0.0,"yMin":0.0,"yMax":0.0,"zMin":0.0,"zMax":0.5},
                "setups":[{"id":"top","work_offset":"G54",
                    "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                    "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
                "operations":[{"id":OP,"setup":"top","kind":"facing","enabled":true,
                    "orientation":{"kind":"rotary","a":0.0},"targets":{},"overrides":{"tool":"em4"}}]
            })).unwrap(),
        )
    }
    #[test]
    fn a_shared_tool_limit_does_not_disable_machine_retries_or_hide_a_new_gap() {
        use chipwise_finding::{At, Class, Finding, Frame, Severity, code};
        let engine = Engine::new(Default::default());
        let doc = facing();
        let plan = || {
            let mut job = doc.job().clone();
            job.machine_catalog = Some(engine.machines.clone());
            Planner::default()
                .plan_with_stock_checks(doc.part().inner(), job, &engine.strategies)
                .unwrap()
        };
        let mut a = plan();
        let mut b = plan();
        // Challenge the retry rule independently of the producer's geometry.
        let limit = Finding {
            op: Some(OP.into()),
            setup: Some("top".into()),
            at: Some(At {
                frame: Frame::Part,
                xyz: [1., 2., 3.],
            }),
            face: Some(3),
            body: Some(chipwise_finding::Body::Part),
            tool_part: Some(chipwise_finding::ToolPart::Cutter),
            observed: Some(0.2),
            limit: Some(0.1),
            ..Finding::new(
                code::BALL_OBSTRUCTION,
                Class::Unreachable,
                Severity::Warning,
            )
        };
        a.operation_outcomes[0].planning_finding = Some(limit.clone());
        assert!(complete(&a));
        assert!(!same_work(&a, &b));
        b.operation_outcomes[0].planning_finding = Some(Finding {
            detail: Some("A different presentation".into()),
            ..limit.clone()
        });
        assert!(complete(&b) && same_work(&a, &b));
        let old = b.programs[0].allowances.clone();
        b.programs[0].allowances.insert(OP.into(), 0.25);
        assert!(!same_work(&a, &b));
        b.programs[0].allowances = old;
        b.operation_outcomes[0]
            .planning_finding
            .as_mut()
            .unwrap()
            .face = Some(4);
        assert!(!same_work(&a, &b));
        b.operation_outcomes[0].planning_finding = Some(Finding {
            code: chipwise_finding::Code::new("plan.entry_blocked"),
            ..limit
        });
        assert!(!complete(&b));
    }

    // Isolate the retry protocol from the particular bodies of a machine.
    // The first three refusals are injected. The proposals, fourth lowering,
    // verification and release are all real.
    #[test]
    fn three_refusals_then_a_checked_alternative_or_a_bounded_stop() {
        let engine = Engine::new(Default::default());
        let doc = facing();
        let control = PlanControl::default();
        let part = doc.part().inner();
        let plan = |trial: &mut Planner| {
            let mut job = doc.job().clone();
            job.machine_catalog = Some(engine.machines.clone());
            trial.plan_with_stock_checks(part, job, &engine.strategies)
        };
        let mut planner = Planner::default();
        let ordinary = plan(&mut planner).unwrap();
        assert!(
            complete(&ordinary) && ordinary.requires_motion(),
            "{:?}",
            ordinary.operation_outcomes
        );
        let refuse = || Qualification::Retry {
            setup: "top".into(),
            operation: OP.into(),
        };
        let mut offered = vec![];
        let (mut selected, rotary) = select_with(&control.cancel, &mut planner, plan, |proposal| {
            let path = proposal.programs[0].toolpaths[0].clone();
            assert!(!offered.contains(&path));
            offered.push(path);
            if offered.len() < 4 {
                refuse()
            } else {
                qualify_rotary(part, proposal, control.cancel.flag(), &engine.replay)
            }
        })
        .unwrap();
        assert_eq!(offered.len(), 4);
        assert_eq!(selected.programs[0].toolpaths[0], offered[3]);
        let cuts = |path: &Toolpath| {
            path.spans
                .iter()
                .filter_map(|s| match s {
                    Span::ConstantAxis { moves, .. } => Some(moves),
                    _ => None,
                })
                .flatten()
                .filter(|m| m.kind == MoveKind::Cut)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert!(cuts(&offered[0]).len() > 3);
        assert!(offered.iter().all(|path| cuts(path) == cuts(&offered[0])));
        selected.bind_motion(rotary).unwrap();
        let plan_witness = Plan {
            snapshot: Arc::clone(doc.snapshot()),
            target: None,
            planned: Arc::new(selected),
        };
        let verification = engine
            .verify(&doc, &plan_witness, &Default::default())
            .unwrap();
        let posted = engine
            .post(&doc, &plan_witness, &verification, &Default::default())
            .unwrap();
        assert_eq!(posted.files.len(), 1);
        let mut count = 0;
        let (held, _) = select_with(&control.cancel, &mut planner, plan, |_| {
            count += 1;
            refuse()
        })
        .unwrap();
        assert_eq!(count, 1 + RETRIES);
        assert_eq!(held.programs[0].toolpaths, ordinary.programs[0].toolpaths);
        assert!(matches!(
            select_with(&control.cancel, &mut planner, plan, |_| {
                Qualification::Canceled
            }),
            Err(Error::Canceled)
        ));
        assert_eq!(
            plan(&mut planner).unwrap().programs[0].toolpaths,
            ordinary.programs[0].toolpaths
        );
    }
}
