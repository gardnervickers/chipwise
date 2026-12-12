//! A read log on a small block: which later stocks still give a planner the
//! answers it read, and which do not.

use chipwise_contact::DistanceSource;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Curve3, FaceId, FaceInfo, Point2, SurfaceHint};
use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId};

use super::*;

/// A 30 x 20 x 10 mm block. The planner under test reads around X 7; the
/// other cut is at X 23.
fn block() -> DexelStock {
    block_at(0.5)
}

fn block_at(pitch: f64) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(30.0, 20.0, 10.0),
        }),
        DexelSettings {
            spacing: Some(pitch),
            finish_tolerance: 0.01,
        },
    )
    .unwrap()
}

fn tools() -> ToolTable {
    let mut tools = ToolTable::new();
    tools.insert(
        ToolId("flat".into()),
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 4.0 }, 12.0).unwrap(),
            AssemblyGeometry {
                stickout: 14.0,
                shank_diameter: 4.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap(),
    );
    tools
}

/// A slot along Y at this X, cut to Z 6.
fn slot(x: f64) -> Toolpath {
    Toolpath {
        op: OpId(format!("slot at {x}")),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(x, 4.0, 6.0), Point3::new(x, 16.0, 6.0)).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(600.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    }
}

fn cut(stock: &DexelStock, x: f64) -> DexelStock {
    stock
        .commit(&slot(x), &tools(), CommitOptions::default())
        .unwrap()
}

fn near() -> Aabb2 {
    Aabb2 {
        min: Point2::new(3.0, 2.0),
        max: Point2::new(11.0, 18.0),
    }
}

fn level(z: f64) -> PlaneFrame {
    PlaneFrame::from_axes(Point3::new(0.0, 0.0, z), Unit3::X, Unit3::Y, 1e-10).unwrap()
}

/// What `read` asked of `stock`, as a log to hold against other stocks.
fn log(stock: &DexelStock, read: impl FnOnce(&dyn StockView)) -> Option<ReadLog> {
    let reads = Reads::new();
    read(&Recorder::new(stock, &reads));
    reads.finish()
}

#[test]
fn local_reads_hold_until_a_cut_reaches_them() {
    let blank = block();
    let log = log(&blank, |stock| {
        stock.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap();
        stock.section(&level(8.0), Some(near()), 0.25).unwrap();
        stock
            .section_above(&level(7.0), Some(near()), 0.25)
            .unwrap();
        stock
            .heightfield(&level(0.0), Grid2::from_pitch(near(), 0.5).unwrap())
            .unwrap();
        let corner = Aabb3 {
            min: Point3::new(6.0, 9.0, 7.0),
            max: Point3::new(8.0, 11.0, 9.0),
        };
        stock.probe(&Region::Box(corner), 0.0);
        stock.sampling_error();
    })
    .expect("every question can be asked again");
    assert!(log.holds(&blank));
    assert!(log.holds(&cut(&blank, 23.0)), "a cut elsewhere");
    assert!(!log.holds(&cut(&blank, 7.0)), "a cut through what was read");
    // The cuts in either order: the far one alone still holds.
    assert!(!log.holds(&cut(&cut(&blank, 23.0), 7.0)));
}

#[test]
fn a_whole_stock_read_is_lost_to_any_cut_through_it() {
    let blank = block();
    let log = log(&blank, |stock| {
        stock.section(&level(8.0), None, 0.25).unwrap();
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(!log.holds(&cut(&blank, 23.0)));
    // Below every cut the section is the same.
    let below = self::log(&blank, |stock| {
        stock.section(&level(3.0), None, 0.25).unwrap();
    })
    .unwrap();
    assert!(below.holds(&cut(&blank, 23.0)));
}

#[test]
fn clearance_reads_hold_until_the_surface_they_met_moves() {
    let blank = block();
    let above = Point3::new(7.0, 10.0, 10.5);
    let log = log(&blank, |stock| {
        // The recorder logs what is asked of the scenes' stock source.
        let scenes = stock.clearance_scenes(ContactBackend::Scalar).unwrap();
        assert!(!scenes.source.contains(above));
        scenes.source.nearest_boundary(above).unwrap();
        scenes.source.outside_radius(above, 0.25);
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(
        log.holds(&cut(&blank, 23.0)),
        "the top under the probe is untouched"
    );
    assert!(
        !log.holds(&cut(&blank, 7.0)),
        "the top under the probe is cut away"
    );
}

#[test]
fn a_trial_commit_is_replayed_with_what_was_asked_of_its_result() {
    let blank = block();
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        assert!(after.last_commit().unwrap().removed_mm3 > 0.0);
        assert!(!after.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap().inside);
    })
    .unwrap();
    assert!(log.holds(&blank));
    // The same trial cut removes the same stock beside a cut elsewhere.
    assert!(log.holds(&cut(&blank, 23.0)));
    // Where the slot is already cut, the trial removes nothing.
    assert!(!log.holds(&cut(&blank, 7.0)));
}

#[test]
fn a_trial_commit_answers_whether_it_removed_material_not_how_much() {
    let blank = block();
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        assert!(after.last_commit().unwrap().removed_mm3 > 0.0);
    })
    .unwrap();
    // A slot at X 10 takes part of what the trial at X 7 would remove.
    let overlapped = cut(&blank, 10.0);
    let removed = |stock: &DexelStock| {
        stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap()
            .last_commit()
            .unwrap()
            .removed_mm3
    };
    assert!(removed(&overlapped) > 0.0);
    assert!(removed(&overlapped) < removed(&blank));
    assert!(log.holds(&overlapped));
}

#[test]
fn a_read_that_cannot_be_asked_again_keeps_no_log() {
    let blank = block();
    let part = TriMesh::new(
        vec![Point3::ZERO, Point3::X, Point3::Y],
        vec![[0, 1, 2]],
        vec![FaceId(0)],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap();
    let opaque = log(&blank, |stock| {
        stock.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap();
        let _ = stock.rest_regions_in(
            &part,
            0.1,
            Aabb3 {
                min: Point3::ZERO,
                max: Point3::splat(1.0),
            },
        );
    });
    assert!(opaque.is_none());
}

/// The Y projection is wider than a ray page so the two local footprints
/// stay disjoint even when a section above reads every Z cell in its column.
fn wide_block() -> DexelStock {
    DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(36.0, 96.0, 10.0),
        }),
        DexelSettings {
            spacing: Some(0.5),
            finish_tolerance: 0.01,
        },
    )
    .unwrap()
}

fn local_cut(stock: &DexelStock, x: f64, y: f64) -> DexelStock {
    let mut path = slot(x);
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        unreachable!()
    };
    moves[0].curve = Curve3::line(Point3::new(x, y, 6.0), Point3::new(x, y + 3.0, 6.0)).unwrap();
    stock
        .commit(&path, &tools(), CommitOptions::default())
        .unwrap()
}

#[test]
fn local_pages_verify_a_trace_across_branches_without_replaying() {
    let blank = wide_block();
    let recorded = local_cut(&blank, 26.0, 48.0);
    let sibling = local_cut(&blank, 22.0, 50.0);
    let hit = local_cut(&sibling, 5.0, 4.0);
    let p = Point3::new(5.0, 5.0, 8.0);
    let domain = Aabb2 {
        min: Point2::new(4.0, 3.0),
        max: Point2::new(6.0, 6.0),
    };
    let frame = level(7.0);
    let recorded_log = log(&recorded, |stock| {
        assert!(stock.occupied(p).unwrap().inside);
        let bounds = Aabb3 {
            min: p,
            max: p + Point3::splat(0.1),
        };
        assert_eq!(
            stock.probe(&Region::Box(bounds), 0.0).presence,
            Presence::Unknown
        );
        stock.occupied_batch(&[p, Point3::splat(-1.0)]);
        stock.section(&frame, Some(domain), 0.5).unwrap();
        stock.section_above(&frame, Some(domain), 0.5).unwrap();
        stock
            .heightfield(&frame, Grid2::new(domain, [3, 2]).unwrap())
            .unwrap();
        stock.sampling_error();
        stock.sampling_pitch();
    })
    .unwrap();
    let pages = recorded_log.tiles.as_ref().unwrap();
    assert!(
        pages.holds(&sibling),
        "separate children share the pages read"
    );
    assert!(recorded_log.holds(&sibling), "from-scratch answers");
    assert!(recorded_log.holds_snapshot(&sibling));
    assert!(!pages.holds(&hit));
    assert!(!recorded_log.holds_snapshot(&hit));
    // Another branch that left the same material in the pages read holds
    // by their content, without asking the questions again.
    let rebuilt = local_cut(&local_cut(&wide_block(), 30.0, 70.0), 22.0, 50.0);
    assert!(pages.holds(&rebuilt), "independently allocated pages");
    assert_eq!(recorded_log.held_by(&rebuilt, None), Some(HeldBy::Tiles));
    assert!(!pages.holds(&local_cut(&rebuilt, 5.5, 5.0)));
    assert!(!pages.holds(&block()), "different grids");

    let whole = log(&recorded, |stock| {
        stock.occupied(p).unwrap();
        stock.material_bounds();
    })
    .unwrap();
    assert!(
        whole.tiles.is_none(),
        "a global question requires verification"
    );
    let trial = log(&recorded, |stock| {
        stock.occupied(p).unwrap();
        stock
            .commit(&slot(3.0), &tools(), CommitOptions::default())
            .unwrap();
    })
    .unwrap();
    assert!(
        trial.tiles.is_none(),
        "a trial commit requires verification"
    );
    drop(recorded);
    assert!(
        !pages.holds(&sibling),
        "the trace does not pin its baseline"
    );
    assert!(
        recorded_log.holds_snapshot(&sibling),
        "ordinary answer replay after eviction"
    );
}

#[test]
fn clearance_reads_hold_by_their_pages_when_both_boundaries_are_native_contours() {
    let blank = wide_block();
    let recorded = local_cut(&blank, 26.0, 48.0);
    let above = Point3::new(5.0, 5.0, 10.5);
    let ask = |stock: &dyn StockView| {
        let scenes = stock.clearance_scenes(ContactBackend::Scalar).unwrap();
        assert!(!scenes.source.contains(above));
        scenes.source.nearest_boundary(above).unwrap();
        scenes.source.outside_radius(above, 0.25);
    };
    let clearance = log(&recorded, ask).unwrap();
    assert!(clearance.has_tiles(), "every clearance answer has pages");
    let sibling = local_cut(&blank, 22.0, 50.0);
    assert!(clearance.holds(&sibling));
    assert_eq!(clearance.held_by(&sibling, None), Some(HeldBy::Tiles));
    let hit = local_cut(&sibling, 5.0, 4.0);
    assert!(!clearance.holds(&hit));
    assert_eq!(clearance.held_by(&hit, None), None);
    // The uncut block is meshed as a faced box: only its answers can tell.
    assert_eq!(
        clearance.held_by(&blank, None),
        clearance.holds(&blank).then_some(HeldBy::Answers)
    );

    // A whole-stock question leaves the plan without pages; the scenes'
    // own pages still answer for their questions.
    let mixed = log(&recorded, |stock| {
        stock.material_bounds();
        ask(stock);
    })
    .unwrap();
    assert!(!mixed.has_tiles());
    assert!(mixed.holds(&sibling));
    assert_eq!(mixed.held_by(&sibling, None), Some(HeldBy::Answers));
    assert_eq!(mixed.held_by(&hit, None), None);
}

#[test]
fn external_planners_verify_complete_successor_records() {
    let blank = block();
    let reads = Reads::exact();
    let recorder = Recorder::new(&blank, &reads);
    let after = recorder
        .commit(&slot(7.0), &tools(), CommitOptions::default())
        .unwrap();
    assert!(after.last_commit().unwrap().removed_mm3 > 0.0);
    drop(after);
    let log = reads.finish().unwrap();
    assert!(log.holds_snapshot(&blank));
    // Both trials cut material. Registered code can consume its exact volume.
    assert!(!log.holds_snapshot(&cut(&blank, 10.0)));
}

#[test]
fn recorded_answers_preserve_the_sign_of_zero() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let blank = block();
    let negative = Arc::new(AtomicBool::new(false));
    let reads = Reads::new();
    let recorder = Recorder::new(&blank, &reads);
    let flag = negative.clone();
    let first = recorder.ask(move |_| {
        if flag.load(Ordering::Relaxed) {
            -0.0_f64
        } else {
            0.0
        }
    });
    assert_eq!(first.to_bits(), 0);
    let log = reads.finish().unwrap();
    assert!(log.holds_snapshot(&blank));
    negative.store(true, Ordering::Relaxed);
    assert!(!log.holds_snapshot(&blank));
}

/// A check is worth its time only while it costs less than planning again.
#[test]
fn a_check_slower_than_its_plan_is_reported() {
    let reads = Reads::new();
    Recorder::new(&block(), &reads).sampling_pitch();
    let log = reads.finish().unwrap();
    assert!(!log.costs_more_than_its_plan(1e9), "an unplanned log");
    let log = log.planned_in(5.0, [0; 32]);
    assert!(!log.costs_more_than_its_plan(4.0));
    assert!(log.costs_more_than_its_plan(6.0));
}

#[test]
fn clearance_logs_cover_the_round_blank_and_defer_caller_owned_sources() {
    let blank = block();
    let cylinder = DexelStock::new(
        StockBlank::Cylinder {
            start: Point3::ZERO,
            end: Point3::Z * 4.,
            radius: 2.0,
        },
        blank.settings(),
    )
    .unwrap();
    let recorded = log(&blank, |s| {
        assert!(s.distance_source().unwrap().round_enclosure().is_none());
    })
    .unwrap();
    assert!(recorded.holds(&blank));
    assert!(!recorded.holds(&cylinder));
    let reads = Reads::exact();
    let recorder = Recorder::new(&blank, &reads);
    recorder.clearance_scenes(ContactBackend::Scalar).unwrap();
    assert!(reads.finish().is_none());
}

#[test]
fn bulky_questions_charge_their_arguments_and_keep_only_the_answer_digest() {
    let blank = block();
    let points = vec![Point3::new(7., 10., 8.); 4096];
    let batch = log(&blank, |stock| {
        assert!(
            stock
                .occupied_batch(&points)
                .into_iter()
                .all(|p| p.unwrap().inside)
        );
    })
    .unwrap();
    assert!(batch.retained_bytes() >= size_of_val(points.as_slice()));
    assert!(batch.holds(&blank));
    assert!(!batch.holds(&cut(&blank, 7.)));
    let field = log(&blank, |stock| {
        stock
            .heightfield(&level(0.), Grid2::new(near(), [64, 64]).unwrap())
            .unwrap();
    })
    .unwrap();
    assert!(field.retained_bytes() < 64 * 64 * size_of::<Option<f64>>());
    assert!(field.holds(&blank));
    assert!(!field.holds(&cut(&blank, 7.)));
}

#[test]
fn cumulative_evidence_overflow_discards_the_whole_log() {
    let reads = Reads::new();
    for _ in 0..2 {
        let argument = vec![0_u8; MAX_EVIDENCE_BYTES / 2].into_boxed_slice();
        let heap = argument.len();
        reads.push_local(Box::new(move |_| argument[0] == 0), heap, |_| false);
    }
    assert!(reads.finish().is_none());
}

/// Trial commits chained on each result, as a rest rough over a fin field
/// makes them (#379 chained about 2400). Sealing, replaying and dropping
/// the record walk the chain in a loop, so a chain far deeper than a
/// small stack could recurse through keeps its log and is replayed to its
/// last question.
#[test]
fn a_deep_chain_of_trial_commits_is_recorded_and_replayed_without_recursing() {
    const TRIALS: usize = 5000;
    let far = Point3::new(23.0, 10.0, 8.0);
    let chain = move |blank: &DexelStock, reads: &Reads| {
        let view = Recorder::new(blank, reads);
        let mut after = view
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        for _ in 1..TRIALS {
            after = after
                .commit(&slot(7.0), &tools(), CommitOptions::default())
                .unwrap();
        }
        assert!(after.occupied(far).unwrap().inside);
    };
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let blank = block();
            let reads = Reads::new();
            chain(&blank, &reads);
            let log = reads.finish().expect("a deep chain keeps its log");
            assert!(log.holds(&blank));
            assert!(log.holds(&cut(&blank, 12.0)), "a cut beside the slot");
            assert!(
                !log.holds(&cut(&blank, 23.0)),
                "the last trial's question sees the cut at X 23"
            );
            // An abandoned record drops without recursing too.
            chain(&blank, &Reads::new());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_material_match_still_rechecks_commit_records_and_trials() {
    let once = cut(&block(), 7.);
    let twice = cut(&once, 7.);
    let key = once.material_fingerprint();
    assert_eq!(key, twice.material_fingerprint());
    let history = log(&once, |stock| {
        stock.distance_source().unwrap().contains(Point3::ZERO);
        assert!(stock.last_commit().unwrap().removed_mm3 > 0.);
    })
    .unwrap()
    .planned_in(1., key);
    assert_eq!(history.held_by(&once, Some(key)), Some(HeldBy::Material));
    assert_eq!(history.held_by(&twice, Some(key)), None);
    // An external planner can read a trial's absolute clock. The two
    // predecessor histories put the trial at different times.
    let reads = Reads::exact();
    {
        let view = Recorder::new(&once, &reads);
        let next = view
            .commit(&slot(17.), &tools(), CommitOptions::default())
            .unwrap();
        assert!(next.last_commit().is_some());
    }
    let trial = reads.finish().unwrap().planned_in(1., key);
    assert_eq!(trial.held_by(&once, Some(key)), Some(HeldBy::Material));
    assert_eq!(trial.held_by(&twice, Some(key)), None);
}

#[test]
fn only_a_matching_key_skips_material_questions() {
    let stock = block();
    let reads = Reads::new();
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls = count.clone();
    let recorder = Recorder::new(&stock, &reads);
    recorder.ask(move |_| {
        calls.fetch_add(1, Ordering::Relaxed);
        true
    });
    recorder.probe(
        &Region::CutHistoryBox(Aabb3 {
            min: Point3::ZERO,
            max: Point3::ONE,
        }),
        0.0,
    );
    let key = stock.material_fingerprint();
    let log = reads.finish().unwrap().planned_in(1., key);
    assert_eq!(log.held_by(&stock, Some(key)), Some(HeldBy::Material));
    assert_eq!(count.load(Ordering::Relaxed), 1);
    for other in [None, Some(cut(&stock, 7.).material_fingerprint())] {
        assert_eq!(log.held_by(&stock, other), Some(HeldBy::Answers));
    }
    assert_eq!(count.load(Ordering::Relaxed), 3);
}

/// #483: a read near a level leaves out the floors earlier cuts prove flat,
/// so a plan that took it observes the cutting history: equal material is
/// not enough to reuse it, and its answer is asked again.
#[test]
fn a_read_near_a_level_observes_the_cutting_history() {
    let stock = cut(&block(), 7.0);
    let reads = Reads::new();
    let near = Recorder::new(&stock, &reads)
        .section_near(&level(6.0), Some(near()), 0.25, stock.sampling_error())
        .unwrap();
    // The slot's own floor is proven, so nothing near Z 6 stands there.
    assert!(near.region.signed_clearance(Point2::new(7.0, 10.0)) <= 0.0);
    assert!(reads.observed().cutting);
    let key = stock.material_fingerprint();
    let log = reads.finish().unwrap().planned_in(1., key);
    assert!(log.held_by(&stock, Some(key)).is_some());
    assert!(log.held_by(&stock, None).is_some());
}

#[test]
fn a_hole_depends_on_the_surface_and_tip_contact_not_every_sample() {
    let blank = block();
    let footprint = RoundFootprint {
        center: Point2::new(7., 10.),
        radius: 4.5,
        edge_tolerance: 0.25,
        slope: 1.,
    };
    let frame = level(0.);
    let grid = Grid2::new(
        Aabb2 {
            min: Point2::new(2.5, 5.5),
            max: Point2::new(11.5, 14.5),
        },
        [9, 9],
    )
    .unwrap();
    let field = log(&blank, |stock| {
        stock.heightfield(&frame, grid).unwrap();
    })
    .unwrap();
    let contact = log(&blank, |stock| {
        let heights = stock.contact_heights(&frame, grid, footprint).unwrap();
        assert_eq!(
            (heights.surface, heights.tip_at_contact),
            (Some(10.), Some(10.))
        );
    })
    .unwrap();
    // The side cut changes the field, but leaves the centre high. A
    // centre cut lowers first contact even with the same outside rim.
    let side = cut(&blank, 11.);
    assert!(!field.holds(&side));
    assert!(contact.holds_snapshot(&side));
    let center = cut(&blank, 7.);
    assert!(!contact.holds_snapshot(&center));
    let levels = center.contact_heights(&frame, grid, footprint).unwrap();
    assert_eq!(levels.surface, Some(10.));
    assert!(levels.tip_at_contact.unwrap() < 10.);
}

#[test]
fn a_run_depends_only_on_the_highest_disc_including_its_endpoints() {
    let blank = block();
    let frame = level(0.);
    let grid = Grid2::new(near(), [16, 32]).unwrap();
    let start = Point2::new(4., 10.);
    let end = Point2::new(7., 10.);
    let disc = log(&blank, |stock| {
        stock.top_within(&frame, grid, end, 0.5).unwrap();
    })
    .unwrap();
    let run = log(&blank, |stock| {
        assert_eq!(
            stock.top_along(&frame, grid, start, end, 6, 0.5).unwrap(),
            Some(10.)
        );
    })
    .unwrap();
    let slot = cut(&blank, 7.);
    assert!(!disc.holds(&slot));
    assert!(run.holds_snapshot(&slot), "the start is still high");
    let both = cut(&slot, 4.);
    assert!(!run.holds_snapshot(&both));
}

#[test]
fn a_height_test_changes_only_when_the_disc_crosses_the_limit() {
    let blank = block();
    let slot = cut(&blank, 7.);
    let frame = level(0.);
    let grid = Grid2::new(near(), [16, 32]).unwrap();
    let point = Point2::new(7., 10.);
    let above = log(&blank, |stock| {
        assert!(stock.top_below(&frame, grid, point, 0.5, 9., 1.1).unwrap());
    })
    .unwrap();
    assert!(above.holds_snapshot(&slot));
    let touching = log(&blank, |stock| {
        assert!(!stock.top_below(&frame, grid, point, 0.5, 9., 1.).unwrap());
    })
    .unwrap();
    assert!(!touching.holds_snapshot(&slot));
}

#[test]
fn contour_box_checks_fit_the_read_budget_and_still_notice_a_slot() {
    let blank = block();
    let point = Point3::new(7., 10., 8.);
    let region = Region::Box(Aabb3 {
        min: point,
        max: point + Point3::splat(0.1),
    });
    let probes = log(&blank, |stock| {
        // About as many probes as the Bracket outside profile.
        for _ in 0..80_000 {
            assert_eq!(stock.probe(&region, 0.).presence, Presence::Unknown);
        }
    })
    .expect("a contour fits in the existing evidence budget");
    assert!(probes.holds(&blank));
    assert!(!probes.holds(&cut(&blank, 7.)));
}

#[test]
fn a_travel_probe_records_contact_and_column_work_across_cuts() {
    let blank = block();
    let region = Region::FlatCutterSweep {
        from: Point3::new(7.0, 7.0, 8.0),
        to: Point3::new(7.0, 13.0, 8.0),
        axis: Unit3::Z,
        radius: 1.0,
        flute: 4.0,
    };
    let reads = log(&blank, |stock| {
        let result = stock.probe(&region, 0.01);
        assert!(result.columns_tested > 0);
        assert!(matches!(
            result.presence,
            Presence::Material {
                fraction: Some(_),
                ..
            }
        ));
    })
    .unwrap();
    assert!(reads.holds(&blank));
    assert!(reads.holds(&cut(&blank, 23.0)));
    let cleared = cut(&blank, 7.0);
    assert!(cleared.probe(&region, 0.01).is_clear());
    assert!(!reads.holds(&cleared));

    // Both slots prove clearance. Their different pitches change the
    // prepared audit's column count alone.
    let finer = cut(&block_at(0.25), 7.0);
    let checks = log(&cleared, |stock| {
        let original = stock.probe(&region, 0.01);
        let other = finer.probe(&region, 0.01);
        assert_eq!(original.presence, other.presence);
        assert_ne!(original.columns_tested, other.columns_tested);
    })
    .unwrap();
    assert!(checks.holds(&cleared));
    assert!(!checks.holds(&finer));
}
