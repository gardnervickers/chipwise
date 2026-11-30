//! The force scheduler only reduces existing programmed feeds. The nominal
//! duration is therefore a lower bound on each candidate's scheduled duration.
//! Once it cannot improve the verified winner, no force replay is needed.
use super::*;

fn nominal_seconds(plan: &Planned, op: &Operation) -> Result<f64, String> {
    let setup = plan
        .programs
        .iter()
        .find(|p| p.setup == op.setup)
        .ok_or("Missing roughing program")?;
    let range = setup
        .operations
        .iter()
        .find(|r| r.id == op.id)
        .ok_or("Missing roughing motion range")?;
    let rapid = chipwise_cam::cutting::machine(&plan.job.machine)?["rapid_mm_min"]
        .as_f64()
        .ok_or("Missing rapid rate")?;
    let mut seconds = 0.0;
    for m in &setup.motions[range.start as usize..range.end as usize] {
        let feed = m.feed_mm_min.or_else(|| m.kind.is_rapid().then_some(rapid));
        let feed = feed
            .filter(|v| v.is_finite() && *v > 0.)
            .ok_or("Missing motion feed")?;
        seconds += m
            .curve
            .prepare(setup.program.machine.tolerance_mm)?
            .length_mm()
            * 60.
            / feed;
    }
    if seconds.is_finite() && seconds > 0. {
        Ok(seconds)
    } else {
        Err("No timed roughing motions".into())
    }
}

pub(super) fn search(
    ctx: &Comparison<'_>,
    mut current: OptionResult,
    mut options: Vec<OptionResult>,
    limit: f64,
    rev: u64,
) -> Result<Value, ApiError> {
    let id = &ctx.op.id;
    current.comparison_state.get_or_insert("reference");
    current.eligible = false;
    if current.comparison_state == Some("reference") {
        current.force_limit = ctx
            .op
            .calculated
            .as_ref()
            .and_then(|v| v.get("forceLimit"))
            .cloned();
    }
    options.insert(
        0,
        OptionResult::new(
            "scheduled-current",
            format!(
                "{} · variable feed",
                title(effective_strategy(ctx.op).unwrap_or("roughing"))
            ),
            Some(json!({})),
        ),
    );
    let base_strategy = effective_strategy(ctx.op).unwrap_or("roughing");
    let half_step = options
        .iter()
        .find(|o| o.id == "shallower")
        .and_then(|o| o.patch.clone())
        .ok_or_else(|| ApiError::invalid("Missing axial roughing proposal"))?;
    let half_depth = half_step["params"]["stepdown"]
        .as_f64()
        .ok_or_else(|| ApiError::invalid("Missing axial depth for roughing"))?;
    if base_strategy != "offset" {
        let mut patch = half_step.clone();
        patch["params"]["strategy"] = json!("offset");
        options.push(OptionResult::new(
            "offset-shallower",
            format!("Offset · {half_depth:.2} mm stepdown"),
            Some(patch),
        ));
    }
    let mut best = evaluate_set(ctx, &current, &mut options, limit)?;
    // Explore thinner passes when the first geometry family cannot respect the
    // feed floor. Routine comparisons can avoid generating these additional paths.
    if best.is_none() {
        let depth = half_depth / 2.;
        let mut extra = Vec::new();
        let mut patch = half_step.clone();
        patch["params"]["stepdown"] = json!(depth);
        extra.push(OptionResult::new(
            "quarter-depth",
            format!("{} · {depth:.2} mm stepdown", title(base_strategy)),
            Some(patch.clone()),
        ));
        if base_strategy != "offset" {
            patch["params"]["strategy"] = json!("offset");
            extra.push(OptionResult::new(
                "offset-quarter-depth",
                format!("Offset · {depth:.2} mm stepdown"),
                Some(patch),
            ));
        }
        best = evaluate_set(ctx, &current, &mut extra, limit)?.map(|(i, t)| (i + options.len(), t));
        options.extend(extra);
    }
    if best.is_none() {
        let resolution = current.verification.as_ref().and_then(|v| {
            v.setups
                .iter()
                .find(|s| s.setup == ctx.op.setup)
                .map(|s| s.tolerance_mm)
        });
        best = subdivide_offset_depth(&mut options, &half_step, half_depth, resolution, |extra| {
            evaluate_set(ctx, &current, extra, limit)
        })?;
    }
    let winner = best.map(|(i, _)| options[i].id.clone());
    options.insert(0, current);
    Ok(json!({"rev":rev,"opId":id,"maxCuttingForceN":limit,"winner":winner,"options":options}))
}

// Posted coordinate rounding can make two failed depths bracket a passing one.
// Try to reach the original axial levels in three passes. Rounding up at the
// stock comparison resolution helps avoid stopping just above a former shelf.
// The normal material and gouge checks still decide whether this path qualifies.
fn subdivide_offset_depth(
    options: &mut Vec<OptionResult>,
    half_step: &Value,
    half_depth: f64,
    resolution: Option<f64>,
    mut evaluate: impl FnMut(&mut [OptionResult]) -> Result<Option<(usize, f64)>, ApiError>,
) -> Result<Option<(usize, f64)>, ApiError> {
    let low = half_depth / 2.;
    let width = half_depth - low;
    let aligned_third = resolution
        .filter(|&r| r.is_finite() && r > 0.)
        .map(|r| (half_depth * 2. / (3. * r)).ceil() * r)
        .filter(|&d| d > low && d < half_depth);
    let first = [
        aligned_third.map_or(("offset-depth-midpoint", low + width / 2.), |depth| {
            ("offset-depth-aligned-third", depth)
        }),
    ];
    let quarters = [
        ("offset-depth-lower-quarter", low + width * 0.25),
        ("offset-depth-upper-quarter", low + width * 0.75),
    ];
    let first_index = options.len();
    for round in [&first[..], &quarters[..]] {
        let start = options.len();
        for &(id, depth) in round {
            if options[first_index..].iter().any(|tried| {
                tried
                    .patch
                    .as_ref()
                    .and_then(|p| p["params"]["stepdown"].as_f64())
                    .is_some_and(|previous| {
                        (previous - depth).abs() <= 4. * f64::EPSILON * half_depth
                    })
            }) {
                continue;
            }
            let mut patch = half_step.clone();
            patch["params"]["strategy"] = json!("offset");
            patch["params"]["stepdown"] = json!(depth);
            options.push(OptionResult::new(
                id,
                format!("Offset · {depth:.3} mm stepdown"),
                Some(patch),
            ));
        }
        if let Some((index, seconds)) = evaluate(&mut options[start..])? {
            return Ok(Some((start + index, seconds)));
        }
    }
    Ok(None)
}

fn evaluate_set(
    ctx: &Comparison<'_>,
    current: &OptionResult,
    options: &mut [OptionResult],
    limit: f64,
) -> Result<Option<(usize, f64)>, ApiError> {
    let id = &ctx.op.id;
    let mut order = Vec::new();
    let total = options.len();
    for (index, item) in options.iter_mut().enumerate() {
        (ctx.check_current)()?;
        ctx.progress
            .update("planning", &item.label, index + 1, total);
        let original = item.patch.as_ref().expect("strategy patch");
        let mut patch = original.clone();
        // A revision-specific unthrottled time can rank the same geometry for
        // many limits. Every force certificate is still computed independently.
        patch["maxCuttingForceN"] = Value::Null;
        let timing = if let Some(seconds) = ctx.nominal_times.get(id, original) {
            Ok(seconds)
        } else if item.id == "scheduled-current" && ctx.op.max_cutting_force_n.is_none() {
            nominal_seconds(ctx.baseline, ctx.op)
        } else {
            ctx.plan(&patch).and_then(|plan| {
                let op = operation(&plan, id)?;
                if op.status.as_deref() != Some("generated") {
                    return Err(op
                        .reason
                        .clone()
                        .unwrap_or_else(|| "No generated path".into()));
                }
                let seconds = nominal_seconds(&plan, op)?;
                ctx.nominal_times
                    .retain_geometry(id, original, std::sync::Arc::new(plan));
                Ok(seconds)
            })
        };
        match timing {
            Ok(seconds) => {
                ctx.nominal_times.record(id, original, seconds);
                order.push((index, seconds, original.clone()));
            }
            Err(reason) => item.reason = Some(reason),
        }
        patch["maxCuttingForceN"] = json!(limit);
        item.patch = Some(patch);
    }
    order.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let mut best: Option<(usize, f64)> = None;
    let total = order.len();
    for (position, (index, lower_bound, original)) in order.into_iter().enumerate() {
        (ctx.check_current)()?;
        let item = &mut options[index];
        if best.is_some_and(|(_, seconds)| lower_bound > seconds * (1. + 1e-8)) {
            item.comparison_state = Some("slower");
            item.reason = Some(format!(
                "Even at its original feeds this path needs at least {lower_bound:.1} s, longer than the verified choice."
            ));
            continue;
        }
        ctx.progress
            .update("checking", &item.label, position + 1, total);
        let evaluate = |item: &mut OptionResult| -> Result<f64, String> {
            let geometry = ctx.nominal_times.geometry(id, &original);
            if item.id == "scheduled-current" {
                item.slotting = current.slotting.clone();
            } else if let Some(nominal) = &geometry {
                item.slotting = Some(roughing_score::assess_slotting(nominal, id, &|| {
                    (ctx.check_current)().map_err(|e| e.message)
                })?);
            }
            if let Some(stats) = &item.slotting {
                stats.qualify()?;
            }
            let plan = match geometry.and_then(|nominal| nominal.force_limited_preview(id, limit)) {
                Some(scheduled) => scheduled?,
                None => ctx.plan(item.patch.as_ref().expect("force-limited patch"))?,
            };
            let op = operation(&plan, id)?;
            let report = op.calculated.as_ref().and_then(|v| v.get("forceLimit"));
            let mut report = report.cloned().ok_or_else(|| {
                op.reason
                    .clone()
                    .unwrap_or_else(|| "Force replay unavailable".into())
            })?;
            if op.status.as_deref() != Some("generated") {
                return Err(report["reason"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| op.reason.clone())
                    .unwrap_or_else(|| "Force schedule refused".into()));
            }
            let peak = report["peakN"]
                .as_f64()
                .ok_or("Missing replayed peak force")?;
            if report["limitN"].as_f64() != Some(limit)
                || !peak.is_finite()
                || peak < 0.
                || peak > limit
            {
                return Err("Native force replay did not meet the requested limit".into());
            }
            ctx.qualify(current, item, &plan)?;
            let posted = item
                .verification
                .as_ref()
                .and_then(|v| v.posted_force.as_ref())
                .ok_or("Posted force replay unavailable")?;
            let posted_peak = posted["peakN"]
                .as_f64()
                .ok_or("Posted force replay unavailable")?;
            if !posted_peak.is_finite()
                || posted_peak < 0.
                || posted_peak > limit
                || posted["limitN"].as_f64() != Some(limit)
            {
                return Err("Posted program exceeded the requested force limit".into());
            }
            report["posted"] = posted.clone();
            let seconds = report["seconds"]
                .as_f64()
                .filter(|s| s.is_finite() && *s > 0.)
                .ok_or("Missing scheduled duration")?;
            item.force_limit = Some(report);
            Ok(seconds)
        };
        match evaluate(item) {
            Ok(seconds) => {
                item.eligible = true;
                item.comparison_state = Some("verified");
                if best.is_none_or(|(_, t)| seconds < t) {
                    best = Some((index, seconds));
                }
            }
            Err(reason) => {
                item.comparison_state = Some("unavailable");
                item.reason = Some(reason);
            }
        }
    }
    (ctx.check_current)()?;
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermediate_depth_checks_both_sides_after_failed_midpoint() {
        let base = json!({"params":{"strategy":"adaptive","stepdown":4.0,"feed":900,"stepover":6}});
        let mut options = vec![OptionResult::new("current", "Current".into(), None)];
        let mut rounds = Vec::new();
        let best = subdivide_offset_depth(&mut options, &base, 4., None, |batch| {
            let mut depths = Vec::new();
            for item in batch.iter() {
                let p = &item.patch.as_ref().unwrap()["params"];
                assert_eq!(p["strategy"], "offset");
                assert_eq!(p["feed"], 900);
                assert_eq!(p["stepover"], 6);
                depths.push(p["stepdown"].as_f64().unwrap());
            }
            let passing = depths.iter().position(|&d| d == 2.5);
            rounds.push(depths);
            Ok(passing.map(|index| (index, 200.)))
        })
        .unwrap();
        assert_eq!(rounds, vec![vec![3.], vec![2.5, 3.5]]);
        let (winner, seconds) = best.unwrap();
        assert_eq!(options[winner].id, "offset-depth-lower-quarter");
        assert_eq!(seconds, 200.);
        assert_ne!(options[2].id, options[3].id);
        assert_eq!(base["params"]["strategy"], "adaptive");
        assert_eq!(base["params"]["stepdown"], 4.);
    }

    #[test]
    fn intermediate_depth_stops_on_verified_midpoint_and_bounds_exhaustion() {
        for (can_pass, count) in [(true, 1), (false, 3)] {
            let mut options = vec![];
            let best =
                subdivide_offset_depth(&mut options, &json!({"params":{}}), 2., None, |batch| {
                    assert!(batch.len() <= 2);
                    Ok(can_pass.then_some((0, 100.)))
                })
                .unwrap();
            assert_eq!(options.len(), count);
            assert_eq!(best.is_some(), can_pass);
            assert_eq!(
                options[0].patch.as_ref().unwrap()["params"]["stepdown"],
                1.5
            );
        }
    }

    #[test]
    fn intermediate_depth_resolves_original_shelves_in_three_passes() {
        let mut options = vec![];
        let winner = subdivide_offset_depth(
            &mut options,
            &json!({"params":{}}),
            4.,
            Some(0.1),
            |batch| {
                assert_eq!(batch.len(), 1);
                let depth = batch[0].patch.as_ref().unwrap()["params"]["stepdown"]
                    .as_f64()
                    .unwrap();
                assert!((depth - 2.7).abs() < 1e-12);
                assert!(3. * depth >= 8.);
                Ok(Some((0, 700.)))
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(options[winner.0].id, "offset-depth-aligned-third");
        assert_eq!(options.len(), 1);
    }

    #[test]
    fn intermediate_depth_avoids_rechecking_the_same_rounded_depth() {
        let mut options = vec![];
        subdivide_offset_depth(&mut options, &json!({"params":{}}), 0.8, Some(0.7), |_| {
            Ok(None)
        })
        .unwrap();
        assert_eq!(options.len(), 2);
        assert_eq!(options[0].id, "offset-depth-aligned-third");
        assert_eq!(options[1].id, "offset-depth-lower-quarter");
    }
}
