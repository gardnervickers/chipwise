//! Compare a bounded proposal with the exhaustive direction oracle.
use super::*;
use Frame::*;
use chipwise_toolpath::{Feed, Span};
use rayon::prelude::*;

// This fixed-axis example ranks the programmed feed moves. Rapid travel,
// acceleration and post effects are left to replay on shortlisted plans.
fn estimate(plan: &chipwise::Plan) -> f64 {
    let mut seconds = 0.;
    for span in plan.toolpaths("top").iter().flat_map(|p| &p.spans) {
        if let Span::ConstantAxis { moves, .. } = span {
            for m in moves {
                if let Feed::PerMinute(rate) = m.feed {
                    seconds += 60. * m.curve.length() / rate;
                }
            }
        }
    }
    seconds
}

fn search(part: &Part, tool: &str, h: f64, all: bool) -> Value {
    evaluate(part, tool, h, all, Coupon::Saddle)
}

pub(super) fn evaluate(part: &Part, tool: &str, h: f64, all: bool, coupon: Coupon) -> Value {
    let start = Instant::now();
    let mut attempts = Vec::new();
    let mut planned = 0;
    let mut checked = 0;
    let mut preview = None;
    let mut winner = None;
    let mut best = f64::INFINITY;
    let mut frames = vec![X, Y, XFromRight, YFromLeft];
    if all {
        frames.extend([Rising, Falling]);
    }
    let geometry_driven = !all && coupon != Coupon::Saddle;
    if geometry_driven {
        frames = match geometry::candidates(part, coupon) {
            Ok(v) => v,
            Err(e) => return json!({"tool":tool,"target_mm":h,"error":e.to_string()}),
        };
    }
    let proposal = format!("{frames:?}");
    let leader = frames[0];
    for reserve in [false, true] {
        let mut pool = Vec::new();
        planned += frames.len();
        let batch: Vec<_> = frames
            .par_iter()
            .map(|&frame| {
                let candidate = prepare(
                    part,
                    "pm728vt",
                    tool,
                    Directed(frame, reserve),
                    coupon,
                    Some(h),
                )
                .map_err(|e| e.to_string());
                (frame, candidate)
            })
            .collect();
        for (frame, result) in batch {
            let id = format!("{frame:?}");
            match result {
                Ok(p) => pool.push((estimate(&p.plan), frame, p)),
                Err(e) => {
                    attempts.push(json!({"frame":id,"reserve":reserve,"error":e.to_string()}))
                }
            }
        }
        // Preserve frame order on ties regardless of parallel completion.
        // If the first proposal fails the sampled screen, retry the two
        // cheapest frames with the same spacing reserve as the oracle.
        if !all {
            pool.sort_by(|a, b| a.0.total_cmp(&b.0));
            if !reserve {
                if geometry_driven {
                    // Check both the geometry leader and the feed-time leader.
                    // If they agree, include the next distinct axis.
                    let other = pool.iter().position(|p| p.1 == leader).unwrap_or(0);
                    if other > 1 {
                        pool.swap(1, other);
                    }
                }
                frames = pool.iter().map(|p| p.1).take(2).collect();
            }
            pool.truncate(if reserve || geometry_driven { 2 } else { 1 });
        }
        for (score, frame, candidate) in pool {
            let mut entry =
                json!({"frame":format!("{frame:?}"),"reserve":reserve,"estimate_s":score});
            if preview.is_none() {
                let ms = start.elapsed().as_secs_f64() * 1000.;
                if !all {
                    eprintln!(
                        "{tool} {} µm provisional {frame:?} after {ms:.0} ms, awaiting replay",
                        1000. * h
                    );
                }
                preview = Some(ms);
            }
            checked += 1;
            match measure(candidate, part, None) {
                Ok(r) => {
                    entry["machine_s"] = r["machine_s"].clone();
                    entry["peak_mm"] = r["fine"]["relief"]["max_mm"].clone();
                    let pass = direction::meets_target(&r["fine"], h);
                    entry["pass"] = json!(pass);
                    if pass
                        && let Some(time) = r["machine_s"].as_f64()
                        && time < best
                    {
                        best = time;
                        winner = Some(entry.clone());
                    }
                }
                Err(e) => entry["error"] = json!(e.to_string()),
            }
            attempts.push(entry);
            if !all && winner.is_some() {
                break;
            }
        }
        if !all && winner.is_some() {
            break;
        }
    }
    json!({"proposal":proposal,"tool":tool,"target_mm":h,"planned":planned,"checked":checked,"winner":winner,
        "attempts":attempts,"first_check_ms":preview,"elapsed_ms":start.elapsed().as_secs_f64()*1000.})
}

pub(super) fn compare(all: bool) -> Result<(), Box<dyn Error>> {
    let part = Part::from_step(STEP)?;
    let mut failed = false;
    for h in [0.005, 0.010, 0.0075, 0.0125] {
        for tool in ["bm3", "bm6"] {
            let record = search(&part, tool, h, all);
            failed |= record["winner"].is_null();
            println!("{record}");
        }
    }
    if failed {
        return Err("no qualifying plan within budget".into());
    }
    Ok(())
}

#[test]
fn shortlist_checks_only_a_bounded_subset_and_returns_a_measured_winner() {
    let part = Part::from_step(STEP).unwrap();
    let case = search(&part, "bm3", 0.010, false);
    assert!(case["planned"].as_u64().unwrap() <= 6);
    assert!((1..=3).contains(&case["checked"].as_u64().unwrap()));
    let winner = &case["winner"];
    assert_eq!(winner["pass"], true);
    assert!(winner["peak_mm"].as_f64().unwrap() <= 0.010);
    assert!(winner["machine_s"].as_f64().unwrap() > 0.);
    assert!(case["attempts"].as_array().unwrap().contains(winner));
}
