//! Provisional results belong to one plan call, including when superseded.
#[allow(dead_code)]
#[path = "../examples/slicer_client.rs"]
mod slicer_client;

#[path = "plan_preview/intent.rs"]
mod intent;

#[path = "plan_preview/outcome.rs"]
mod outcome;

use chipwise::{Engine, EngineOptions, Error, Part, PlanControl, PostRequest};
use slicer_client::*;
use std::sync::{Arc, Mutex};

fn coupon(profile: &str) -> chipwise::Document {
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/coupons/small-pocket.step"
    ))
    .unwrap();
    document(&part, "small-pocket.step", &Choices::new(profile)).unwrap()
}

#[test]
fn superseded_side_preview_cannot_release_or_contaminate_the_next_plan() {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = coupon(PROFILES[0]);
    let before = run(&engine, &doc).unwrap();
    doc.edit(|job| set_index(job, FACE_SIDE, -90.));
    let mut control = PlanControl::default();
    control.keep_final_stock = true;
    control.record_stock = true;
    let cancel = control.cancel.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let events = seen.clone();
    control.preview = Some(Arc::new(move |event| {
        if let Some(path) = event.path {
            assert_eq!(event.operation, path.op.0);
            events.lock().unwrap().push(event.operation.to_owned());
            if event.operation == FACE_SIDE {
                cancel.cancel();
            }
        }
    }));
    assert!(matches!(engine.plan(&doc, &control), Err(Error::Canceled)));
    drop(control);
    assert_eq!(Arc::strong_count(&seen), 1);
    assert_eq!(*seen.lock().unwrap(), [FACE_TOP, FACE_SIDE]);
    let warm = run(&engine, &doc).unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    assert!(differences(&warm, &fresh).is_empty());
    let sides = |result: &Outcome| {
        side_stock(
            result.plan.stock_before(ROUGH).unwrap().as_ref(),
            doc.part().bounds(),
        )
        .unwrap()
    };
    assert_ne!(sides(&before), sides(&warm));
    assert_eq!(sides(&warm), sides(&fresh));
    assert!(matches!(
        engine.evaluate_post(
            &doc,
            &warm.plan,
            &before.verification,
            &PostRequest::default()
        ),
        Err(Error::Stale)
    ));
}

#[test]
fn unreachable_side_reports_a_refusal_without_a_path() {
    let engine = Engine::new(EngineOptions::default());
    let doc = coupon("xyz");
    let mut control = PlanControl::default();
    let refused = Arc::new(Mutex::new(false));
    let seen = refused.clone();
    control.preview = Some(Arc::new(move |event| {
        if event.operation == FACE_SIDE {
            assert!(event.path.is_none());
            assert_eq!(event.outcome["status"], "refused");
            *seen.lock().unwrap() = true;
        }
    }));
    let plan = engine.plan(&doc, &control).unwrap();
    assert!(*refused.lock().unwrap());
    let result = plan.outcome(ROTARY, FACE_SIDE).unwrap();
    assert!(result.path.is_none() && result.omitted.is_none());
    assert!(result.planning_finding.is_some() && !result.no_material_remaining);
    assert!(plan.outcome(VISE, FACE_SIDE).is_none());
    assert!(
        plan.toolpaths(ROTARY)
            .iter()
            .all(|path| path.op.0 != FACE_SIDE)
    );
}

#[test]
fn a_new_request_replaces_previews_even_at_the_same_revision() {
    let engine = Engine::new(EngineOptions::default());
    let mut first = coupon(PROFILES[0]);
    let mut second = first.clone();
    first.edit(|job| set_top_pass_angle(job, 90.));
    second.edit(|job| set_index(job, FACE_SIDE, -90.));
    assert_eq!(first.rev(), second.rev());

    // A retained copy represents a queued host event. It remains a preview
    // of the first request even after a different request succeeds.
    let queued = Arc::new(Mutex::new(None));
    let events = queued.clone();
    let mut control = PlanControl::default();
    control.preview = Some(Arc::new(move |event| {
        if event.operation == FACE_TOP {
            *events.lock().unwrap() = event.path.map(|path| path.as_ref().clone());
        }
    }));
    let plan = engine.plan(&first, &control).unwrap();
    drop(control);
    assert_eq!(Arc::strong_count(&queued), 1);
    let queued = Arc::try_unwrap(queued)
        .unwrap()
        .into_inner()
        .unwrap()
        .unwrap();
    assert_eq!(queued, plan.toolpaths(ROTARY)[0]);
    let verification = engine.verify(&first, &plan, &Default::default()).unwrap();
    let current = run(&engine, &second).unwrap();
    assert_ne!(queued, current.plan.toolpaths(ROTARY)[0]);
    assert!(matches!(
        engine.evaluate_post(
            &second,
            &current.plan,
            &verification,
            &PostRequest::default()
        ),
        Err(Error::Stale)
    ));
    assert!(current.program(ROTARY).is_some());
    let fresh = run(&Engine::new(EngineOptions::default()), &second).unwrap();
    assert!(differences(&current, &fresh).is_empty());
}

#[test]
fn after_a_mid_plan_panic_a_changed_index_replays_and_posts_like_fresh() {
    retry_after_panic(false);
}

#[test]
fn draft_panic_releases_the_observer_and_preserves_changed_retry() {
    retry_after_panic(true);
}

fn retry_after_panic(draft: bool) {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = coupon(PROFILES[0]);
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let interrupted = Arc::new(std::sync::OnceLock::new());
    let mark = interrupted.clone();
    let stop = move || {
        mark.set(()).unwrap();
        panic!("host stopped");
    };
    if draft {
        control.draft_geometry = Some(Arc::new(move |event| {
            if event.operation == FACE_SIDE {
                stop();
            }
        }));
    } else {
        control.preview = Some(Arc::new(move |event| {
            if event.operation == FACE_SIDE && event.path.is_some() {
                stop();
            }
        }));
    }
    let panic =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.plan(&doc, &control)))
            .err()
            .expect("host unwind");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"host stopped"));
    drop(control);
    assert!(interrupted.get().is_some());
    assert_eq!(Arc::strong_count(&interrupted), 1);

    doc.edit(|job| set_index(job, FACE_SIDE, -90.));
    let retry = run(&engine, &doc).unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    let delta = differences(&retry, &fresh);
    assert!(delta.is_empty(), "{delta:?}");
    assert_eq!(retry.index(FACE_SIDE), Some(turn(-90.)));
    assert!(retry.decoded_indexes(ROTARY).contains(&turn(-90.)));
    assert!(retry.program(ROTARY).is_some() && retry.program(VISE).is_some());
    let sides = |result: &Outcome| {
        side_stock(
            result.plan.stock_before(ROUGH).unwrap().as_ref(),
            doc.part().bounds(),
        )
        .unwrap()
    };
    let [plus, minus] = sides(&retry);
    assert_ne!(plus, minus);
    assert_eq!([plus, minus], sides(&fresh));
}

#[test]
fn cancel_from_draft_before_linked_preview_then_retry() {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = coupon(PROFILES[0]);
    let mut control = PlanControl::default();
    let cancel = control.cancel.clone();
    control.draft_geometry = Some(Arc::new(move |event| {
        if event.operation == FACE_SIDE {
            cancel.cancel();
        }
    }));
    control.preview = Some(Arc::new(|event| assert_ne!(event.operation, FACE_SIDE)));
    assert!(matches!(engine.plan(&doc, &control), Err(Error::Canceled)));
    doc.edit(|job| set_index(job, FACE_SIDE, -90.));
    let warm = run(&engine, &doc).unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    assert!(differences(&warm, &fresh).is_empty());
}

#[test]
fn drafts_precede_linking_and_do_not_change_evidence_or_force_replanning() {
    let engine = Engine::new(EngineOptions::default());
    let doc = coupon(PROFILES[0]);
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let events = Arc::new(Mutex::new(Vec::new()));
    let drafts = events.clone();
    control.draft_geometry = Some(Arc::new(move |event| {
        assert!(!event.pieces.is_empty());
        assert_ne!(event.operation, ROUGH);
        drafts
            .lock()
            .unwrap()
            .push((event.operation.to_owned(), Some(event.attempt)));
    }));
    let linked = events.clone();
    control.preview = Some(Arc::new(move |event| {
        linked
            .lock()
            .unwrap()
            .push((event.operation.to_owned(), None))
    }));
    let plan = engine.plan(&doc, &control).unwrap();
    let sequence = std::mem::take(&mut *events.lock().unwrap());
    // The side cutter is not upright in the riser's frame. The planner
    // retries against the full support, replacing the first draft. Only
    // the final attempt publishes a linked preview (None).
    for (op, expected) in [
        (FACE_TOP, &[Some(0), None][..]),
        (FACE_SIDE, &[Some(0), Some(1), None]),
        (FACE_BOTTOM, &[Some(0), None]),
    ] {
        assert_eq!(
            sequence
                .iter()
                .filter(|(id, _)| id == op)
                .map(|(_, attempt)| *attempt)
                .collect::<Vec<_>>(),
            expected,
            "{op}"
        );
    }
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &verification, &PostRequest::default())
        .unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    let observed = Outcome {
        plan,
        verification,
        posted,
        // Only compare evidence, without a timing threshold.
        timing: Timing {
            plan: Default::default(),
            verify: Default::default(),
            post: Default::default(),
        },
    };
    assert!(differences(&observed, &fresh).is_empty());
    engine.plan(&doc, &control).unwrap();
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .all(|(_, attempt)| attempt.is_none())
    );
}

#[test]
fn cancel_from_progress_stops_before_preview_and_retry_matches_fresh() {
    let engine = Engine::new(EngineOptions::default());
    let mut doc = coupon(PROFILES[0]);
    let before = run(&engine, &doc).unwrap();
    doc.edit(|job| set_top_pass_angle(job, 90.));
    let mut control = PlanControl::default();
    let cancel = control.cancel.clone();
    control.progress = Some(Arc::new(move |event| {
        if event.operation == ROUGH {
            cancel.cancel();
        }
    }));
    control.preview = Some(Arc::new(|event| {
        assert_ne!(event.operation, ROUGH);
        assert_ne!(event.operation, FACE_BOTTOM);
    }));
    assert!(matches!(engine.plan(&doc, &control), Err(Error::Canceled)));
    assert!(control.cancel.is_cancelled());
    let warm = run(&engine, &doc).unwrap();
    let fresh = run(&Engine::new(EngineOptions::default()), &doc).unwrap();
    assert_eq!(differences(&warm, &fresh), Vec::<String>::new());
    assert!(matches!(
        engine.evaluate_post(
            &doc,
            &warm.plan,
            &before.verification,
            &PostRequest::default()
        ),
        Err(Error::Stale)
    ));
}

#[test]
fn already_canceled_request_never_starts_work() {
    let engine = Engine::new(EngineOptions::default());
    let doc = coupon(PROFILES[0]);
    let mut control = PlanControl::default();
    control.cancel.cancel();
    control.progress = Some(Arc::new(|_| panic!("unexpected progress")));
    control.preview = Some(Arc::new(|_| panic!("unexpected preview")));
    assert!(matches!(engine.plan(&doc, &control), Err(Error::Canceled)));
    assert!(engine.plan(&doc, &PlanControl::default()).is_ok());
}
