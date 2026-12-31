//! The same posted coupon with and without cross-revision stage reuse.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    replay::{
        DecodedCursor, PlannedCursor, Playback, PlaybackInput, Replay, ReplayInput, ReplayMemo,
    },
};
use chipwise_cam::{Planned, ValidatedPaths, ValidatedToolpath};
use chipwise_toolpath::Toolpath;
use serde_json::json;
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

#[path = "support/posting_trace.rs"]
mod posting_trace;

const FACE: &str = "47c64c77-c46b-4f1d-94c1-b5fe700bb133";
const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

fn facing_job() -> Job {
    serde_json::from_value(json!({
        "machine":"pm728vt", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","work_offset":"G54",
            "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
            "origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":FACE,"setup":"top","kind":"facing","enabled":true,
            "targets":{},"overrides":{"tool":"em4"}}]
    }))
    .unwrap()
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

#[test]
fn replay_traces_preserve_coupon_findings_stock_and_controller_motion() {
    pool(4).install(check_facing);
}

fn check_facing() {
    let job = facing_job();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(CUBE).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let planned = plan.planned();
    let part = document.part().inner();
    posting_trace::check(part, planned);
    let canceled = AtomicBool::new(false);
    let memo = ReplayMemo::default();
    let run = |planned: &Planned, names: &BTreeMap<String, String>, memo| {
        Replay::build(ReplayInput {
            setup: "top",
            part,
            planned,
            operation_names: names,
            previous: None,
            memo,
            canceled: &canceled,
            timing: &|stage, start| {
                if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
                    eprintln!(
                        "{} {stage}: {:?}",
                        if memo.is_some() { "traced" } else { "fresh" },
                        start.elapsed()
                    );
                }
            },
        })
    };
    let play = Playback::build(PlaybackInput {
        setup: "top",
        part,
        planned,
        previous: None,
        memo: Some(&memo),
        canceled: &canceled,
        timing: &|_, _| {},
    })
    .unwrap();
    let playback = play.stock_at(PlannedCursor::End).unwrap();
    let mut budget = chipwise_dexel::stock::proof::Budget::new(32 << 20, 32 << 20, &|| false);
    assert!(playback.prefix(&mut budget).unwrap().is_complete());
    assert!(!playback.is_decoded());
    assert!(play.stock_at(PlannedCursor::Through(0, f64::NAN)).is_err());
    assert_eq!(
        PlannedCursor::from_playback_clock(0., 1).unwrap(),
        PlannedCursor::Through(0, 0.)
    );
    assert_eq!(
        PlannedCursor::from_playback_clock(1., 1).unwrap(),
        PlannedCursor::End
    );
    let mut original = None;
    for name in ["Face coupon", "Face coupon", "Face renamed", "Face coupon"] {
        let names = BTreeMap::from([(FACE.to_owned(), name.to_owned())]);
        let fresh = run(planned, &names, None).unwrap();
        let mut warm = run(planned, &names, Some(&memo)).unwrap();
        assert!(
            fresh.program.is_some(),
            "the coupon must replay the posted program"
        );
        assert!(!fresh.motion.moves.is_empty());
        let clock = warm.stock_at(DecodedCursor::End).unwrap();
        assert!(clock.is_decoded());
        assert!(clock.prefix(&mut budget).unwrap().is_complete());
        assert_eq!(
            clock.key(),
            fresh.stock_at(DecodedCursor::End).unwrap().key()
        );
        assert_ne!(clock.key(), playback.key());
        let key = *original.get_or_insert(clock.key());
        assert_eq!(key == clock.key(), name == "Face coupon");
        assert_ne!(
            warm.stock_at(DecodedCursor::Before(0)).unwrap().key(),
            warm.stock_at(DecodedCursor::Through(0, 0.)).unwrap().key()
        );
        assert!(
            warm.stock_at(DecodedCursor::Before(warm.motion.moves.len()))
                .is_err()
        );
        assert!(warm.stock_at(DecodedCursor::Through(0, 1.00001)).is_err());
        assert_eq!(
            warm.continuous_stock().issues,
            fresh.continuous_stock().issues
        );
        assert!(
            warm.continuous_stock().is_clear(),
            "{:?}",
            warm.continuous_stock()
        );
        assert!(
            evidence(&fresh) == evidence(&warm),
            "fresh and traced replay differ"
        );
        assert_eq!(
            fresh.stock.volume(16, fresh.motion.total).bytes,
            warm.stock.volume(16, warm.motion.total).bytes
        );
        let original = warm.tools[0].number;
        warm.tools[0].number += 1;
        assert!(warm.stock_at(DecodedCursor::End).is_err());
        warm.tools[0].number = original;
        assert!(warm.stock_at(DecodedCursor::End).is_ok());
        std::sync::Arc::make_mut(&mut warm.motion).moves[0].t1 += 1.;
        assert!(warm.stock_at(DecodedCursor::End).is_err());
    }
    let stats = memo.trace_stats();
    if memo.is_enabled() {
        assert_eq!(stats["continuous_stock"].hits, 2, "repeat and undo");
        assert_eq!(
            stats["continuous_stock"].key_misses, 2,
            "original and renamed NC"
        );
        assert!(stats["decoded"].hits >= 2, "{stats:?}");
        assert!(stats["clearance_findings"].hits >= 2, "{stats:?}");
        assert!(stats["stock_tiles"].hits >= 2, "{stats:?}");
        assert!(stats["stock_verdicts"].hits >= 2, "{stats:?}");
    }

    // Same motion and NC, different cuts authorized into the target.
    // The decoder can reuse its answer, but the clearance checker must run.
    let mut edited = planned.with_toolpaths(
        planned
            .programs
            .iter()
            .map(|p| (p.setup.clone(), p.toolpaths.clone()))
            .collect(),
    );
    let cylinder = chipwise_geom::RemovalCylinder::new(
        chipwise_geom::Point3::new(1., 1., 1.),
        chipwise_geom::Unit3::Z,
        1.,
        1.,
    )
    .unwrap();
    edited.programs[0].authorized_removal.insert(
        FACE.to_owned(),
        chipwise_geom::removal::RemovalVolumes::from_cylinders(vec![cylinder]),
    );
    let names = BTreeMap::from([(FACE.to_owned(), "Face coupon".to_owned())]);
    let fresh = run(&edited, &names, None).unwrap();
    let warm = run(&edited, &names, Some(&memo)).unwrap();
    assert!(
        evidence(&fresh) == evidence(&warm),
        "authorization edit changed replay parity"
    );
    let edited_stats = memo.trace_stats();
    if memo.is_enabled() {
        assert_eq!(
            edited_stats["continuous_stock"].key_misses,
            stats["continuous_stock"].key_misses + 1
        );
        assert_eq!(edited_stats["decoded"].hits, stats["decoded"].hits + 1);
        // The program's findings and its one operation's are both checked.
        assert_eq!(
            edited_stats["clearance_findings"].key_misses,
            stats["clearance_findings"].key_misses + 2
        );
        // The swept stock is the same; its verdict is judged anew.
        assert_eq!(
            edited_stats["stock_tiles"].key_misses,
            stats["stock_tiles"].key_misses
        );
        assert!(
            edited_stats["stock_verdicts"].key_misses > stats["stock_verdicts"].key_misses,
            "{edited_stats:?}"
        );
    }
    canceled.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        run(&edited, &names, Some(&memo)),
        Err(chipwise::replay::ReplayError::Canceled)
    ));
    // Force cancellation just after the last geometric check. The aborted
    // replay must not warm the independent audit, including on a retry
    // with identical NC and motion.
    canceled.store(false, std::sync::atomic::Ordering::Relaxed);
    let retry = ReplayMemo::default();
    let interrupted = Replay::build(ReplayInput {
        setup: "top",
        part,
        planned: &edited,
        operation_names: &names,
        previous: None,
        memo: Some(&retry),
        canceled: &canceled,
        timing: &|stage, _| {
            if stage == "simulation continuous stock" {
                canceled.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    });
    assert!(matches!(
        interrupted,
        Err(chipwise::replay::ReplayError::Canceled)
    ));
    canceled.store(false, std::sync::atomic::Ordering::Relaxed);
    let retried = run(&edited, &names, Some(&retry)).unwrap();
    assert!(evidence(&retried) == evidence(&fresh));
    assert_eq!(
        retried.continuous_stock().issues,
        fresh.continuous_stock().issues
    );
    if retry.is_enabled() {
        let stats = retry.trace_stats()["continuous_stock"];
        assert_eq!((stats.hits, stats.key_misses), (0, 2));
    }
}

fn evidence(replay: &Replay) -> Vec<u8> {
    let evidence = json!([
        replay.program,
        replay.program_findings,
        replay.stock_findings,
        replay.blank_note,
        replay.stock.summary,
        replay.stock.regions,
        replay.stock.collisions,
        replay.ops,
        replay.machine_total,
        replay.machine_ops,
        chipwise_sim::playback::segments(
            &replay.motion.moves,
            &chipwise_sim::playback::joint_names(replay.machine.as_ref())
        ),
        replay.motion.findings,
        replay.motion.total,
        replay
            .motion
            .moves
            .iter()
            .map(|m| m.source)
            .collect::<Vec<_>>()
    ]);
    serde_json::to_vec(&evidence).unwrap()
}

#[test]
fn changing_roughing_stepdown_reuses_facing_and_matches_fresh() {
    let serial = pool(1).install(|| check_roughing_edit(false));
    let parallel = pool(4).install(|| check_roughing_edit(false));
    assert_eq!(
        serial, parallel,
        "worker count changed the NC or replay report"
    );
}

#[test]
fn parallel_roughing_edit_on_a_quarter_mm_grid_matches_fresh() {
    pool(4).install(|| check_roughing_edit(true));
}

#[path = "support/pocket.rs"]
mod pocket;

fn check_roughing_edit(quarter_mm_grid: bool) -> [String; 2] {
    use sha2::{Digest, Sha256};
    use std::time::Instant;

    const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
    let mut job = pocket::top_up();
    if quarter_mm_grid {
        job.stock = serde_json::from_value(json!({
            "kind":"fixed", "size":[64.0, 32.0, 12.0]
        }))
        .unwrap();
    }
    let engine = Engine::new(EngineOptions::default());
    let mut document = Document::new(Part::from_step(POCKET).unwrap(), job);
    let setup = document.job().setups[0].id.clone();
    let initial = engine.plan(&document, &PlanControl::default()).unwrap();
    document.edit(|job| {
        let rough = job
            .operations
            .iter_mut()
            .find(|op| op.kind.as_str() == "roughing")
            .unwrap();
        rough.overrides.insert("stepdown_mm".into(), json!(0.8));
    });
    let edited = engine.plan(&document, &PlanControl::default()).unwrap();
    let old = initial.toolpaths(&setup);
    let new = edited.toolpaths(&setup);
    assert_eq!(
        (old.len(), new.len()),
        (2, 2),
        "initial {:?}, edited {:?}",
        initial.planned().export.blocking_reasons,
        edited.planned().export.blocking_reasons
    );
    assert!(old[0] == new[0], "facing changed");
    assert!(
        old[1] != new[1],
        "roughing stepdown did not change the second toolpath"
    );
    let names = document
        .job()
        .operations
        .iter()
        .map(|op| (op.id.clone(), op.name.clone()))
        .collect();
    let memo = ReplayMemo::default();
    // Compare the complete NC, including comments which program_identity removes.
    // Use a separate trace store so the check cannot warm the timed replay.
    let nc_memo = ReplayMemo::default();
    let trace = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
    if trace {
        eprintln!("coupon_pool {}", rayon::current_num_threads());
    }
    let measure = |document: &Document, plan: &chipwise::Plan, cache, label: &str| {
        let started = Instant::now();
        let replay = Replay::build(ReplayInput {
            setup: &setup,
            part: document.part().inner(),
            planned: plan.planned(),
            operation_names: &names,
            previous: None,
            memo: cache,
            canceled: &AtomicBool::new(false),
            timing: &|stage, start| {
                if trace {
                    eprintln!(
                        "coupon_stage {label} {stage} {:.3}",
                        start.elapsed().as_secs_f64() * 1000.
                    );
                }
            },
        })
        .unwrap();
        let elapsed = started.elapsed();
        assert!(replay.program.is_some());
        if quarter_mm_grid {
            assert_eq!(replay.stock.grid().pitch, [0.25; 3]);
        }
        let nc = chipwise::post::post_setup_for_replay(
            document.part().inner(),
            plan.planned(),
            &plan.planned().programs[0],
            &names,
            &AtomicBool::new(false),
            cache.map(|_| &nc_memo),
        )
        .unwrap()
        .0;
        let mut hash = Sha256::new();
        hash.update(nc.text.as_bytes());
        hash.update(evidence(&replay));
        hash.update(&replay.stock.volume(16, replay.motion.total).bytes);
        let hash = format!("{:x}", hash.finalize());
        if trace {
            let audit = replay.continuous_stock();
            eprintln!(
                "coupon_stock {label} checked={} contacts={} unresolved={} retraces={} work={} bytes={} first={:?}",
                audit.checked,
                audit.contacts,
                audit.unresolved,
                audit.retraces,
                audit.stats.work,
                audit.stats.peak_bytes,
                audit.issues.first()
            );
            eprintln!(
                "coupon_run {label} {:.3} {hash} {:?} blocks={} {:?}",
                elapsed.as_secs_f64() * 1000.,
                memo.lowering_counts(),
                memo.verified_post_blocks(),
                memo.trace_stats()
            );
        }
        hash
    };
    let fresh = measure(&document, &initial, None, "initial_fresh");
    assert_eq!(
        measure(&document, &initial, Some(&memo), "initial_cold"),
        fresh
    );
    assert_eq!(
        measure(&document, &initial, Some(&memo), "initial_warm"),
        fresh
    );
    let before = memo.trace_stats();
    let (reused, computed) = memo.lowering_counts();
    let verified_blocks = memo.verified_post_blocks();
    let fresh_edit = measure(&document, &edited, None, "edited_fresh");
    assert_ne!(fresh_edit, fresh);
    assert_eq!(
        measure(&document, &edited, Some(&memo), "edited_warm"),
        fresh_edit
    );
    let after = memo.trace_stats();
    if memo.is_enabled() {
        assert_eq!(memo.lowering_counts(), (reused + 1, computed + 1));
        assert!(memo.verified_post_blocks() > verified_blocks);
        assert!(
            after["stock_tiles"].hits > before["stock_tiles"].hits,
            "{before:?} -> {after:?}"
        );
        assert!(after["stock_tiles"].key_misses > before["stock_tiles"].key_misses);
        assert!(after["decoded"].key_misses > before["decoded"].key_misses);
    }
    // Playback uses lowered motion on its own clock. A store already used
    // by posted replay must still give this view the current volume and times.
    let play = |plan: &chipwise::Plan, cache| {
        let canceled = AtomicBool::new(false);
        let result = Playback::build(PlaybackInput {
            setup: &setup,
            part: document.part().inner(),
            planned: plan.planned(),
            previous: None,
            memo: cache,
            canceled: &canceled,
            timing: &|_, _| {},
        })
        .unwrap();
        let volume = result
            .stock
            .volume_until(16, result.motion.moves.len() as f64, &canceled)
            .unwrap();
        let segments = chipwise_sim::playback::segments(
            &result.motion.moves,
            &chipwise_sim::playback::joint_names(result.machine.as_ref()),
        );
        (
            volume.bytes,
            serde_json::to_vec(&segments).unwrap(),
            result.stock.remaining_mm3().to_bits(),
        )
    };
    assert!(
        play(&initial, None) == play(&initial, Some(&memo)),
        "initial playback changed"
    );
    let playback_before = memo.trace_stats()["stock_tiles"];
    assert!(
        play(&edited, None) == play(&edited, Some(&memo)),
        "edited playback changed"
    );
    if memo.is_enabled() {
        assert!(memo.trace_stats()["stock_tiles"].hits > playback_before.hits);
    }
    // A newly opened document and independent engine yield the same complete
    // NC and report, including per-face areas, witnesses and source lines.
    let reopened = Document::load(Part::from_step(POCKET).unwrap(), &document.save()).unwrap();
    let replanned = Engine::new(EngineOptions::default())
        .plan(&reopened, &PlanControl::default())
        .unwrap();
    assert_eq!(
        measure(&reopened, &replanned, None, "edited_reopened"),
        fresh_edit
    );
    [fresh, fresh_edit]
}

// A stopped replay of top supplies no stock to middle. The last setup can
// still sweep middle's stock, but cannot judge threads for the whole job.
#[test]
fn a_later_stock_transfer_does_not_repair_a_replay_gap() {
    check_transfer(false);
}

#[test]
fn a_quarter_turn_carries_the_predecessors_cut_before_the_first_move() {
    check_transfer(true);
}

fn check_transfer(turned: bool) {
    use chipwise::replay::Handover;
    use std::sync::{Arc, atomic::Ordering};

    let mut job = facing_job();
    let setups = [
        ("middle", "G55", "40000000-0000-4000-8000-000000000001"),
        ("last", "G56", "40000000-0000-4000-8000-000000000002"),
    ];
    for (id, offset, operation_id) in setups {
        let mut setup = job.setups[0].clone();
        setup.id = id.into();
        if turned && id == "middle" {
            setup.axes.x.direction = [0., 1., 0.];
        }
        setup.work_offset = offset.into();
        job.setups.push(setup);
        let mut operation = job.operations[0].clone();
        operation.setup = id.to_owned();
        operation.id = operation_id.to_owned();
        job.operations.push(operation);
    }
    let document = Document::new(Part::from_step(CUBE).unwrap(), job);
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    // Use the same facing motion in each work offset to isolate replay from
    // the planner's decision about which setups need facing.
    let [face] = plan.toolpaths("top") else {
        panic!("one facing path");
    };
    let top = plan
        .planned()
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    // Each copy is published under the limits the facing path passed.
    let limits = top.toolpaths.options()[0];
    let published = |path: Toolpath| -> ValidatedPaths {
        [ValidatedToolpath::restore(path, &limits).unwrap()]
            .into_iter()
            .collect()
    };
    let mut paths = BTreeMap::from([("top".to_owned(), published(face.clone()))]);
    for (id, _, operation) in setups {
        let mut path = face.clone();
        path.op.0 = operation.to_owned();
        paths.insert(id.to_owned(), published(path));
    }
    let planned = plan.planned().with_toolpaths(paths);
    let memo = ReplayMemo::default();
    let build = |planned: &Planned,
                 setup: &str,
                 prior: Option<(&str, Arc<Replay>)>,
                 names: &BTreeMap<String, String>,
                 traced: bool| {
        let frame = chipwise::frame::setup_frame(planned, Some(setup)).unwrap();
        let previous = || -> Option<Handover> {
            let (id, replay) = prior.as_ref()?;
            let prior_frame = chipwise::frame::setup_frame(planned, Some(id)).unwrap();
            Some(Handover {
                stock: (Arc::clone(replay) as _, frame.transform_into(prior_frame)),
                coverage: replay.stock_coverage.clone(),
            })
        };
        let checked = AtomicBool::new(false);
        let replay = Replay::build(ReplayInput {
            setup,
            part: document.part().inner(),
            planned,
            operation_names: names,
            previous: Some(&previous),
            memo: traced.then_some(&memo),
            canceled: &AtomicBool::new(false),
            timing: &|stage, _| {
                if stage == "simulation threads" {
                    checked.store(true, Ordering::Relaxed);
                }
            },
        })
        .unwrap();
        (Arc::new(replay), checked.load(Ordering::Relaxed))
    };
    let run =
        |plan: &Planned, setup: &str, prior| build(plan, setup, prior, &BTreeMap::new(), true);

    let (middle, _) = run(&planned, "middle", None);
    assert!(middle.blank_note.is_some());
    let mut budget = chipwise_dexel::stock::proof::Budget::new(1 << 20, 32 << 20, &|| false);
    let prefix = |r: &Replay, budget: &mut chipwise_dexel::stock::proof::Budget<'_>| {
        r.stock_at(DecodedCursor::End).unwrap().prefix(budget)
    };
    assert!(matches!(
        prefix(&middle, &mut budget),
        Err(chipwise_dexel::stock::proof::Stop::Unknown(
            chipwise_dexel::stock::proof::Reason::History
        ))
    ));
    assert!(!middle.continuous_stock().is_clear());
    assert!(middle.can_transfer_stock());
    let (last, checked) = run(&planned, "last", Some(("middle", middle)));
    assert!(last.transferred);
    assert!(
        !checked,
        "whole-job thread check ran despite a missing first setup"
    );

    assert!(!last.stock_coverage.is_complete());
    let evidence = chipwise::release::ReplayEvidence::from_replay(&last);
    assert!(evidence.coverage.transferred && !evidence.coverage.stock_chain_complete);

    let (top, _) = run(&planned, "top", None);
    assert!(top.stock_coverage.is_complete());
    let mut sibling = planned.with_toolpaths(
        planned
            .programs
            .iter()
            .map(|p| (p.setup.clone(), p.toolpaths.clone()))
            .collect(),
    );
    sibling.programs[0].work_offset = "G57".to_owned();
    let (mixed, checked) = run(&sibling, "middle", Some(("top", Arc::clone(&top))));
    assert!(!checked && !mixed.stock_coverage.is_complete());
    assert!(prefix(&mixed, &mut budget).is_err());
    assert!(!mixed.continuous_stock().is_clear());
    let (skipped, checked) = run(&planned, "last", Some(("top", Arc::clone(&top))));
    assert!(skipped.transferred);
    assert!(!checked && !skipped.stock_coverage.is_complete());

    let (middle, _) = run(&planned, "middle", Some(("top", top)));
    if turned {
        use chipwise_dexel::stock::proof::{Bounds, Class};
        // Same downstream program. A different first setup NC header
        // still names a different source, even with identical cuts.
        let names = BTreeMap::from([(FACE.to_owned(), "Renamed top pass".to_owned())]);
        let (renamed, _) = build(&planned, "top", None, &names, true);
        let stats = memo.trace_stats()["continuous_stock"];
        let (other, _) = run(&planned, "middle", Some(("top", Arc::clone(&renamed))));
        let (fresh, _) = build(
            &planned,
            "middle",
            Some(("top", renamed)),
            &BTreeMap::new(),
            false,
        );
        let id = |replay: &Replay| replay.stock_at(DecodedCursor::End).unwrap().key();
        assert_eq!(middle.program, other.program);
        assert_ne!(id(&middle), id(&other));
        assert_eq!(id(&other), id(&fresh));
        assert_eq!(
            other.continuous_stock().issues,
            fresh.continuous_stock().issues
        );
        if memo.is_enabled() {
            assert_eq!(
                memo.trace_stats()["continuous_stock"].key_misses,
                stats.key_misses + 1
            );
        }
        let before = middle
            .stock_at(DecodedCursor::Before(0))
            .unwrap()
            .prefix(&mut budget)
            .unwrap();
        // The cube occupies [0,25.4]^3, with a millimetre of stock above
        // the face. This setup has X along +Y, Y along -X, unchanged Z.
        let mut at = |point| before.classify(Bounds::point(point), &mut budget).unwrap();
        assert_eq!(at([9.125, -8.375, 20.]), Class::Solid);
        assert_eq!(at([9.125, -8.375, 26.3]), Class::Air);
        assert_eq!(at([8.375, 9.125, 20.]), Class::Air);
    }
    let (last, checked) = run(&planned, "last", Some(("middle", middle)));
    assert!(last.transferred && checked);
    assert!(prefix(&last, &mut budget).unwrap().is_complete());
    assert!(last.stock_coverage.is_complete());

    let last_paths = planned
        .programs
        .iter()
        .find(|program| program.setup == "last")
        .unwrap()
        .toolpaths
        .clone();
    let mut single = planned.with_toolpaths(BTreeMap::from([("last".to_owned(), last_paths)]));
    let (last, checked) = run(&single, "last", None);
    assert!(last.blank_note.is_none() && !last.transferred);
    assert!(checked && last.stock_coverage.is_complete());

    single.effective_post_options.units = "inch".into();
    let (preview, checked) = run(&single, "last", None);
    assert!(preview.program.is_none() && !preview.motion.moves.is_empty());
    assert!(!checked && !preview.stock_coverage.is_complete());
    assert!(preview.stock_at(DecodedCursor::End).is_err());
}

#[test]
fn the_emitted_rapid_has_its_own_clearance_after_rounding() {
    use chipwise::replay::verify_stock_motion;
    use chipwise_dexel::stock::{StockShape, seed};
    use chipwise_sim::motion::{JointMove, MoveKind};

    // Stop the approach rapid 0.00003 mm above a four-decimal post
    // grid point. A shifted work zero alone does not guarantee an
    // off-grid rapid when the facing level follows the exact model top.
    let mut job = facing_job();
    job.operations[0].overrides.insert(
        "heights".into(),
        json!({
            "clearance":{"from":"stockTop","offset":12.},
            "feed":{"from":"stockTop","offset":4.00003}
        }),
    );
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(CUBE).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let part = document.part().inner();
    let planned = plan.planned();
    let canceled = AtomicBool::new(false);
    let playback = Playback::build(PlaybackInput {
        setup: "top",
        part,
        planned,
        previous: None,
        memo: None,
        canceled: &canceled,
        timing: &|_, _| {},
    })
    .unwrap();
    let replay = Replay::build(ReplayInput {
        setup: "top",
        part,
        planned,
        previous: None,
        memo: None,
        operation_names: &BTreeMap::new(),
        canceled: &canceled,
        timing: &|_, _| {},
    })
    .unwrap();
    assert!(replay.program.is_some());
    // Match an actual lowered positioning block to its posted readback
    // using its canonical origin and both endpoints, not the move index.
    let low = |m: &JointMove| m.from[2].min(m.to[2]);
    let (a, b) = replay
        .motion
        .moves
        .iter()
        .find_map(|b| {
            if b.kind != MoveKind::Rapid || b.source.is_none() || b.line == 0 {
                return None;
            }
            playback
                .motion
                .moves
                .iter()
                .find(|a| {
                    a.kind == MoveKind::Rapid
                        && a.source == b.source
                        && a.op == b.op
                        && a.from
                            .into_iter()
                            .chain(a.to)
                            .zip(b.from.into_iter().chain(b.to))
                            .all(|(x, y)| (x - y).abs() < 0.001)
                        && low(a) - low(b) > 0.00001
                })
                .map(|a| (a, b))
        })
        .expect("a rounded down rapid in the face program");
    // These are vertical spindle moves in XYZ. Interpose an independently
    // specified flat obstacle halfway between the two lowest tip heights.
    let z = low(a).midpoint(low(b));
    let obstacle = seed::shape(StockShape::Box {
        min: [-100., -100., z - 1.],
        max: [100., 100., z],
    })
    .unwrap();
    let lowered = verify_stock_motion(
        obstacle.clone(),
        playback.machine.as_ref(),
        &[*a],
        &playback.tools,
        &canceled,
    )
    .unwrap();
    assert!(lowered.is_clear(), "{a:?} {lowered:?}");
    let posted = verify_stock_motion(
        obstacle,
        replay.machine.as_ref(),
        &[*b],
        &replay.tools,
        &canceled,
    )
    .unwrap();
    assert_eq!(posted.contacts, 1, "{b:?} {posted:?}");
}
