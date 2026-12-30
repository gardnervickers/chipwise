//! A read log on a small block: which later stocks still give a planner the
//! answers it read, and which do not.

use chipwise_contact::{DistanceSource, LinearMove, PolylineMove, PoseCurve, ToolPose};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Curve3, FaceId, FaceInfo, Point2, SurfaceHint};
use chipwise_stockview::{
    AnalyticStock, DexelSettings, DexelStock, LocalStockClearance, StockAbove, StockBlank,
    swept_stock_above, swept_stock_clear, swept_stock_probe,
};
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
fn sampling_precision_records_once_per_view_and_rechecks_changed_resolution() {
    let blank = block();
    let finer = block_at(0.25);
    let record = |stock: &DexelStock| {
        let reads = Reads::new();
        let recorder = Recorder::new(stock, &reads);
        let error = StockView::sampling_error(stock);
        for _ in 0..100 {
            assert_eq!(recorder.sampling_error().to_bits(), error.to_bits());
        }
        assert_eq!(
            reads
                .recording
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .checks
                .len(),
            1
        );
        reads.finish().unwrap()
    };
    let coarse = record(&blank);
    let fine = record(&finer);
    assert!(coarse.holds(&blank));
    assert!(fine.holds(&finer));
    assert!(!coarse.holds(&finer));
    assert!(!fine.holds(&blank));
    assert!(coarse.holds_snapshot(&blank));
    assert!(fine.holds_snapshot(&finer));
    assert!(!coarse.holds_snapshot(&finer));
    assert!(!fine.holds_snapshot(&blank));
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
    let clip = Aabb3 {
        min: Point3::ZERO,
        max: Point3::splat(1.0),
    };
    let direct = blank.rest_regions_in(&part, 1e6, clip).unwrap();
    let finer = block_at(0.25).rest_regions_in(&part, 1e6, clip).unwrap();
    assert!(direct.regions.is_empty() && finer.regions.is_empty());
    assert_ne!(direct.grid, finer.grid);

    let opaque = log(&blank, |stock| {
        stock.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap();
        assert_eq!(stock.rest_regions_in(&part, 1e6, clip).unwrap(), direct);
    });
    assert!(opaque.is_none());
}

#[test]
fn cell_evidence_records_history_even_when_the_centre_sample_matches() {
    use chipwise_stockview::measure::{Basis, cells};

    let blank = block();
    let straight = cut(&blank, 7.0);
    let offset = cut(&blank, 8.625);
    let site = [0, 0, 0];
    let measure = |stock: &dyn StockView| {
        *cells(
            stock,
            level(0.0),
            [&[6.5, 7.5], &[9.5, 10.5], &[7.5, 8.5]],
            &[site],
        )
        .unwrap()
        .get(site)
        .unwrap()
    };
    let clear = measure(&straight);
    let straddling = measure(&offset);
    assert_eq!(clear.sample, straddling.sample);
    assert_eq!(clear.basis, Basis::CuttingHistory);
    assert_eq!(straddling.basis, Basis::Unresolved);
    let reads = Reads::new();
    assert_eq!(measure(&Recorder::new(&straight, &reads)), clear);
    assert!(reads.observed().cutting);
    assert!(reads.finish().is_none());
}

#[test]
fn recorder_forwards_analytic_cell_certificates() {
    use chipwise_stockview::measure::{Basis, cells};

    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::splat(2.0),
        }),
        0.01,
    )
    .unwrap();
    let site = [0, 0, 0];
    let measure = |view: &dyn StockView| {
        *cells(
            view,
            level(0.0),
            [&[1.0, 3.0], &[0.0, 1.0], &[0.0, 1.0]],
            &[site],
        )
        .unwrap()
        .get(site)
        .unwrap()
    };
    let direct = measure(&stock);
    assert_eq!(direct.basis, Basis::AnalyticBox);
    assert_eq!(direct.support.volume_mm3, [1.0; 2]);
    let reads = Reads::new();
    assert_eq!(measure(&Recorder::new(&stock, &reads)), direct);
    assert!(reads.observed().cutting);
    assert!(reads.finish().is_none());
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

/// Whether `stock` gives every verdict asked, asked fresh.
fn fresh(stock: &dyn StockView, asked: &[(Region, f64)]) -> Vec<bool> {
    asked
        .iter()
        .map(|(region, tolerance)| stock.proves_clear(region, *tolerance))
        .collect()
}

/// A log of the verdicts on `stock`, checked against fresh verdicts on
/// each candidate: it holds exactly where they all agree.
fn decide_across(stock: &DexelStock, asked: &[(Region, f64)], candidates: &[(&DexelStock, bool)]) {
    let recorded = fresh(stock, asked);
    let log = log(stock, |view| assert_eq!(fresh(view, asked), recorded)).unwrap();
    for (candidate, agrees) in candidates {
        assert_eq!(fresh(*candidate, asked) == recorded, *agrees);
        assert_eq!(log.holds(*candidate), *agrees);
        assert_eq!(log.holds_snapshot(*candidate), *agrees);
    }
}

fn sweep(from: Point3, to: Point3) -> Region {
    Region::FlatCutterSweep {
        from,
        to,
        axis: Unit3::Z,
        radius: 1.0,
        flute: 4.0,
    }
}

/// A caller that reads only whether a sweep is clear depends on nothing
/// else. A slot across its start moves the first contact and the column
/// count, which the exact answer prepared travel reads records, but not
/// the verdict. Clearing the whole path does change it.
#[test]
fn decision_of_a_sweep_survives_a_moved_witness_but_not_a_cleared_path() {
    let blank = block();
    let region = sweep(Point3::new(7.0, 7.0, 8.0), Point3::new(7.0, 13.0, 8.0));
    let start = local_cut(&blank, 7.0, 3.0);
    let (before, after) = (blank.probe(&region, 0.01), start.probe(&region, 0.01));
    assert!(matches!(before.presence, Presence::Material { .. }));
    assert!(matches!(after.presence, Presence::Material { .. }));
    assert_ne!(before, after, "the witness moved");
    let exact = log(&blank, |stock| {
        stock.probe(&region, 0.01);
    })
    .unwrap();
    assert!(!exact.holds(&start));

    let cleared = cut(&blank, 7.0);
    let far = cut(&blank, 23.0);
    decide_across(
        &blank,
        &[(region, 0.01)],
        &[
            (&blank, true),
            (&start, true),
            (&far, true),
            (&cleared, false),
        ],
    );
    // From the cleared stock the verdict is clear, and stays so only
    // while nothing comes back into the path.
    decide_across(
        &cleared,
        &[(region, 0.01)],
        &[
            (&cut(&cleared, 23.0), true),
            (&blank, false),
            (&start, false),
        ],
    );
}

/// The tolerance is part of the question. A flat bottom 0.1 mm into the
/// top is stock at 0.05 mm and clear at 0.2 mm; a slot under it clears
/// both, so only the tighter verdict crosses.
#[test]
fn decision_tolerance_is_asked_again_with_each_verdict() {
    let blank = block();
    let region = sweep(Point3::new(7.0, 7.0, 9.9), Point3::new(7.0, 13.0, 9.9));
    assert!(!blank.proves_clear(&region, 0.05));
    assert!(blank.proves_clear(&region, 0.2));
    let slot = cut(&blank, 7.0);
    let far = cut(&blank, 23.0);
    let candidates = [(&blank, true), (&far, true)];
    decide_across(&blank, &[(region, 0.05), (region, 0.2)], &candidates);
    decide_across(&blank, &[(region, 0.05), (region, 0.2)], &[(&slot, false)]);
    decide_across(&blank, &[(region, 0.2)], &[(&slot, true)]);
}

/// Boxes and cylinders, in stock, in air and across the slot floor, hold
/// exactly while every fresh verdict agrees, in either direction of a cut.
#[test]
fn decision_regions_hold_exactly_while_their_fresh_verdicts_do() {
    let blank = block();
    let cube = |min: Point3, size: f64| {
        Region::Box(Aabb3 {
            min,
            max: min + Point3::splat(size),
        })
    };
    let asked = [
        (cube(Point3::new(6.5, 9.5, 7.5), 1.0), 0.0),
        (cube(Point3::new(6.5, 9.5, 11.0), 1.0), 0.0),
        // Just above the slot floor at Z 6, and just into it.
        (cube(Point3::new(6.75, 9.75, 6.5), 0.5), 0.0),
        (cube(Point3::new(6.75, 9.75, 5.7), 0.5), 0.0),
        (
            Region::Cylinder {
                start: Point3::new(7.0, 10.0, 7.0),
                end: Point3::new(7.0, 10.0, 12.0),
                radius: 1.0,
            },
            0.0,
        ),
    ];
    let slot = cut(&blank, 7.0);
    assert_eq!(fresh(&blank, &asked), [false, true, false, false, false]);
    assert_eq!(fresh(&slot, &asked), [true, true, true, false, true]);
    let far = cut(&blank, 23.0);
    decide_across(
        &blank,
        &asked,
        &[(&far, true), (&slot, false), (&cut(&far, 7.0), false)],
    );
    decide_across(
        &slot,
        &asked,
        &[
            (&cut(&slot, 23.0), true),
            (&cut(&slot, 7.0), true),
            (&blank, false),
        ],
    );
    let key = blank.material_fingerprint();
    let log = log(&blank, |stock| {
        fresh(stock, &asked);
    })
    .unwrap()
    .planned_in(1., key);
    assert_eq!(log.held_by(&blank, Some(key)), Some(HeldBy::Material));
}

/// A verdict on the cutting history observes it. A matching material key
/// certifies a verdict on the material without asking, never one on the
/// history: given the key of the blank, the slot is still asked.
#[test]
fn decision_of_the_cutting_history_is_asked_again_under_a_matching_material_key() {
    let blank = block();
    let slot = cut(&blank, 7.0);
    let point = Point3::new(7.0, 10.0, 8.0);
    let bounds = Aabb3 {
        min: point,
        max: point,
    };
    let history = Region::CutHistoryBox(bounds);
    assert!(!blank.proves_clear(&history, 0.0));
    assert!(slot.proves_clear(&history, 0.0));
    let key = blank.material_fingerprint();
    for (region, observed, keyed) in [
        (Region::Box(bounds), false, Some(HeldBy::Material)),
        (history, true, None),
    ] {
        let reads = Reads::new();
        assert!(!Recorder::new(&blank, &reads).proves_clear(&region, 0.0));
        assert_eq!(reads.observed().cutting, observed);
        let log = reads.finish().unwrap().planned_in(1., key);
        assert_eq!(log.held_by(&blank, Some(key)), Some(HeldBy::Material));
        assert_eq!(log.held_by(&slot, Some(key)), keyed);
        assert_eq!(log.held_by(&slot, None), None);
    }
    decide_across(
        &slot,
        &[(history, 0.0)],
        &[
            (&cut(&slot, 7.0), true),
            (&cut(&slot, 23.0), true),
            (&blank, false),
        ],
    );
}

#[test]
fn oriented_columns_depend_on_the_cut_that_cleared_their_interior() {
    let blank = block();
    let slot = cut(&blank, 7.0);
    let corners = std::array::from_fn(|i| {
        let side = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
        Point3::new(7.0 + side(1) + 0.1 * side(4), 10.0 + side(2), 8.0 + side(4))
    });
    let key = slot.material_fingerprint();
    let reads = Reads::new();
    assert!(Recorder::new(&slot, &reads).cutting_history_covers(&corners));
    assert!(reads.observed().cutting);
    let log = reads.finish().unwrap().planned_in(1.0, key);
    assert!(log.held_by(&cut(&slot, 23.0), None).is_some());
    // Even a matching material key cannot supply a missing history proof.
    assert_eq!(log.held_by(&blank, Some(key)), None);
}

/// A box verdict is read from the pages under it, which certify a sibling
/// branch without asking again. Other regions keep no footprint.
#[test]
fn decision_boxes_keep_their_pages_and_other_regions_do_not() {
    let blank = wide_block();
    let recorded = local_cut(&blank, 26.0, 48.0);
    let sibling = local_cut(&blank, 22.0, 50.0);
    let hit = local_cut(&sibling, 5.0, 4.0);
    let p = Point3::new(5.0, 5.0, 8.0);
    let corner = Region::Box(Aabb3 {
        min: p,
        max: p + Point3::splat(0.1),
    });
    let boxes = log(&recorded, |stock| {
        assert!(!stock.proves_clear(&corner, 0.0));
        assert!(!stock.proves_clear(&corner, 0.0));
    })
    .unwrap();
    assert!(boxes.has_tiles());
    assert_eq!(boxes.held_by(&sibling, None), Some(HeldBy::Tiles));
    assert_eq!(boxes.held_by(&hit, None), None);
    let column = Region::Cylinder {
        start: p,
        end: p + Point3::Z,
        radius: 0.5,
    };
    let history = Region::CutHistoryBox(Aabb3 { min: p, max: p });
    for region in [column, history] {
        let other = log(&recorded, |stock| {
            stock.proves_clear(&corner, 0.0);
            stock.proves_clear(&region, 0.0);
        })
        .unwrap();
        assert!(!other.has_tiles());
        assert_eq!(other.held_by(&sibling, None), Some(HeldBy::Answers));
        assert_eq!(other.held_by(&hit, None), None);
    }
}

/// A verdict asked of a trial's result is asked of the candidate's trial.
#[test]
fn decision_asked_of_a_trial_is_asked_of_the_same_trial_on_the_candidate() {
    let blank = block();
    let far = Region::Box(Aabb3 {
        min: Point3::new(22.5, 9.5, 7.5),
        max: Point3::new(23.5, 10.5, 8.5),
    });
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        assert!(!after.proves_clear(&far, 0.0));
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(log.holds(&cut(&blank, 12.0)));
    assert!(!log.holds(&cut(&blank, 23.0)));
}

/// Each verdict is a box's bits once, however often it was asked, so a
/// finish's hundreds of thousands of box questions fit the budget. Only as
/// many distinct ones as it cannot hold drop the log.
#[test]
fn decision_repeats_are_kept_once_within_the_budget() {
    let corner = |i: usize| {
        let min = Point3::new(6.0 + i as f64 * 1e-4, 9.0, 7.0);
        Region::Box(Aabb3 {
            min,
            max: min + Point3::splat(0.1),
        })
    };
    let blank = block();
    const DISTINCT: usize = 10_000;
    let repeated = log(&blank, |stock| {
        for _ in 0..8 {
            for i in 0..DISTINCT {
                assert!(!stock.proves_clear(&corner(i), 0.0));
            }
        }
    })
    .unwrap();
    let once = DISTINCT * Decisions::BOX;
    assert!(repeated.retained_bytes() >= once);
    assert!(repeated.retained_bytes() < once + 16 * 1024);
    assert!(repeated.holds(&blank));
    assert!(!repeated.holds(&cut(&blank, 7.0)));

    // Twice as many questions as fit uncompacted, few of them distinct.
    let raw = MAX_EVIDENCE_BYTES / Decisions::BOX + 1;
    let reads = Reads::new();
    for i in 0..2 * raw {
        reads.decide(&corner(i % 1000), 0.0, false, false);
    }
    let kept = reads
        .finish()
        .expect("repeats are dropped before overflowing");
    assert!(kept.retained_bytes() < 1000 * Decisions::BOX + 4096);
    let reads = Reads::new();
    for i in 0..raw {
        reads.decide(&corner(i), 0.0, i % 2 == 0, false);
    }
    assert!(
        reads.finish().is_none(),
        "distinct verdicts past the budget"
    );

    // An entry's columns are kept once too, each at its own tolerance,
    // and still decide against a stock that cleared them.
    let column = |i: usize| {
        let x = 7.0 + i as f64 * 1e-4;
        Region::Cylinder {
            start: Point3::new(x, 10.0, 7.0),
            end: Point3::new(x, 10.0, 12.0),
            radius: 1.0,
        }
    };
    let raw = MAX_EVIDENCE_BYTES / Decisions::REGION + 1;
    let reads = Reads::new();
    for i in 0..2 * raw {
        reads.decide(&column(i % 1000), ((i / 1000) % 2) as f64, false, false);
    }
    let kept = reads.finish().expect("repeated columns are dropped");
    assert!(kept.retained_bytes() >= 2000 * Decisions::REGION);
    assert!(kept.retained_bytes() < 2000 * Decisions::REGION + 4096);
    assert!(kept.holds(&blank));
    assert!(!kept.holds(&cut(&blank, 7.0)));
    let reads = Reads::new();
    for i in 0..raw {
        reads.decide(&column(i), 0.0, false, false);
    }
    assert!(reads.finish().is_none(), "distinct columns past the budget");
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

/// `stock` after one straight move of the 4 mm flat.
fn cut_line(stock: &DexelStock, from: Point3, to: Point3) -> DexelStock {
    let mut path = slot(from.x);
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        unreachable!()
    };
    moves[0].curve = Curve3::line(from, to).unwrap();
    stock
        .commit(&path, &tools(), CommitOptions::default())
        .unwrap()
}

/// What a linker decides of one travel down the middle of the slot at X 7,
/// a millimetre over its floor, from yes/no questions: the box sweep, the
/// scoped box cache, the exact column test, the stock above the tip, an
/// entry's column and the replay's allowance.
#[derive(Debug, PartialEq)]
struct Travel {
    swept: bool,
    scoped: bool,
    exact: bool,
    above: StockAbove,
    column: bool,
    allowance: bool,
}

fn travel(stock: &dyn StockView) -> Travel {
    let tool = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 2.0 }, 12.0).unwrap(),
        AssemblyGeometry {
            stickout: 14.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let (from, to) = (Point3::new(7.0, 6.0, 7.0), Point3::new(7.0, 14.0, 7.0));
    let pose = |tip| ToolPose {
        tip,
        axis: Unit3::Z,
    };
    let motion = LinearMove::new(pose(from), pose(to), &tool).unwrap();
    let scope = Aabb3 {
        min: Point3::ZERO,
        max: Point3::new(30.0, 20.0, 30.0),
    };
    Travel {
        swept: swept_stock_clear(stock, &motion, &tool, false, 0.05),
        scoped: LocalStockClearance::new(stock, scope)
            .is_some_and(|local| local.swept_clear(&motion, &tool, false, 0.05)),
        exact: swept_stock_probe(stock, &motion, &tool, false, 0.0).is_clear(),
        above: swept_stock_above(stock, &motion, 0.0, 1.0),
        column: stock.proves_clear(
            &Region::Cylinder {
                start: from,
                end: from + Point3::Z * 6.0,
                radius: 1.0,
            },
            0.0,
        ),
        allowance: stock.proves_clear(&sweep(from, to), 0.01),
    }
}

/// Reuse is sound end to end: wherever a log of the travel's questions
/// holds, deciding the travel cold on that stock gives what was recorded.
/// Operations of another kind (a plunge, a cross slot) and the same
/// material by another history are reused or replanned by their answers
/// alone; a wall moved half a millimetre into the travel never is.
#[test]
fn decision_consumers_reuse_a_travel_only_where_planning_it_cold_agrees() {
    let blank = block();
    let slotted = cut(&blank, 7.0);
    let recorded = travel(&slotted);
    assert!(recorded.swept && recorded.scoped && recorded.exact);
    assert!(recorded.column && recorded.allowance);
    assert!(matches!(recorded.above, StockAbove::Clear { .. }));
    let log = log(&slotted, |stock| assert_eq!(travel(stock), recorded)).unwrap();

    let plunge =
        |stock: &DexelStock, x, y| cut_line(stock, Point3::new(x, y, 11.0), Point3::new(x, y, 3.0));
    let across = |stock: &DexelStock, y| {
        cut_line(stock, Point3::new(1.0, y, 6.0), Point3::new(13.0, y, 6.0))
    };
    // Other cuts away from the travel, and the slot cut again.
    for candidate in [
        cut(&slotted, 23.0),
        plunge(&slotted, 23.0, 10.0),
        cut(&slotted, 7.0),
    ] {
        assert_eq!(travel(&candidate), recorded);
        assert!(log.holds(&candidate));
    }
    // Stock left in the travel's way, or a wall moved into it.
    for candidate in [block(), cut(&block(), 8.5)] {
        let cold = travel(&candidate);
        assert!(!cold.swept && !cold.scoped && !cold.exact);
        assert!(!cold.column && !cold.allowance);
        assert!(!log.holds(&candidate));
    }
    // Material removed beside and below the travel, and a wall just
    // outside its margin: reused only with the same answer.
    for candidate in [
        across(&slotted, 10.0),
        plunge(&slotted, 7.0, 10.0),
        cut(&block(), 7.5),
    ] {
        if log.holds(&candidate) {
            assert_eq!(travel(&candidate), recorded);
        }
    }

    // From the blank every verdict is no, and stays so under a plunge
    // through the travel's middle, which still meets the stock at its ends.
    let refused = travel(&blank);
    let log = self::log(&blank, |stock| assert_eq!(travel(stock), refused)).unwrap();
    for candidate in [cut(&blank, 23.0), plunge(&blank, 7.0, 10.0), slotted] {
        let cold = travel(&candidate);
        assert!(!log.holds(&candidate) || cold == refused);
    }
    assert!(log.holds(&cut(&blank, 23.0)));
}

/// A round blank keeps rapids out of its corner air. The recorder passes
/// the enclosure on, and a stock with another blank asks for it again.
#[test]
fn the_enclosing_blank_is_read_through_the_recorder() {
    let round = |radius| StockBlank::Cylinder {
        start: Point3::ZERO,
        end: Point3::Z * 10.0,
        radius,
    };
    let bar = AnalyticStock::new(round(6.0), 0.01).unwrap();
    let reads = Reads::new();
    assert_eq!(
        Recorder::new(&bar, &reads).enclosing_blank(),
        Some(round(6.0))
    );
    let log = reads.finish().unwrap();
    assert!(log.holds(&bar));
    assert!(!log.holds(&AnalyticStock::new(round(7.0), 0.01).unwrap()));
    assert!(!log.holds(&block()), "a dexel block names no enclosure");

    // The initial blank and the sampled successor have the same nominal
    // radius, but only the latter depends on the grid spacing.
    let sampled = |pitch| {
        DexelStock::new(
            round(6.0),
            DexelSettings {
                spacing: Some(pitch),
                finish_tolerance: 0.01,
            },
        )
        .unwrap()
    };
    let first = sampled(0.2);
    assert!(!log.holds(&first));
    let reads = Reads::new();
    let envelope = Recorder::new(&first, &reads).enclosing_blank().unwrap();
    assert_ne!(envelope, round(6.0));
    let log = reads.finish().unwrap();
    assert!(log.holds(&sampled(0.2)));
    assert!(!log.holds(&sampled(0.4)));
    assert!(!log.holds(&bar));
}

/// A 2 mm flat end mill on a 2 mm shank.
fn small_tool() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 2.0 }, 12.0).unwrap(),
        AssemblyGeometry {
            stickout: 14.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn at(tip: Point3) -> ToolPose {
    ToolPose {
        tip,
        axis: Unit3::Z,
    }
}

/// A motion that answers as the one it wraps but cannot be kept, so the
/// boxes of its sweeps are recorded one by one.
struct Unkept<'a>(&'a dyn PoseCurve);

impl PoseCurve for Unkept<'_> {
    fn pose(&self, s: f64) -> ToolPose {
        self.0.pose(s)
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        self.0.displacement_bound(s0, s1)
    }

    fn covered_radius(&self) -> Option<f64> {
        self.0.covered_radius()
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        self.0.fixed_curve()
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        self.0.fixed_axis_bounds()
    }
}

/// The floor of the slot at X 7, from the centre of one round end to the
/// other.
fn slot_floor() -> LinearMove {
    let (from, to) = (Point3::new(7.0, 4.0, 6.0), Point3::new(7.0, 16.0, 6.0));
    LinearMove::new(at(from), at(to), &small_tool()).unwrap()
}

/// Stock above the slot floor within 1.65 mm of its centre line. That lies
/// inside the 2 mm slot and its round ends, while the corners of the box
/// around it reach into the stock beyond the ends.
fn above_floor(stock: &dyn StockView, path: &dyn PoseCurve) -> StockAbove {
    swept_stock_above(stock, path, 0.5, 1.65)
}

/// `stock` with cuts across both ends of the slot at X 7, which clear the
/// corners of that box.
fn squared(stock: &DexelStock) -> DexelStock {
    let across = |stock: &DexelStock, y| {
        cut_line(stock, Point3::new(1.0, y, 6.0), Point3::new(13.0, y, 6.0))
    };
    across(&across(stock, 4.0), 16.0)
}

/// The box around a sweep can change where the sweep's answer does not:
/// squaring the slot's ends clears its corners. Kept whole, the sweep is
/// reused across that change both ways, as planning it cold agrees; kept
/// box by box, it is not. Stock the tool meets is never reused.
#[test]
fn swept_reuse_follows_the_answer_not_its_boxes() {
    let slotted = cut(&block(), 7.0);
    let square = squared(&slotted);
    let path = slot_floor();
    let clear = above_floor(&slotted, &path);
    assert!(matches!(clear, StockAbove::Clear { .. }));
    assert_eq!(above_floor(&square, &path), clear);
    let blocked = [block(), cut(&block(), 7.5)];
    for (recorded, other) in [(&slotted, &square), (&square, &slotted)] {
        let whole = log(recorded, |stock| {
            assert_eq!(above_floor(stock, &path), clear)
        })
        .unwrap();
        let boxes = log(recorded, |stock| {
            assert_eq!(above_floor(stock, &Unkept(&path)), clear);
        })
        .unwrap();
        assert!(whole.holds(recorded) && boxes.holds(recorded));
        assert!(whole.holds(other), "the answer is the same");
        assert!(!boxes.holds(other), "the box around the sweep changed");
        for candidate in &blocked {
            assert_ne!(above_floor(candidate, &path), clear);
            assert!(!whole.holds(candidate) && !boxes.holds(candidate));
        }
    }
}

/// The motion is kept, not its ends. A travel down the slot and one with
/// the same ends that turns out along Y 10 and back are told apart: a
/// cross slot there clears the second alone.
#[test]
fn swept_reuse_asks_the_motion_itself_again() {
    let tool = small_tool();
    let slotted = cut(&block(), 7.0);
    let (from, to) = (Point3::new(7.0, 6.0, 7.0), Point3::new(7.0, 14.0, 7.0));
    let line = LinearMove::new(at(from), at(to), &tool).unwrap();
    let turn = Point3::new(7.0, 10.0, 7.0);
    let out = Point3::new(12.0, 10.0, 7.0);
    let detour = PolylineMove::new(&[from, turn, out, turn, to].map(at), &tool).unwrap();
    for motion in [&line as &dyn PoseCurve, &detour] {
        assert_eq!((motion.pose(0.0), motion.pose(1.0)), (at(from), at(to)));
    }
    let clear = |stock: &dyn StockView, motion: &dyn PoseCurve| {
        swept_stock_clear(stock, motion, &tool, false, 0.05)
    };
    let crossed = cut_line(
        &slotted,
        Point3::new(1.0, 10.0, 6.0),
        Point3::new(13.0, 10.0, 6.0),
    );
    let far = cut(&slotted, 23.0);
    assert!(clear(&slotted, &line) && !clear(&slotted, &detour));
    assert!(clear(&crossed, &line) && clear(&crossed, &detour));
    let motions: [(&dyn PoseCurve, bool); 2] = [(&line, true), (&detour, false)];
    for (motion, same) in motions {
        let recorded = clear(&slotted, motion);
        let log = log(&slotted, |stock| assert_eq!(clear(stock, motion), recorded)).unwrap();
        assert!(log.holds(&far));
        assert_eq!(clear(&crossed, motion) == recorded, same);
        assert_eq!(log.holds(&crossed), same);
    }
    // The detour's segments are kept with it, and charged.
    let (_, bytes) = detour.owned().unwrap();
    let log = log(&slotted, |stock| {
        clear(stock, &detour);
    })
    .unwrap();
    assert!(log.retained_bytes() > bytes);
}

/// A scope's cache saves work and decides nothing. A sweep asked whole
/// records no box, and the box by box sweep of a motion that cannot be
/// kept records the same boxes whether or not a whole sweep filled the
/// cache first.
#[test]
fn swept_reuse_records_every_box_a_cache_gives_a_motion_that_cannot_be_kept() {
    let slotted = cut(&block(), 7.0);
    let path = slot_floor();
    let expected = above_floor(&slotted, &path);
    let scope = Aabb3 {
        min: Point3::ZERO,
        max: Point3::new(30.0, 20.0, 30.0),
    };
    let record = |whole_first: bool| {
        let reads = Reads::new();
        let view = Recorder::new(&slotted, &reads);
        let local = LocalStockClearance::new(&view, scope).unwrap();
        let boxes = || {
            let recording = reads.recording.lock().unwrap();
            let decisions = &recording.as_ref().unwrap().decisions;
            decisions.iter().map(Decisions::boxes).sum::<usize>()
        };
        if whole_first {
            assert_eq!(local.swept_above(&path, 0.5, 1.65), expected);
            assert_eq!(boxes(), 0, "a sweep kept whole records no box");
        }
        assert_eq!(local.swept_above(&Unkept(&path), 0.5, 1.65), expected);
        let count = boxes();
        drop(local);
        drop(view);
        (count, reads.finish().unwrap())
    };
    let (cold, _) = record(false);
    let (warm, log) = record(true);
    assert!(cold > 0);
    assert_eq!(warm, cold);
    assert!(log.holds(&slotted));
    assert!(
        !log.holds(&squared(&slotted)),
        "a box that changed is noticed"
    );
}

/// A sweep asked of a trial's result is asked whole of the same trial on
/// the candidate.
#[test]
fn swept_reuse_of_a_trial_asks_the_candidates_trial() {
    let blank = block();
    let (from, to) = (Point3::new(23.0, 4.0, 6.0), Point3::new(23.0, 16.0, 6.0));
    let far = LinearMove::new(at(from), at(to), &small_tool()).unwrap();
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        let above = above_floor(after.as_ref(), &far);
        assert!(matches!(above, StockAbove::Occupied { .. }));
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(log.holds(&cut(&blank, 12.0)));
    assert!(!log.holds(&cut(&blank, 23.0)));
}

/// The stock above a cut reads the cutting history, so a matching material
/// key still asks it again. A clearance sweep reads the material alone,
/// which the key certifies.
#[test]
fn swept_reuse_of_the_stock_above_is_asked_again_under_a_matching_material_key() {
    let tool = small_tool();
    let slotted = cut(&block(), 7.0);
    let key = slotted.material_fingerprint();
    let path = slot_floor();
    let travel = LinearMove::new(
        at(Point3::new(7.0, 6.0, 7.0)),
        at(Point3::new(7.0, 14.0, 7.0)),
        &tool,
    )
    .unwrap();
    let reads = Reads::new();
    let clear = above_floor(&Recorder::new(&slotted, &reads), &path);
    assert!(reads.observed().cutting);
    let above = reads.finish().unwrap().planned_in(1.0, key);
    let reads = Reads::new();
    assert!(swept_stock_clear(
        &Recorder::new(&slotted, &reads),
        &travel,
        &tool,
        false,
        0.05
    ));
    assert!(!reads.observed().cutting);
    let material = reads.finish().unwrap().planned_in(1.0, key);
    // The blank, given the slotted stock's key.
    let blank = block();
    assert!(!swept_stock_clear(&blank, &travel, &tool, false, 0.05));
    assert_ne!(above_floor(&blank, &path), clear);
    assert_eq!(material.held_by(&blank, Some(key)), Some(HeldBy::Material));
    assert_eq!(material.held_by(&blank, None), None);
    assert_eq!(above.held_by(&blank, Some(key)), None);
    assert_eq!(above.held_by(&slotted, Some(key)), Some(HeldBy::Material));
}

/// A kept motion gives every answer of the original, to the bit. A
/// wrapper that does not say how to keep its motion is not kept.
#[test]
fn swept_motions_are_kept_with_every_answer() {
    let tool = small_tool();
    let tilted = ToolPose {
        tip: Point3::new(1.0, 2.0, 3.0),
        axis: Unit3::new(Point3::new(0.0, 0.6, 0.8)).unwrap(),
    };
    let line = LinearMove::new(at(Point3::ZERO), tilted, &tool).unwrap();
    let level = LinearMove::new(at(Point3::ZERO), at(Point3::X), &tool).unwrap();
    let poly = PolylineMove::new(&[at(Point3::ZERO), tilted, at(Point3::X)], &tool).unwrap();
    let by_reference: &dyn PoseCurve = &&level;
    for motion in [&line as &dyn PoseCurve, &level, &poly, by_reference] {
        let (kept, bytes) = motion.owned().unwrap();
        assert!(bytes >= size_of_val(&*kept));
        let answers = |motion: &dyn PoseCurve| {
            format!(
                "{:?}",
                (
                    [0.0, 0.3, 0.5, 1.0].map(|s| motion.pose(s)),
                    [(0.0, 1.0), (0.25, 0.75)].map(|(a, b)| motion.displacement_bound(a, b)),
                    motion.covered_radius(),
                    motion.fixed_curve(),
                    motion.fixed_axis_bounds(),
                    motion.abandoned(),
                )
            )
        };
        assert_eq!(answers(&*kept), answers(motion));
    }
    assert!(Unkept(&line).owned().is_none());
}

#[test]
fn cancellation_between_trial_reads_never_certifies_an_unchecked_suffix() {
    use std::sync::atomic::AtomicUsize;
    let token = CancellationToken::default();
    let stop = token.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let marker = calls.clone();
    let first = Evidence::Replay(Box::new(move |_| {
        marker.fetch_add(1, Ordering::Relaxed);
        stop.cancel();
        true
    }));
    let marker = calls.clone();
    let last = Evidence::Replay(Box::new(move |_| {
        marker.fetch_add(10, Ordering::Relaxed);
        false
    }));
    let trial = Evidence::Trial {
        replay: Box::new(|_| Some(Some(Arc::new(block())))),
        successor: 1,
    };
    let key = [1; 32];
    let log = ReadLog {
        records: vec![
            vec![trial].into_boxed_slice(),
            vec![first, last].into_boxed_slice(),
        ]
        .into(),
        material_key: Some(key),
        tiles: None,
        bytes: 0,
        plan_ms: None,
    };
    let stock = block();
    assert_eq!(log.held_by_until(&stock, Some(key), &token), None);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(log.held_by_until(&stock, None, &token), None);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // A fresh request sees the mismatch, even with a matching material key.
    assert_eq!(log.held_by(&stock, Some(key)), None);
    assert_eq!(calls.load(Ordering::Relaxed), 12);
}

impl Reads {
    pub(crate) fn cancel_on_replay(&self, token: CancellationToken) {
        self.push_replay(
            Box::new(move |_| {
                token.cancel();
                true
            }),
            0,
        );
    }
}

#[test]
fn replay_continuous_decisions_on_the_actual_trial_and_its_forks() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Clearance, Policy},
    };
    let blank = block();
    let away = cut(&blank, 23.);
    let other = cut(&blank, 21.);
    let under = cut(&blank, 7.);
    let pose = |z| Pose {
        tip: Point3::new(7., 10., z),
        axis: Unit3::Z,
    };
    let policy = Policy {
        body_gap: 0.,
        cutter_gap: 0.,
        allow_retrace: true,
    };
    let log = log(&away, |stock| {
        let trial = stock
            .commit(&slot(15.), &tools(), CommitOptions::default())
            .unwrap();
        let incoming = StockMotion::for_path(trial.as_ref(), &small_tool()).unwrap();
        let mut drill = incoming.clone();
        let budget = || Budget::new(100_000, 1024 * 1024, &|| false);
        assert_eq!(
            drill.advance(pose(11.), pose(7.), true, true, 0., policy, &mut budget()),
            Ok(Clearance::Clear)
        );
        assert_eq!(
            drill.advance(pose(7.), pose(11.), false, true, 0., policy, &mut budget()),
            Ok(Clearance::Retrace)
        );
        // A discarded branch's plunge never clears the parent's query.
        assert!(matches!(
            incoming.travel(pose(7.).tip, pose(11.).tip, Unit3::Z, 0., &mut budget()),
            Ok(Clearance::Contact { .. })
        ));
    })
    .unwrap();
    assert!(!log.has_tiles());
    assert!(log.holds_snapshot(&other), "remote slot should not matter");
    assert!(!log.holds_snapshot(&under), "the rejected leg now clears");
    let exact = self::log(&away, |stock| {
        stock.continuous_stock().unwrap();
    })
    .unwrap();
    assert!(
        !exact.holds_snapshot(&other),
        "unrestricted reads bind the prefix"
    );
}

#[test]
fn sampled_equality_does_not_prove_a_continuous_motion() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Clearance},
    };
    // The centre falls between every pair of rays in X and Y. Both
    // footprints leave the same sampled base, one leaves a 0.2 mm web.
    let square = |extra: f64| {
        let mut stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(4., 4., 1.),
            }),
            DexelSettings {
                spacing: Some(0.5),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let side = [-extra, 4. + extra];
        let p = |x: usize, y: usize| Point3::new(side[x], side[y], 0.125);
        for [from, to] in [
            [p(0, 0), p(1, 0)],
            [p(1, 0), p(1, 1)],
            [p(1, 1), p(0, 1)],
            [p(0, 1), p(0, 0)],
        ] {
            stock = cut_line(&stock, from, to);
        }
        stock
    };
    let (cleared, pillar) = (square(-0.1_f64), square(0.1));
    let key = cleared.material_fingerprint();
    assert_eq!(key, pillar.material_fingerprint());
    let read = |stock: &dyn StockView| {
        StockMotion::for_path(stock, &small_tool())
            .unwrap()
            .travel(
                Point3::new(-2., 2., 0.625),
                Point3::new(6., 2., 0.625),
                Unit3::Z,
                0.,
                &mut Budget::new(4_000_000, 1024 * 1024, &|| false),
            )
            .unwrap()
    };
    let reads = Reads::new();
    assert_eq!(read(&Recorder::new(&cleared, &reads)), Clearance::Clear);
    assert!(reads.observed().history);
    let log = reads.finish().unwrap().planned_in(1., key);
    assert!(matches!(read(&pillar), Clearance::Contact { .. }));
    assert_eq!(log.held_by(&cleared, Some(key)), Some(HeldBy::Material));
    assert_eq!(log.held_by(&pillar, Some(key)), None);
    assert_eq!(log.held_by(&pillar, None), None);
}

#[test]
fn a_budget_stop_records_only_a_rejection_and_cancellation_records_nothing() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Stop},
    };
    let stock = block();
    for (work, canceled) in [(0, false), (1024, true)] {
        let reads = Reads::new();
        let branch = StockMotion::for_path(&Recorder::new(&stock, &reads), &small_tool()).unwrap();
        let result = branch.travel(
            Point3::Z * 12.,
            Point3::Z * 13.,
            Unit3::Z,
            0.,
            &mut Budget::new(work, 1024, &|| canceled),
        );
        if canceled {
            assert_eq!(result, Err(Stop::Canceled));
        } else {
            assert!(matches!(result, Err(Stop::Unknown(_))));
        }
        drop(branch);
        assert!(reads.observed().history);
        if canceled {
            assert!(reads.finish().is_none());
        } else {
            assert!(reads.finish().unwrap().holds(&cut(&stock, 23.)));
        }
    }
    // Freezing an outstanding branch cannot return a partial record.
    let reads = Reads::new();
    let branch = StockMotion::for_path(&Recorder::new(&stock, &reads), &small_tool()).unwrap();
    assert!(reads.finish().is_none());
    drop(branch);
    // A custom planner can inspect work, bytes, or the whole prefix.
    let reads = Reads::exact();
    let recorder = Recorder::new(&stock, &reads);
    StockMotion::new(&recorder, &small_tool()).unwrap();
    let log = reads.finish().unwrap();
    assert!(log.holds(&stock));
    assert!(!log.holds(&cut(&stock, 23.)));
}

/// Appending to an ordered prefix joins adjacent subtrees. A longer prefix
/// can need another join even when all the commanded travel stays in air.
#[test]
fn replay_renews_work_but_carries_the_candidates_retained_history() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Clearance, Policy, Reason, Stop},
    };
    let one = cut(&block(), 7.);
    let three = cut(&cut(&one, 15.), 23.);
    let air = |stock: &dyn StockView, cap| {
        let mut path = StockMotion::for_path(stock, &small_tool()).unwrap();
        let mut used = 0;
        let pose = |x| Pose {
            tip: Point3::new(x, 4., 15.),
            axis: Unit3::Z,
        };
        let travel = Policy {
            cutter_gap: 0.1,
            body_gap: 0.1,
            allow_retrace: false,
        };
        for x in [2., 3.] {
            let mut budget = Budget::new(100_000, cap, &|| false);
            budget.reserve(used)?;
            assert_eq!(
                path.advance(pose(x), pose(x + 1.), false, true, 0., travel, &mut budget)?,
                Clearance::Clear
            );
            used = budget.stats().bytes;
        }
        Ok::<_, Stop>(used)
    };
    let ample = 1024 * 1024;
    let cap = air(&one, ample).unwrap();
    assert!(air(&three, ample).unwrap() > cap);
    assert_eq!(air(&three, cap), Err(Stop::Unknown(Reason::Memory)));
    for (limit, expected) in [(ample, true), (cap, false)] {
        let recorded = log(&one, |stock| assert_eq!(air(stock, limit), Ok(cap))).unwrap();
        assert_eq!(recorded.holds(&three), expected);
        assert!(recorded.holds(&one));
    }
}

#[test]
fn motion_log_pressure_discards_the_record_even_on_a_trial_successor() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Clearance},
    };
    let blank = block();
    let allowance = |bytes, successor| {
        let reads = Reads::new();
        reads.seen.motion.get_or_init(|| MotionBudget::new(bytes));
        let stock = Recorder::new(&blank, &reads);
        let query = |view: &dyn StockView| {
            let branch = StockMotion::for_path(view, &small_tool()).unwrap();
            assert_eq!(
                branch.travel(
                    Point3::Z * 12.,
                    Point3::Z * 13.,
                    Unit3::Z,
                    0.,
                    &mut Budget::new(10_000, 1024 * 1024, &|| false),
                ),
                Ok(Clearance::Clear)
            );
        };
        query(&stock);
        if successor {
            let trial = stock
                .commit(&slot(15.), &tools(), CommitOptions::default())
                .unwrap();
            query(trial.as_ref());
        }
        assert!(reads.observed().history);
        reads.finish()
    };
    assert!(allowance(0, false).is_none());
    // The first sufficient power of two is less than twice the cost of
    // one sequence. The same sequence on a trial must share the cap.
    let cap = (0..24)
        .map(|bit| 1 << bit)
        .find(|&bytes| allowance(bytes, false).is_some())
        .unwrap();
    assert!(allowance(cap, true).is_none());
    assert!(allowance(cap * 2, true).unwrap().holds(&blank));
}

/// A shifted slot gives the same air at the cutter, but now admits a
/// previously rejected margin. The old *chosen* high route is still clear.
#[test]
fn a_rejected_early_margin_probe_changes_the_warm_route() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Budget, Clearance},
    };
    let first = cut(&block(), 7.);
    let shifted = cut(&block(), 7.1);
    let choose = |view: &dyn StockView| {
        let motion = StockMotion::for_path(view, &small_tool()).unwrap();
        let route = |z, margin| {
            let trial = motion.clone();
            let mut budget = Budget::new(2_000_000, 1024 * 1024, &|| false);
            let p = |y| Point3::new(7.975, y, z);
            [8., 10.].into_iter().all(|y| {
                trial.travel(p(y), p(y + 2.), Unit3::Z, margin, &mut budget) == Ok(Clearance::Clear)
            })
        };
        assert!(route(7., 0.));
        if route(7., 0.05) {
            7
        } else {
            assert!(route(12., 0.05));
            12
        }
    };
    let reads = Reads::new();
    let old = choose(&Recorder::new(&first, &reads));
    let log = reads.finish().unwrap();
    assert_eq!(old, 12);
    assert!(log.holds(&first));
    let warm = if log.holds(&shifted) {
        old
    } else {
        choose(&shifted)
    };
    let fresh = choose(&cut(&block(), 7.1));
    assert_eq!(fresh, 7);
    assert_eq!(warm, fresh);
}
