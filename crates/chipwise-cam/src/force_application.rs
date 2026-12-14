//! Install and independently check an operation's feed schedule before publishing its plan.
use crate::{Planned, SetupProgram, force_limit, problems};
use camlib::motion::{Event, MoveKind};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Geometry and nominal feed live in the planner's setup cache. Only the published
/// plan receives scheduled feeds, including when the geometry is reused on reopen.
pub(super) fn apply_limits(plan: &mut Planned) {
    for op_index in 0..plan.job.operations.len() {
        let op = &plan.job.operations[op_index];
        let Some(limit) = op.max_cutting_force_n.filter(|_| op.enabled) else {
            continue;
        };
        if let Err(error) = install(plan, op_index, limit) {
            let reason = format!("Cutting force limit: {error}");
            refuse(plan, op_index, &reason);
            record(
                plan,
                op_index,
                json!({"status":"refused","limitN":limit,"reason":reason}),
            );
        }
    }
}

/// Install and publish the same certificate on a freshly generated or retained
/// nominal plan. A failed installation restores the nominal feeds.
pub(super) fn install(plan: &mut Planned, op_index: usize, limit: f64) -> Result<(), String> {
    let summary = apply_limit(plan, op_index, limit)?;
    record(plan, op_index, summary);
    Ok(())
}

pub(super) fn refresh_post_prefixes(programs: &mut [SetupProgram]) {
    let through = programs
        .iter()
        .rposition(|setup| !setup.program.force_limited.is_empty());
    for (index, setup) in programs.iter_mut().enumerate() {
        setup.program.force_stock_prefix = through.is_some_and(|last| index < last);
    }
}

fn record(plan: &mut Planned, op_index: usize, summary: Value) {
    let op = &mut plan.job.operations[op_index];
    let calc = op.calculated.get_or_insert_with(|| json!({}));
    calc["forceLimit"] = summary.clone();
    if let Some(outcome) = plan
        .operation_outcomes
        .iter_mut()
        .find(|o| o["id"] == op.id)
    {
        outcome["forceLimit"] = summary;
    }
}

fn apply_limit(plan: &mut Planned, op_index: usize, limit: f64) -> Result<Value, String> {
    let op = &plan.job.operations[op_index];
    if op.kind != "roughing" {
        return Err("The force scheduler supports roughing operations only".into());
    }
    if op.status.as_deref() != Some("generated") {
        return Err(op
            .reason
            .clone()
            .unwrap_or_else(|| "Operation did not generate a checked toolpath".into()));
    }
    let id = op.id.clone();
    let setup_index = plan
        .programs
        .iter()
        .position(|s| s.setup == op.setup)
        .ok_or("No generated setup to schedule")?;
    let schedule = force_limit::local_schedule(plan, &id, limit)?;
    let grid = force_limit::feed_grid(plan, &plan.programs[setup_index])?;
    let setup = &mut plan.programs[setup_index];
    let original = validate_feeds(setup, &id, &schedule.feeds)?;
    // The nominal controller replay must use the same scoped path mode that will
    // be emitted after rates are installed. A failed admission removes the marker.
    setup.program.force_limited.insert(id.clone());
    refresh_post_prefixes(&mut plan.programs);
    let verified = (|| {
        let mut bounds = schedule.blocks;
        let mut installed = None;
        for attempt in 0..=2 {
            let nc = crate::verification::refine_posted_feeds(plan, &id, limit)?;
            crate::verification::intersect_path(&mut bounds, &nc.by_source);
            for block in &mut bounds {
                if let Some(emitted) = nc.by_source.get(&block.id) {
                    // The unchecked nominal NC can round its feed up by one
                    // word. A pre-existing below-profile feed may be kept at
                    // the highest word within its authored rate. Rounding
                    // must not turn that allowance into a higher floor.
                    let authored_word = grid.feed(grid.ceiling_ticks(original[&block.id])?);
                    block.floor = block.floor.max(emitted.floor.min(authored_word));
                    // On the first pass the NC uses nominal feeds. On later
                    // passes a slower commanded rate is only a new ceiling if
                    // the independent force law actually needs it lowered.
                    if installed.is_none() {
                        block.ceiling = block.ceiling.min(emitted.ceiling);
                    } else if let Some(&lower) = nc.above_cap.get(&block.id) {
                        block.ceiling = block.ceiling.min(lower);
                    }
                }
            }
            let (rates, transitions) = force_limit::transition_feeds(plan, &bounds, grid)?;
            if installed.as_ref() == Some(&rates) {
                if !nc.above_cap.is_empty() {
                    return Err("The emitted force limit needs a lower programmable feed".into());
                }
                let mut report = force_limit::verify(plan, &id, limit)?;
                report.limited_motions = rates
                    .iter()
                    .filter(|(motion, feed)| grid.reduced(**feed, original[motion]))
                    .count();
                report.unlimited_seconds = schedule.report.unlimited_seconds;
                report.unlimited_peak_n = schedule.report.unlimited_peak_n;
                report.transitions = Some(transitions);
                return Ok((
                    serde_json::to_value(report).map_err(|e| e.to_string())?,
                    bounds,
                ));
            }
            if attempt == 2 {
                return Err("Could not verify a stable force and feed transition schedule on emitted motions".into());
            }
            replace_feeds(&mut plan.programs[setup_index], &id, &rates);
            installed = Some(rates);
        }
        unreachable!("final refinement pass returns")
    })();
    match verified {
        Ok((mut summary, bounds)) => {
            summary["status"] = json!("verified");
            plan.programs[setup_index].transition_bounds.insert(
                id,
                force_limit::TransitionEvidence {
                    blocks: bounds,
                    authored_feeds: original,
                },
            );
            Ok(summary)
        }
        Err(reason) => {
            let setup = &mut plan.programs[setup_index];
            replace_feeds(setup, &id, &original);
            setup.program.force_limited.remove(&id);
            refresh_post_prefixes(&mut plan.programs);
            Err(reason)
        }
    }
}

fn validate_feeds(
    setup: &SetupProgram,
    id: &str,
    feeds: &BTreeMap<u64, f64>,
) -> Result<BTreeMap<u64, f64>, String> {
    // The flat motion list drives playback and time; the event list drives post
    // and force replay. Validate their correspondence before changing either one.
    let mut original = BTreeMap::new();
    let mut events = setup.program.events.iter().filter_map(|event| match event {
        Event::Motion { motion } if motion.operation == id => Some(motion),
        _ => None,
    });
    for motion in setup.motions.iter().filter(|m| m.operation == id) {
        if events.next() != Some(motion) {
            return Err("Published toolpath and machine events disagree".into());
        }
        if motion.kind.is_rapid() {
            continue;
        }
        if matches!(motion.kind, MoveKind::Tap | MoveKind::Thread) {
            return Err("Cannot change spindle-synchronized feed".into());
        }
        let old = motion
            .feed_mm_min
            .ok_or("Missing programmed cutting feed")?;
        let new = *feeds
            .get(&motion.id)
            .ok_or_else(|| format!("Missing feed at motion {}", motion.id))?;
        if !(new.is_finite()
            && new > 0.
            && new <= old
            && new <= setup.program.machine.max_feed_mm_min)
        {
            return Err(format!(
                "Scheduled feed outside programmed limits at motion {}",
                motion.id
            ));
        }
        if original.insert(motion.id, old).is_some() {
            return Err("Ambiguous native motion ID".into());
        }
    }
    if events.next().is_some() || original.len() != feeds.len() || original.is_empty() {
        return Err("Force schedule does not match the operation's cutting motions".into());
    }
    Ok(original)
}

fn replace_feeds(setup: &mut SetupProgram, id: &str, feeds: &BTreeMap<u64, f64>) {
    let event_motions = setup
        .program
        .events
        .iter_mut()
        .filter_map(|event| match event {
            Event::Motion { motion } => Some(motion),
            _ => None,
        });
    for motion in setup.motions.iter_mut().chain(event_motions) {
        if motion.operation == id
            && let Some(&feed) = feeds.get(&motion.id)
        {
            motion.feed_mm_min = Some(feed);
        }
    }
}

fn refuse(plan: &mut Planned, index: usize, reason: &str) {
    let op = &mut plan.job.operations[index];
    op.status = Some("refused".into());
    op.reason = Some(reason.into());
    for v in plan
        .operation_outcomes
        .iter_mut()
        .chain(
            plan.plan["setups"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .flat_map(|setup| setup["operations"].as_array_mut().into_iter().flatten()),
        )
        .filter(|v| v["id"] == op.id)
    {
        v["status"] = json!("refused");
        v["reason"] = json!(reason);
    }
    plan.export.eligible = false;
    plan.export
        .blocking_reasons
        .push(format!("{}: {reason}", op.id));
    plan.readiness["state"] = json!("blocked");
    plan.readiness["blockers"]
        .as_array_mut()
        .expect("native readiness blockers")
        .push(json!({
            "kind":"limit","text":reason,"target":{"op":op.id,"field":"maxCuttingForceN"}
        }));
    let mut issue = problems::problem("limit", &op.id, None, None, None, reason);
    issue["what"] = json!("cutting force limit");
    plan.explicit_problems.push((op.setup.clone(), issue));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Job, Planner, analyse_step};

    #[test]
    fn scheduled_job_round_trips_and_releasing_the_cap_restores_cached_nominal_motion() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let mut planner = Planner::default();
        let nominal = planner.plan_preview(&part, Job::default()).unwrap();
        let selected = nominal
            .job
            .operations
            .iter()
            .position(|op| op.kind == "roughing" && op.status.as_deref() == Some("generated"))
            .unwrap();
        let id = &nominal.job.operations[selected].id;
        // Pick a measurable reduction that the original geometry can achieve
        // without crossing the selected material's minimum chip-load floor.
        let limit = force_limit::schedule(&nominal, id, f64::MAX)
            .unwrap()
            .report
            .unlimited_peak_n
            * 0.94;
        let mut request = nominal.job.clone();
        request.operations[selected].max_cutting_force_n = Some(limit);
        let limited = planner.plan_preview(&part, request).unwrap();
        let report = &limited.job.operations[selected]
            .calculated
            .as_ref()
            .unwrap()["forceLimit"];
        assert_eq!(report["status"], "verified", "{report}");
        assert!(report["peakN"].as_f64().unwrap() <= limit);
        assert!(report["limitedMotions"].as_u64().unwrap() > 0);
        for (before, after) in nominal.programs.iter().zip(&limited.programs) {
            assert_eq!(before.motions.len(), after.motions.len());
            for (a, b) in before.motions.iter().zip(&after.motions) {
                if a.operation == *id && !a.kind.is_rapid() {
                    assert_eq!(a.curve, b.curve);
                    assert_eq!(a.id, b.id);
                    assert!(b.feed_mm_min <= a.feed_mm_min);
                } else {
                    assert_eq!(a, b);
                }
            }
            let event_motions: Vec<_> = after
                .program
                .events
                .iter()
                .filter_map(|e| match e {
                    Event::Motion { motion } => Some(motion),
                    _ => None,
                })
                .collect();
            assert!(after.motions.iter().eq(event_motions));
        }
        // Derived readback is untrusted input on reopen. A fresh planner must run
        // the actual schedule again, even if a saved report was altered or stale.
        let mut file = serde_json::to_value(&limited.job).unwrap();
        assert_eq!(file["operations"][selected]["max_cutting_force_n"], limit);
        file["operations"][selected]["calculated"]["forceLimit"]["peakN"] = json!(1.);
        let reopened = Planner::default()
            .plan_preview(&part, serde_json::from_value(file).unwrap())
            .unwrap();
        assert_eq!(
            reopened.job.operations[selected]
                .calculated
                .as_ref()
                .unwrap()["forceLimit"],
            *report
        );
        let mut cleared = limited.job;
        cleared.operations[selected].max_cutting_force_n = None;
        let restored = planner.plan_preview(&part, cleared).unwrap();
        assert!(
            restored.job.operations[selected]
                .calculated
                .as_ref()
                .unwrap()
                .get("forceLimit")
                .is_none()
        );
        for (before, after) in nominal.programs.iter().zip(&restored.programs) {
            assert_eq!(before.motions, after.motions);
            assert_eq!(before.program.events, after.program.events);
        }
    }
}
