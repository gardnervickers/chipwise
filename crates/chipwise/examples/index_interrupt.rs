//! Measure supersession in a single planner. Run from the workspace root
//! with an optional positive round count. Append --queued after the count
//! to cancel a second caller waiting behind an uninterrupted index edit.
//! No timing assertion belongs in CI.
#[allow(dead_code)]
mod slicer_client;
use chipwise::{Engine, EngineOptions, Error, Part, PlanControl, PostRequest, SimControl};
use slicer_client::*;
use std::{
    sync::{Arc, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

fn control() -> PlanControl {
    let mut c = PlanControl::default();
    c.record_stock = true;
    c.keep_final_stock = true;
    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rounds = std::env::args()
        .nth(1)
        .as_deref()
        .unwrap_or("1")
        .parse::<std::num::NonZeroUsize>()?;
    let cases: &[(&str, u64)] = match std::env::args().nth(2).as_deref() {
        Some("--queued") => &[("queued", 8)],
        None => &[("side", 0), ("side", 25), ("side", 100), ("side", 200)],
        Some(_) => return Err("expected --queued after round count".into()),
    };
    println!("job,round,stage,delay_ms,actual_ms,canceled_ms,preview_ms,plan_ms,release_ms");
    for (name, profile) in [
        ("small-pocket.step", PROFILES[0]),
        ("tall-block.step", PROFILES[1]),
    ] {
        let part = Part::from_step(&std::fs::read(format!("cam/fixtures/coupons/{name}"))?)?;
        let base = document(&part, name, &Choices::new(profile))?;
        let mut current = base.clone();
        current.edit(|job| set_top_pass_angle(job, 45.));
        let fresh = run(&Engine::new(EngineOptions::default()), &current)?;
        for round in 0..rounds.get() {
            for &(stage, delay) in cases {
                let engine = Engine::new(EngineOptions::default());
                let before = run(&engine, &base)?;
                let mut stale = base.clone();
                let focus = FACE_SIDE;
                stale.edit(|job| set_index(job, FACE_SIDE, -90.));
                assert_eq!(current.rev(), stale.rev());
                let mut old = control();
                let cancel = old.cancel.clone();
                let (tx, rx) = mpsc::channel();
                let token = cancel.clone();
                old.draft_geometry = Some(Arc::new(move |event| {
                    if event.operation == focus {
                        let now = Instant::now();
                        if delay == 0 {
                            token.cancel();
                        }
                        tx.send(now).unwrap();
                    }
                }));
                let mut next = control();
                let preview = Arc::new(OnceLock::new());
                let at = preview.clone();
                next.preview = Some(Arc::new(move |event| {
                    if event.operation == FACE_TOP && event.path.is_some() {
                        at.get_or_init(Instant::now);
                    }
                }));
                let (plan, requested, canceled, started) = thread::scope(|scope| {
                    let task = scope.spawn(|| {
                        let result = engine.plan(&stale, &old);
                        (result, Instant::now())
                    });
                    let started = rx
                        .recv_timeout(Duration::from_secs(60))
                        .expect("operation progress");
                    if stage == "queued" {
                        // Signal immediately before calling plan. A descheduled
                        // thread can still observe cancellation before it waits.
                        let (ready, entry) = mpsc::sync_channel(0);
                        let mut waiting = control();
                        waiting.progress = Some(Arc::new(|_| panic!("queued request started")));
                        let waiting_cancel = waiting.cancel.clone();
                        let (shared, unmodified) = (&engine, &base);
                        let waiter = scope.spawn(move || {
                            ready.send(()).unwrap();
                            let result = shared.plan(unmodified, &waiting);
                            (result, Instant::now())
                        });
                        entry.recv().unwrap();
                        thread::sleep(Duration::from_millis(delay));
                        let requested = Instant::now();
                        waiting_cancel.cancel();
                        let plan = engine.plan(&current, &next);
                        let (abandoned, canceled) = waiter.join().unwrap();
                        assert!(matches!(abandoned, Err(Error::Canceled)));
                        let (finished, done) = task.join().unwrap();
                        assert!(finished.is_ok() && done > requested);
                        return (plan, requested, canceled, started);
                    }
                    let requested = if delay == 0 {
                        started
                    } else {
                        thread::sleep(Duration::from_millis(delay));
                        let now = Instant::now();
                        cancel.cancel();
                        now
                    };
                    let plan = engine.plan(&current, &next);
                    let (old, canceled) = task.join().unwrap();
                    assert!(
                        matches!(old, Err(Error::Canceled)),
                        "request completed before cancellation or returned another error"
                    );
                    (plan, requested, canceled, started)
                });
                let plan = plan?;
                let planned = requested.elapsed();
                let verification = engine.verify(&current, &plan, &SimControl::default())?;
                let verified = requested.elapsed();
                let posted = engine.evaluate_post(
                    &current,
                    &plan,
                    &verification,
                    &PostRequest::default(),
                )?;
                let released = requested.elapsed();
                let warm = Outcome {
                    plan,
                    verification,
                    posted,
                    timing: Timing {
                        plan: planned,
                        verify: verified - planned,
                        post: released - verified,
                    },
                };
                assert_eq!(differences(&warm, &fresh), Vec::<String>::new());
                assert!(matches!(
                    engine.verify(&stale, &warm.plan, &SimControl::default()),
                    Err(Error::Stale)
                ));
                assert!(matches!(
                    engine.evaluate_post(
                        &current,
                        &warm.plan,
                        &before.verification,
                        &PostRequest::default()
                    ),
                    Err(Error::Stale)
                ));
                let ms = |t: Duration| t.as_secs_f64() * 1000.;
                println!(
                    "{name},{round},{stage},{delay},{:.3},{:.3},{:.3},{:.3},{:.3}",
                    ms(requested - started),
                    ms(canceled - requested),
                    ms(*preview.get().expect("top preview") - requested),
                    ms(planned),
                    ms(released)
                );
            }
        }
    }
    Ok(())
}
