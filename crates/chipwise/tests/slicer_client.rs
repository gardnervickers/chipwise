//! The slicer milestone of #581 through the public library: the pocket
//! coupon on a riser on the rotary, then upside down in the vise, with an
//! A angle chosen for each rotary path. Two machine profiles share one warm
//! engine. Changing how the top is swept keeps the setups, the fixture and
//! the side's index. Changing the side's index moves that side's cut and
//! the roughing after it, and leaves the top facing alone. Each edited
//! revision must match a fresh engine, and results from an older revision
//! are refused for the new one. The vise faces the bottom it picked by
//! geometry, on this coupon and on a taller block.
//!
//! The example runs every revision on both profiles, warm and fresh. Here
//! each test runs only what its own check needs, so it stays at a few
//! seconds: the profiles share an engine in one test, and each edit is
//! checked against a fresh engine on one profile.

#[allow(dead_code)]
#[path = "../examples/slicer_client.rs"]
mod slicer_client;

use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, Plan, PlanControl, PostRequest, SimControl,
    job::Bounds, strategy::toolpath::Toolpath,
};
use serde_json::{Value, json};
use slicer_client::{
    BOTTOM_MM, Choices, FACE_BOTTOM, FACE_SIDE, FACE_TOP, Outcome, PROFILES, ROTARY, ROUGH,
    SIDE_MM, TOP_MM, VISE, commanded_indexes, differences, document, located, riser, run,
    set_index, set_top_pass_angle, side_stock, turn,
};

/// A 24 x 18 x 6 plate with a closed 14 x 10 x 2 pocket in the middle of
/// its top.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/small-pocket.step");
const NAME: &str = "small-pocket.step";
/// A 40 x 30 x 30 block with nothing else: another flat bottom, five
/// times as far from the top.
const TALL: &[u8] = include_bytes!("../../../cam/fixtures/coupons/tall-block.step");

fn pocket() -> Part {
    Part::from_step(POCKET).unwrap()
}

fn paths<'a>(outcome: &'a Outcome, setup: &str, op: &str) -> Vec<&'a Toolpath> {
    outcome
        .plan
        .toolpaths(setup)
        .iter()
        .filter(|path| path.op.0 == op)
        .collect()
}

/// The operations each setup's release emitted.
fn ownership(outcome: &Outcome) -> Vec<(String, Vec<String>)> {
    outcome
        .posted
        .decisions
        .iter()
        .map(|decision| {
            let emitted = decision
                .operations
                .iter()
                .filter(|op| op.requested && op.emitted)
                .map(|op| op.id.clone())
                .collect();
            (decision.setup.clone(), emitted)
        })
        .collect()
}

/// The setups and fixtures the plan resolved, as the host saves them.
fn holding(outcome: &Outcome) -> Value {
    let job = outcome.plan.job();
    json!({"setups": job.setups, "fixtures": job.fixtures})
}

fn joints(outcome: &Outcome, setup: &str) -> Vec<[f64; 6]> {
    outcome
        .verification
        .setups()
        .iter()
        .filter(|simulation| simulation.setup() == setup)
        .flat_map(|simulation| &simulation.motion().moves)
        .map(|joint| joint.to)
        .collect()
}

fn text<'a>(outcome: &'a Outcome, setup: &str) -> &'a str {
    &outcome
        .program(setup)
        .unwrap_or_else(|| {
            panic!(
                "no released program for {setup}: {:#?}",
                outcome.shortfalls()
            )
        })
        .text
}

fn has_word(text: &str, word: &str) -> bool {
    text.split_whitespace().any(|w| w == word)
}

fn occupied(stock: &dyn chipwise::stock::StockView, point: [f64; 3]) -> bool {
    stock.occupied(point.into()).unwrap().inside
}

fn middle(bounds: Bounds) -> [f64; 2] {
    [
        (bounds.min[0] + bounds.max[0]) / 2.,
        (bounds.min[1] + bounds.max[1]) / 2.,
    ]
}

/// A warm result must be what a fresh engine makes of the same document.
fn same_as_fresh(label: &str, warm: &Outcome, document: &Document) {
    let fresh = run(&Engine::new(EngineOptions::default()), document).unwrap();
    let bounds = document.part().bounds();
    for (hot, cold) in [
        (
            warm.plan.stock_before(ROUGH),
            fresh.plan.stock_before(ROUGH),
        ),
        (
            warm.plan.stock_at_entry(VISE),
            fresh.plan.stock_at_entry(VISE),
        ),
        (warm.plan.final_stock(), fresh.plan.final_stock()),
    ] {
        let hot = hot.expect("warm stock");
        let cold = cold.expect("fresh stock");
        assert_eq!(
            side_stock(hot.as_ref(), bounds).unwrap(),
            side_stock(cold.as_ref(), bounds).unwrap(),
            "{label}"
        );
    }
    let differ = differences(warm, &fresh);
    assert!(differ.is_empty(), "{label}: {differ:?}");
    // Measured, not checked.
    eprintln!("{label}: warm {:?}, fresh {:?}", warm.timing, fresh.timing);
}

/// The rotary setup, whatever becomes of the vise: each path at the angle
/// the user gave it, one long side faced before roughing, and everything
/// the rotary owns cut and released.
fn check_rotary(profile: &str, base: &Outcome, bounds: Bounds, side: f64) {
    let planning: Vec<_> = base.plan.planning_findings().map(located).collect();
    assert_eq!(base.plan.job().machine, profile);
    assert_eq!(
        base.operations(ROTARY),
        [FACE_TOP, FACE_SIDE, ROUGH],
        "{profile}: {planning:#?}"
    );
    let decision = base
        .posted
        .decisions
        .iter()
        .find(|decision| decision.setup == ROTARY)
        .expect("a decision for the rotary setup");
    let holds: Vec<_> = decision.holds.iter().map(|held| held.located()).collect();
    assert!(decision.eligible, "{profile}: {holds:#?}");
    let emitted = ownership(base)
        .into_iter()
        .find(|(setup, _)| setup == ROTARY);
    assert_eq!(
        emitted.map(|(_, ops)| ops),
        Some(vec![FACE_TOP.into(), FACE_SIDE.into(), ROUGH.into()])
    );
    let blocking: Vec<_> = base
        .verification
        .findings()
        .filter(|finding| finding.setup.as_deref() == Some(ROTARY) && finding.blocks_post())
        .map(|finding| finding.text())
        .collect();
    assert!(blocking.is_empty(), "{profile}: {blocking:#?}");
    let replayed = base
        .verification
        .setups()
        .iter()
        .find(|simulation| simulation.setup() == ROTARY)
        .expect("a replay of the rotary setup");
    assert!(replayed.posted(), "{profile}");

    // Each rotary path is held at the angle the user gave it, and the
    // program and its decoded motion turn there.
    assert_eq!(base.index(FACE_TOP), Some(0.));
    assert_eq!(base.index(FACE_SIDE), Some(turn(side)));
    assert_eq!(base.index(ROUGH), Some(0.));
    let rotary_text = text(base, ROTARY);
    assert!(
        commanded_indexes(rotary_text).contains(&turn(side)),
        "{profile}: {:?}",
        commanded_indexes(rotary_text)
    );
    assert!(base.decoded_indexes(ROTARY).contains(&turn(side)));
    assert!(has_word(rotary_text, "G54"), "{profile}: {rotary_text}");

    // The side index removes one allowance. Roughing must open the
    // pocket without putting material back on the side already faced.
    let before = base.plan.stock_before(ROUGH).expect("recorded stock");
    let sides = side_stock(before.as_ref(), bounds).unwrap();
    assert_eq!(
        sides.iter().filter(|left| **left).count(),
        1,
        "{profile}: {sides:?}"
    );
    let [x, y] = middle(bounds);
    let last = base.plan.final_stock().expect("kept final stock");
    let after = side_stock(last.as_ref(), bounds).unwrap();
    for (was_stock, is_stock) in sides.into_iter().zip(after) {
        assert!(
            !is_stock || was_stock,
            "{profile}: material returned to a faced side"
        );
    }
    assert!(occupied(before.as_ref(), [x, y, bounds.max[2] - 1.]));
    assert!(!occupied(
        last.as_ref(),
        [x, y, bounds.max[2] + TOP_MM / 2.]
    ));
    assert!(!occupied(last.as_ref(), [x, y, bounds.max[2] - 1.]));
}

/// Under the part's middle, where only the bottom facing reaches: stock
/// when the vise starts, none when the job ends, and the part just above
/// still whole.
fn check_bottom_faced(label: &str, plan: &Plan, bounds: Bounds) {
    let planning: Vec<_> = plan.planning_findings().map(located).collect();
    assert!(
        plan.toolpaths(VISE)
            .iter()
            .any(|path| path.op.0 == FACE_BOTTOM),
        "{label}: no bottom facing in the vise: {planning:#?}"
    );
    let [x, y] = middle(bounds);
    let under = [x, y, bounds.min[2] - BOTTOM_MM / 2.];
    let entry = plan.stock_at_entry(VISE).expect("the vise's entry stock");
    assert!(
        occupied(entry.as_ref(), under),
        "{label}: the bottom is the vise's"
    );
    let last = plan.final_stock().expect("kept final stock");
    assert!(
        !occupied(last.as_ref(), under),
        "{label}: the bottom is faced"
    );
    assert!(
        occupied(last.as_ref(), [x, y, bounds.min[2] + 1.]),
        "{label}: the part is whole"
    );
}

/// Only the top's sweep changed.
fn check_traversal(profile: &str, base: &Outcome, edited: &Outcome, bounds: Bounds) {
    assert_eq!(holding(base), holding(edited), "{profile}");
    assert_eq!(holding(edited)["fixtures"]["items"][0]["setup"], ROTARY);
    assert_eq!(ownership(base), ownership(edited), "{profile}");
    assert!(
        paths(base, ROTARY, FACE_TOP) != paths(edited, ROTARY, FACE_TOP),
        "{profile}: the top facing kept its rows"
    );
    for op in [FACE_TOP, FACE_SIDE, ROUGH] {
        assert_eq!(base.index(op), edited.index(op), "{profile} {op}");
    }
    assert_eq!(
        commanded_indexes(text(base, ROTARY)),
        commanded_indexes(text(edited, ROTARY))
    );
    assert_ne!(text(base, ROTARY), text(edited, ROTARY), "{profile}");
    assert_ne!(joints(base, ROTARY), joints(edited, ROTARY), "{profile}");
    let sides = |outcome: &Outcome| {
        let stock = outcome.plan.stock_before(ROUGH).unwrap();
        side_stock(stock.as_ref(), bounds).unwrap()
    };
    assert_eq!(sides(base), sides(edited), "{profile}");
}

/// Only the side's index changed: the side and everything that reads its
/// stock move, the top facing before it does not.
fn check_index(profile: &str, base: &Outcome, edited: &Outcome, bounds: Bounds, side: f64) {
    assert_eq!(holding(base), holding(edited), "{profile}");
    assert_eq!(ownership(base), ownership(edited), "{profile}");
    assert!(
        paths(base, ROTARY, FACE_TOP) == paths(edited, ROTARY, FACE_TOP),
        "{profile}: the top facing does not read the side's index"
    );
    assert!(paths(base, ROTARY, FACE_SIDE) != paths(edited, ROTARY, FACE_SIDE));
    assert!(
        paths(base, ROTARY, ROUGH) != paths(edited, ROTARY, ROUGH),
        "{profile}: the roughing kept a path planned on the old side's stock"
    );
    let (old, new) = (base.index(FACE_SIDE).unwrap(), turn(side));
    assert_ne!(old, new);
    assert_eq!(edited.index(FACE_SIDE), Some(new));
    let commanded = commanded_indexes(text(edited, ROTARY));
    assert!(
        commanded.contains(&new) && !commanded.contains(&old),
        "{profile}: {commanded:?}"
    );
    let decoded = edited.decoded_indexes(ROTARY);
    assert!(
        decoded.contains(&new) && !decoded.contains(&old),
        "{profile}: {decoded:?}"
    );
    assert_ne!(joints(base, ROTARY), joints(edited, ROTARY));
    let sides = |outcome: &Outcome| {
        let stock = outcome.plan.stock_before(ROUGH).unwrap();
        side_stock(stock.as_ref(), bounds).unwrap()
    };
    let [plus, minus] = sides(base);
    assert_eq!(
        sides(edited),
        [minus, plus],
        "{profile}: the other side is faced"
    );
}

/// Results from the revision before an edit are refused for the edited
/// document, and still serve the document they came from.
fn check_stale(engine: &Engine, before: &Document, old: &Outcome, after: &Document, new: &Outcome) {
    let control = SimControl::default();
    let request = PostRequest::default();
    assert!(matches!(
        engine.verify(after, &old.plan, &control),
        Err(Error::Stale)
    ));
    assert!(matches!(
        engine.simulate(after, &old.plan, ROTARY, &control),
        Err(Error::Stale)
    ));
    assert!(matches!(
        engine.evaluate_post(after, &old.plan, &old.verification, &request),
        Err(Error::Stale)
    ));
    assert!(matches!(
        engine.evaluate_post(after, &new.plan, &old.verification, &request),
        Err(Error::Stale)
    ));
    let kept = engine
        .evaluate_post(before, &old.plan, &old.verification, &request)
        .unwrap();
    assert_eq!(kept.files, old.posted.files);
}

/// A profile's baseline and one edit of it, planned in turn on one warm
/// engine.
struct Edit {
    engine: Engine,
    before: Document,
    base: Outcome,
    after: Document,
    edited: Outcome,
}

fn edit(part: &Part, profile: &str, change: impl FnOnce(&mut Job)) -> Edit {
    let engine = Engine::new(EngineOptions::default());
    let before = document(part, NAME, &Choices::new(profile)).unwrap();
    let base = run(&engine, &before).unwrap();
    let mut after = before.clone();
    after.edit(change);
    let edited = run(&engine, &after).unwrap();
    same_as_fresh(&format!("{profile} edited"), &edited, &after);
    Edit {
        engine,
        before,
        base,
        after,
        edited,
    }
}

/// The profiles take turns on one engine, so each cache entry must be
/// keyed by everything it read: the second profile, planned after the
/// first, is what a fresh engine makes of it.
#[test]
fn two_profiles_on_one_warm_engine_plan_the_rotary_like_fresh_engines() {
    let part = pocket();
    let bounds = part.bounds();
    let warm = Engine::new(EngineOptions::default());
    let [first, second] = PROFILES.map(|profile| {
        let document = document(&part, NAME, &Choices::new(profile)).unwrap();
        (document.clone(), run(&warm, &document).unwrap())
    });
    same_as_fresh(PROFILES[1], &second.1, &second.0);
    assert_ne!(first.1.plan.job().machine, second.1.plan.job().machine);
    for (profile, (_, outcome)) in PROFILES.iter().zip([&first, &second]) {
        check_rotary(
            profile,
            outcome,
            bounds,
            Choices::new(profile).side_index_deg,
        );
    }
}

#[test]
fn a_top_pass_angle_edit_replans_like_a_fresh_engine() {
    let part = pocket();
    let e = edit(&part, PROFILES[0], |job| set_top_pass_angle(job, 90.));
    check_traversal(PROFILES[0], &e.base, &e.edited, part.bounds());
    check_stale(&e.engine, &e.before, &e.base, &e.after, &e.edited);
}

#[test]
fn a_side_index_edit_replans_like_a_fresh_engine() {
    let part = pocket();
    let new_side = -90.;
    let e = edit(&part, PROFILES[1], |job| {
        set_index(job, FACE_SIDE, new_side)
    });
    check_index(PROFILES[1], &e.base, &e.edited, part.bounds(), new_side);
    check_stale(&e.engine, &e.before, &e.base, &e.after, &e.edited);
}

/// The vise faces the coupon's bottom, picked by geometry, and with it the
/// whole job is released: nothing refused, held or left out.
#[test]
fn the_vise_faces_the_bottom_it_picked_and_the_whole_job_is_released() {
    let part = pocket();
    let bounds = part.bounds();
    let profile = PROFILES[0];
    let outcome = run(
        &Engine::new(EngineOptions::default()),
        &document(&part, NAME, &Choices::new(profile)).unwrap(),
    )
    .unwrap();
    check_bottom_faced(profile, &outcome.plan, bounds);
    let shortfalls = outcome.shortfalls();
    assert!(shortfalls.is_empty(), "{profile}: {shortfalls:#?}");
    assert_eq!(outcome.plan.setups().collect::<Vec<_>>(), [ROTARY, VISE]);
    assert_eq!(outcome.operations(VISE), [FACE_BOTTOM]);
    let vise = outcome
        .verification
        .setups()
        .iter()
        .find(|simulation| simulation.setup() == VISE)
        .expect("a replay of the vise setup");
    assert!(vise.posted(), "{profile}");
    assert!(
        vise.stock_chain_complete(),
        "{profile}: the vise starts from the rotary's stock"
    );
    assert!(has_word(text(&outcome, VISE), "G55"), "{profile}");
}

/// The same pick on a block five times as tall finds that block's own
/// bottom: nothing in the pick names a face or a height.
#[test]
fn the_same_bottom_pick_faces_a_taller_block() {
    let part = Part::from_step(TALL).unwrap();
    let document = document(&part, "tall-block.step", &Choices::new(PROFILES[1])).unwrap();
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let plan = Engine::new(EngineOptions::default())
        .plan(&document, &control)
        .unwrap();
    check_bottom_faced("tall block", &plan, part.bounds());
}

/// The same job on a profile with no rotary. The side's index cannot be
/// reached: it must be refused where the host can see it, and never cut.
#[test]
fn a_side_index_on_a_profile_without_a_rotary_is_explained_and_never_posted() {
    let part = pocket();
    let document = document(&part, NAME, &Choices::new("xyz")).unwrap();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &Default::default()).unwrap();
    assert!(
        plan.setups()
            .flat_map(|setup| plan.toolpaths(setup))
            .all(|path| path.op.0 != FACE_SIDE)
    );
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let posted = engine
        .evaluate_post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    let located_side = plan
        .planning_findings()
        .any(|finding| finding.op.as_deref() == Some(FACE_SIDE));
    let explained = posted
        .decisions
        .iter()
        .flat_map(|decision| &decision.operations)
        .any(|op| {
            op.id == FACE_SIDE
                && op.requested
                && !op.emitted
                && (op.reason.is_some() || op.planning_finding.is_some())
        });
    assert!(located_side || explained, "{:#?}", posted.decisions);
    for file in &posted.files {
        let commanded = commanded_indexes(&file.text);
        assert!(
            commanded.iter().all(|a| *a == 0.),
            "{}: {commanded:?}",
            file.name
        );
    }
    // The vise setup does not depend on the rotary and still releases.
    let planning: Vec<_> = plan.planning_findings().map(located).collect();
    assert!(
        posted.files.iter().any(|file| file.setup == VISE),
        "{planning:#?}\n{:#?}",
        posted.held
    );
}

/// A stop clamped over the top of the stock in the rotary setup. Whatever
/// the planner makes of it, that setup's program is not released.
#[test]
fn a_fixture_inside_the_stock_holds_the_rotary_setup() {
    let part = pocket();
    let bounds = part.bounds();
    let mut document = document(&part, NAME, &Choices::new(PROFILES[0])).unwrap();
    document.edit(|job| {
        let stop = json!({
            "id": "stop", "name": "Top stop", "kind": "box", "appliesTo": "all",
            "setup": ROTARY, "frame": "model",
            "center": [bounds.max[0] - 2., (bounds.min[1] + bounds.max[1]) / 2.],
            "size": [4., SIDE_MM * 3.],
            "zMin": bounds.max[2] + TOP_MM / 2., "zMax": bounds.max[2] + 10.,
        });
        job.fixtures = serde_json::from_value(json!({"items": [riser(bounds), stop]})).unwrap();
    });
    let engine = Engine::new(EngineOptions::default());
    let drafted = std::sync::Arc::new(std::sync::OnceLock::new());
    let seen = drafted.clone();
    let mut control = PlanControl::default();
    control.draft_geometry = Some(std::sync::Arc::new(move |event| {
        if event.operation == FACE_TOP && !event.pieces.is_empty() {
            seen.get_or_init(|| ());
        }
    }));
    let plan = engine.plan(&document, &control).unwrap();
    assert!(drafted.get().is_some());
    let verification = match engine.verify(&document, &plan, &SimControl::default()) {
        Ok(verification) => verification,
        Err(Error::Simulation(findings)) => {
            assert!(!findings.is_empty());
            return;
        }
        Err(error) => panic!("{error}"),
    };
    let posted = engine
        .evaluate_post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    assert!(posted.files.iter().all(|file| file.setup != ROTARY));
    let decision = posted
        .decisions
        .iter()
        .find(|decision| decision.setup == ROTARY)
        .expect("a decision for the rotary setup");
    assert!(!decision.eligible);
    assert!(!decision.holds.is_empty(), "{decision:#?}");
}

/// The unturned top is already at size. Only the indexed side needs facing.
#[test]
fn an_indexed_face_depends_on_stock_along_its_own_axis() {
    let part = pocket();
    let bounds = part.bounds();
    for (angle, expected) in [(90., [false, true]), (-90., [true, false])] {
        let mut job = slicer_client::job(&part, NAME, &Choices::new(PROFILES[0])).unwrap();
        job.operations.retain(|op| op.id == FACE_SIDE);
        job.setups.retain(|s| s.id == ROTARY);
        job.stock = chipwise::job::Stock::grown([0., SIDE_MM, BOTTOM_MM], [0., SIDE_MM, 0.]);
        set_index(&mut job, FACE_SIDE, angle);
        let mut control = PlanControl::default();
        control.keep_final_stock = true;
        let plan = Engine::new(EngineOptions::default())
            .plan(&Document::new(part.clone(), job), &control)
            .unwrap();
        assert_eq!(
            plan.rotary_index(ROTARY, FACE_SIDE).map(|j| turn(j[3])),
            Some(turn(angle)),
            "{:?}",
            plan.planning_findings().map(located).collect::<Vec<_>>()
        );
        let stock = plan.final_stock().unwrap();
        assert_eq!(side_stock(stock.as_ref(), bounds).unwrap(), expected);
    }
}
