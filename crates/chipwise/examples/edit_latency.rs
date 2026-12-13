//! Run from the workspace root with a section budget in bytes (default 0).
//! An optional positive pair count also runs a disabled engine beside the
//! session, alternating first position. One fresh reference serves each edit.
//! See the edit latency research note.
#[allow(dead_code)]
mod slicer_client;
use chipwise::{
    Document, Engine, EngineOptions, Error, Part, PlanControl, PostRequest, SimControl,
};
use slicer_client::*;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

// Progress precedes settling the preceding stock. The interval to a built
// path includes that work and any cache validation, even on a hit.
#[derive(Default)]
struct Trace {
    started: Option<Instant>,
    focus: Option<Duration>,
    intervals: Vec<(String, usize, Duration)>,
}

fn observe(
    engine: &Engine,
    doc: &Document,
    focus: &'static str,
) -> Result<(Outcome, Trace), Error> {
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let trace = Arc::new(Mutex::new(Trace::default()));
    let starts = trace.clone();
    control.progress = Some(Arc::new(move |_| {
        starts.lock().unwrap().started = Some(Instant::now());
    }));
    let seen = trace.clone();
    let start = Instant::now();
    control.preview = Some(Arc::new(move |event| {
        let mut trace = seen.lock().unwrap();
        if event.operation == focus && event.path.is_some() {
            trace.focus.get_or_insert_with(|| start.elapsed());
        }
        if let Some(from) = trace.started.take() {
            trace
                .intervals
                .push((event.operation.into(), event.pass, from.elapsed()));
        }
    }));
    let plan = engine.plan(doc, &control)?;
    let planned = start.elapsed();
    let verification = engine.verify(doc, &plan, &SimControl::default())?;
    let verified = start.elapsed();
    let posted = engine.evaluate_post(doc, &plan, &verification, &PostRequest::default())?;
    let timing = Timing {
        plan: planned,
        verify: verified - planned,
        post: start.elapsed() - verified,
    };
    Ok((
        Outcome {
            plan,
            verification,
            posted,
            timing,
        },
        std::mem::take(&mut *trace.lock().unwrap()),
    ))
}

fn sides(out: &Outcome, doc: &Document) -> [bool; 2] {
    side_stock(
        out.plan.stock_before(ROUGH).unwrap().as_ref(),
        doc.part().bounds(),
    )
    .unwrap()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = EngineOptions::default();
    options.section_cache_bytes = std::env::args()
        .nth(1)
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or_default();
    let pairs: Option<std::num::NonZeroUsize> =
        std::env::args().nth(2).map(|s| s.parse()).transpose()?;
    println!(
        "part,edit,engine,focus_ms,plan_ms,verify_ms,post_ms,files,operations,intervals_ms,process_peak_kib,section_bytes,entries,hits,misses,evictions,round,position"
    );
    for (name, profile) in [
        ("small-pocket.step", PROFILES[0]),
        ("tall-block.step", PROFILES[1]),
    ] {
        let part = Part::from_step(&std::fs::read(format!("cam/fixtures/coupons/{name}"))?)?;
        for round in 0..pairs.map_or(1, |count| count.get()) {
            let mut doc = document(&part, name, &Choices::new(profile))?;
            let mut sessions: Vec<(_, _, Option<Outcome>)> =
                vec![("session", Engine::new(options.clone()), None)];
            if pairs.is_some() {
                sessions.push(("disabled", Engine::new(EngineOptions::default()), None));
            }
            for (step, label) in ["initial", "noop", "angle", "index", "undo", "bottom"]
                .into_iter()
                .enumerate()
            {
                match label {
                    "angle" => {
                        doc.edit(|j| set_top_pass_angle(j, 90.));
                    }
                    "index" => {
                        doc.edit(|j| set_index(j, FACE_SIDE, -90.));
                    }
                    "undo" => {
                        doc.edit(|j| set_index(j, FACE_SIDE, 90.));
                    }
                    "bottom" => {
                        doc.edit(|job| {
                            let op = job
                                .operations
                                .iter_mut()
                                .find(|op| op.id == FACE_BOTTOM)
                                .unwrap();
                            op.overrides.insert("pass_angle_deg".into(), 90.into());
                        });
                    }
                    _ => {}
                }
                let focus = if label == "bottom" {
                    FACE_BOTTOM
                } else if matches!(label, "index" | "undo") {
                    FACE_SIDE
                } else {
                    FACE_TOP
                };
                let first = (step + round) % sessions.len();
                let rss = || std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let mut rows = Vec::new();
                for position in 0..sessions.len() {
                    let (mode, engine, _) = &sessions[(first + position) % sessions.len()];
                    let (out, trace) = observe(engine, &doc, focus)?;
                    rows.push((*mode, out, Some(trace), engine.section_cache_stats(), rss()));
                }
                let fresh = run(&Engine::new(EngineOptions::default()), &doc)?;
                rows.push(("fresh", fresh, None, None, rss()));
                for (position, (mode, out, trace, stats, rss)) in rows.iter().enumerate() {
                    let t = out.timing;
                    let focus_ms = if let Some(trace) = trace {
                        format!(
                            "{:.3}",
                            trace.focus.expect("focused path").as_secs_f64() * 1000.
                        )
                    } else {
                        String::new()
                    };
                    let intervals = if let Some(trace) = trace {
                        trace
                            .intervals
                            .iter()
                            .map(|(id, pass, dt)| {
                                let op = doc
                                    .job()
                                    .operations
                                    .iter()
                                    .position(|o| &o.id == id)
                                    .unwrap();
                                format!("{pass}/{}@{:.2}", op + 1, dt.as_secs_f64() * 1000.)
                            })
                            .collect::<Vec<_>>()
                            .join("|")
                    } else {
                        String::new()
                    };
                    let ops = out
                        .plan
                        .planned()
                        .operation_outcomes
                        .iter()
                        .filter_map(|o| o.planning)
                        .map(|p| format!("{:?}@{:.1}", p.source, p.time_ms))
                        .collect::<Vec<_>>()
                        .join("|");
                    let peak = rss
                        .lines()
                        .find(|l| l.starts_with("VmHWM:"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("");
                    let stats = stats.unwrap_or_default();
                    println!(
                        "{name},{label},{mode},{focus_ms},{:.3},{:.3},{:.3},{},{ops},{intervals},{peak},{},{},{},{},{},{round},{position}",
                        t.plan.as_secs_f64() * 1000.,
                        t.verify.as_secs_f64() * 1000.,
                        t.post.as_secs_f64() * 1000.,
                        out.posted.files.len(),
                        stats.bytes,
                        stats.entries,
                        stats.hits,
                        stats.misses,
                        stats.evictions
                    );
                }
                let (_, fresh, _, _, _) = rows.pop().unwrap();
                for (position, (_, warm, _, _, _)) in rows.into_iter().enumerate() {
                    let index = (first + position) % sessions.len();
                    let (_, engine, previous) = &mut sessions[index];
                    assert_eq!(differences(&warm, &fresh), Vec::<String>::new());
                    assert_eq!(sides(&warm, &doc), sides(&fresh, &doc));
                    assert_eq!(warm.posted.files.len(), 2);
                    if let Some(old) = previous.as_ref() {
                        if label == "index" || label == "undo" {
                            let [a, b] = sides(old, &doc);
                            assert_ne!(a, b);
                            assert_eq!(sides(&warm, &doc), [b, a]);
                        }
                        if label != "noop" {
                            assert!(matches!(
                                engine.verify(&doc, &old.plan, &SimControl::default()),
                                Err(Error::Stale)
                            ));
                        }
                        assert!(matches!(
                            engine.evaluate_post(
                                &doc,
                                &warm.plan,
                                &old.verification,
                                &PostRequest::default()
                            ),
                            Err(Error::Stale)
                        ));
                    }
                    *previous = Some(warm);
                }
            }
        }
    }
    Ok(())
}
