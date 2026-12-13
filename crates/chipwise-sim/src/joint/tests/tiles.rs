use super::*;

/// How much of a replay a store held.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kept {
    Nothing,
    Some,
    All,
}

/// The judged replay of a decoded coupon, through tile and verdict stores,
/// against the same replay without them: summary, regions, contacts, removed
/// volume by line, playback volume and every run, at one and four threads.
#[test]
fn kept_tiles_judge_edited_programs_as_a_fresh_replay_does() {
    let pool = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
    };
    let serial = pool(1).install(judge_edits);
    let parallel = pool(4).install(judge_edits);
    assert!(serial == parallel, "thread count changed the replay");
}

#[test]
fn target_samples_survive_tolerance_changes_but_require_the_same_mesh_and_grid() {
    use std::sync::atomic::Ordering;
    let machine = Xyz::new(IDENTITY).unwrap();
    let memo = Store::default();
    let part = target_with_internal_cavity();
    let run = |part: &PartMesh, shape, finish_tolerance| {
        let settings = Settings {
            spacing: Some(0.25),
            finish_tolerance,
        };
        let actual = simulate_with_tiles(
            &machine,
            &[],
            shape,
            &[],
            Some(part),
            settings,
            None,
            None,
            &NEVER_CANCELED,
            Some(&memo),
            Some(&memo),
        )
        .unwrap();
        let fresh = simulate_with_transfer_and_removal_until(
            &machine,
            &[],
            shape,
            &[],
            Some(part),
            settings,
            None,
            None,
            &NEVER_CANCELED,
        )
        .unwrap();
        let report =
            |s: &Simulation| serde_json::to_vec(&(&s.summary, &s.regions, &s.collisions)).unwrap();
        assert_eq!(report(&actual), report(&fresh));
        (
            actual.summary.leftover_max_mm,
            memo.block_counts.take(),
            memo.distance_hits.swap(0, Ordering::Relaxed),
        )
    };
    // At 0.25 mm pitch the deepest centre in a 2 mm cavity is 0.875
    // mm from its nearest wall. Equality is inside the finish tolerance.
    let limit = 0.875_f64;
    assert_eq!(run(&part, SHAPE, limit), (0., Nothing, 0));
    let (max, blocks, hits) = run(&part, SHAPE, limit.next_down());
    assert_eq!(max, limit);
    assert_eq!(blocks, Nothing);
    assert!(hits > 0);
    assert_eq!(run(&part, SHAPE, limit.next_down()), (limit, All, 0));
    let changed = target_with_cavity_from(3.);
    assert_eq!(part.bounds(), changed.bounds());
    assert_eq!(run(&changed, SHAPE, limit.next_down()), (0., Nothing, 0));
    let shifted = StockShape::Box {
        min: [0.125, 0., 0.],
        max: [6.125, 4., 4.],
    };
    let (_, blocks, hits) = run(&part, shifted, limit.next_down());
    assert_eq!((blocks, hits), (Nothing, 0));
}

#[test]
fn cancellation_on_a_distance_hit_publishes_no_partial_verdict() {
    use std::sync::atomic::Ordering;
    struct Interrupt<'a>(&'a Store, &'a AtomicBool);
    impl VerdictStore for Interrupt<'_> {
        fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>> {
            let result = VerdictStore::lookup(self.0, key);
            if result
                .as_ref()
                .is_some_and(|block| block.is_opportunistic())
            {
                self.1.store(true, Ordering::Relaxed);
            }
            result
        }
        fn insert(&self, _: [u8; 32], _: Arc<VerdictBlock>) {
            panic!("interrupted judgement published an entry");
        }
    }
    let machine = Xyz::new(IDENTITY).unwrap();
    let memo = Store::default();
    let part = target_with_internal_cavity();
    let judge = |finish_tolerance, stop: &AtomicBool, store: &dyn VerdictStore| {
        simulate_with_tiles(
            &machine,
            &[],
            SHAPE,
            &[],
            Some(&part),
            Settings {
                spacing: Some(0.25),
                finish_tolerance,
            },
            None,
            None,
            stop,
            Some(&memo),
            Some(store),
        )
    };
    judge(1., &NEVER_CANCELED, &memo).unwrap();
    let stop = AtomicBool::new(false);
    assert!(judge(0., &stop, &Interrupt(&memo, &stop)).is_err());
    assert!(stop.load(Ordering::Relaxed));
    let retry = judge(0., &NEVER_CANCELED, &memo).unwrap();
    assert_eq!(retry.summary.leftover_max_mm, 0.875);
    assert_eq!(memo.block_counts.take(), Nothing);
}

/// Lookups that found and missed an entry.
#[derive(Default)]
struct Counts {
    hits: std::sync::atomic::AtomicUsize,
    misses: std::sync::atomic::AtomicUsize,
}

impl Counts {
    fn count<T>(&self, found: Option<T>) -> Option<T> {
        use std::sync::atomic::Ordering;
        match found {
            Some(_) => &self.hits,
            None => &self.misses,
        }
        .fetch_add(1, Ordering::Relaxed);
        found
    }

    /// How much was found since the last call.
    fn take(&self) -> Kept {
        use std::sync::atomic::Ordering;
        match (
            self.hits.swap(0, Ordering::Relaxed),
            self.misses.swap(0, Ordering::Relaxed),
        ) {
            (0, _) => Kept::Nothing,
            (_, 0) => Kept::All,
            _ => Kept::Some,
        }
    }
}

use crate::{
    motion::OperationLines,
    verdict::{RemovalAuthorization, VerdictBlock, VerdictStore},
};
use Kept::{All, Nothing};
use chipwise_dexel::stock::{
    Checkpoint, CheckpointStore, CompiledPath, CompiledStore, ReplayTile, ReplayTileStore, axes,
};
use std::sync::Mutex;

#[derive(Default)]
struct Store {
    compiled: Mutex<BTreeMap<[u8; 32], Arc<CompiledPath>>>,
    prefixes: Mutex<BTreeMap<[u8; 32], Arc<Checkpoint>>>,
    tiles: Mutex<BTreeMap<[u8; 32], Arc<ReplayTile>>>,
    blocks: Mutex<BTreeMap<[u8; 32], Arc<VerdictBlock>>>,
    prefix_counts: Counts,
    compiled_counts: Counts,
    tile_counts: Counts,
    block_counts: Counts,
    distance_hits: std::sync::atomic::AtomicUsize,
}
impl CheckpointStore for Store {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<Checkpoint>> {
        self.prefix_counts
            .count(self.prefixes.lock().unwrap().get(key).cloned())
    }
    fn insert(&self, key: [u8; 32], value: Arc<Checkpoint>) {
        self.prefixes.lock().unwrap().insert(key, value);
    }
}
impl CompiledStore for Store {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<CompiledPath>> {
        self.compiled_counts
            .count(self.compiled.lock().unwrap().get(key).cloned())
    }
    fn insert(&self, key: [u8; 32], value: Arc<CompiledPath>) {
        self.compiled.lock().unwrap().insert(key, value);
    }
}
impl ReplayTileStore for Store {
    fn compiled(&self) -> Option<&dyn CompiledStore> {
        Some(self)
    }

    fn checkpoints(&self) -> Option<&dyn CheckpointStore> {
        Some(self)
    }

    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayTile>> {
        let tiles = self.tiles.lock().unwrap();
        self.tile_counts.count(tiles.get(key).cloned())
    }
    fn insert(&self, key: [u8; 32], tile: Arc<ReplayTile>) {
        self.tiles.lock().unwrap().insert(key, tile);
    }
}
impl VerdictStore for Store {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>> {
        let blocks = self.blocks.lock().unwrap();
        let found = blocks.get(key).cloned();
        if found.as_ref().is_some_and(|block| block.is_opportunistic()) {
            self.distance_hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return found;
        }
        self.block_counts.count(found)
    }
    fn insert(&self, key: [u8; 32], block: Arc<VerdictBlock>) {
        self.blocks.lock().unwrap().insert(key, block);
    }
}
fn judge_edits() -> Vec<Vec<u8>> {
    let memo = Store::default();
    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [1.0, 1.0, 5.0],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    let lines = [
        OperationLines {
            first: 2,
            last: 3,
            op: 0,
            planned_feed: None,
        },
        OperationLines {
            first: 4,
            last: 6,
            op: 1,
            planned_feed: None,
        },
    ];
    let tools: Vec<_> = tools().into_values().collect();
    let settings = Settings {
        spacing: Some(0.1),
        ..Settings::default()
    };
    let part = target_with_internal_cavity();
    // Cuts at low X are authorized for the first toolpath, under a key.
    let authorization = |key: u8| {
        RemovalAuthorization::membership(|op, point: [f64; 3]| op == 0 && point[0] < 3.0)
            .keyed([key; 32])
    };
    let mut reports = Vec::new();
    // A coupon program and how much of its replay the stores should hold:
    // tiles, and blocks of judged cells.
    let mut run = |x,
                   y,
                   feed,
                   shape,
                   mount: Option<(&Simulation, [f64; 16])>,
                   removal: Option<u8>,
                   tiles: &[Kept],
                   blocks: &[Kept]| {
        let transfer =
            || mount.map(|(stock, transform)| StockTransfer::new(stock, transform).unwrap());
        // The first toolpath plunges and cuts along X; the second rapids
        // through the stock to Y and cuts back.
        let source = format!("G90 G94\nG1 Z2 F{feed}\nG1 X{x}\nG0 Y{y}\nG1 X1\nM2\n");
        let motion = decode(&source, &config, &machine, &lines, None);
        let actual = simulate_with_tiles(
            &machine,
            &motion.moves,
            shape,
            &tools,
            Some(&part),
            settings,
            transfer(),
            removal.map(authorization),
            &NEVER_CANCELED,
            Some(&memo),
            Some(&memo),
        )
        .unwrap();
        let found = (memo.tile_counts.take(), memo.block_counts.take());
        assert!(
            tiles.contains(&found.0) && blocks.contains(&found.1),
            "{found:?} kept"
        );
        let fresh = simulate_with_transfer_and_removal_until(
            &machine,
            &motion.moves,
            shape,
            &tools,
            Some(&part),
            settings,
            transfer(),
            removal.map(authorization),
            &NEVER_CANCELED,
        )
        .unwrap();
        let report = |s: &Simulation| {
            let mut bytes = serde_json::to_vec(&(
                &s.summary,
                &s.regions,
                &s.collisions,
                s.removed_volume_by_line(),
            ))
            .unwrap();
            bytes.extend(s.summary.remaining_mm3.to_bits().to_le_bytes());
            bytes.extend(s.volume(20, motion.total).bytes);
            for axis in 0..3 {
                let (u, v) = axes(axis);
                for slot in 0..s.grid().dims[u] * s.grid().dims[v] {
                    for run in s.runs(axis, slot) {
                        bytes.extend(run.range.low.to_bits().to_le_bytes());
                        bytes.extend(run.range.high.to_bits().to_le_bytes());
                        bytes.extend(run.source.to_le_bytes());
                    }
                }
            }
            bytes
        };
        let fresh_report = report(&fresh);
        assert!(
            report(&actual) == fresh_report,
            "kept tiles changed the replay"
        );
        reports.push(fresh_report);
        actual
    };
    let partly = &[Kept::Some];
    let some_or_none = &[Kept::Some, Nothing];
    let initial = run(5., 2., 120., SHAPE, None, None, &[Nothing], &[Nothing]);
    assert!(!initial.collisions.is_empty());
    assert!(initial.regions.iter().any(|r| r.kind == RegionKind::Gouge));
    // The second toolpath changed; tiles only the first reaches are kept.
    let first = run(5., 3., 120., SHAPE, None, None, partly, some_or_none);
    // A feed edit moves no sweep.
    let retimed = run(5., 3., 240., SHAPE, None, None, &[All], &[All]);
    // The first toolpath changed; tiles neither toolpath reaches are kept.
    let other = run(4., 3., 240., SHAPE, None, None, partly, some_or_none);
    // Another authorization judges the same tiles again, once.
    run(4., 3., 240., SHAPE, None, Some(1), &[All], &[Nothing]);
    run(4., 3., 240., SHAPE, None, Some(1), &[All], &[All]);
    run(4., 3., 240., SHAPE, None, Some(2), &[All], &[Nothing]);
    let other_blank = StockShape::Box {
        min: [-1., 0., 0.],
        max: [6., 4., 4.],
    };
    run(
        4.,
        3.,
        240.,
        other_blank,
        None,
        None,
        &[Nothing],
        &[Nothing],
    );
    let flip = [
        -1., 0., 0., 6., 0., 1., 0., 0., 0., 0., -1., 4., 0., 0., 0., 1.,
    ];
    let remount = |stock, transform, tiles, blocks| (Some((stock, transform)), tiles, blocks);
    for (mount, tiles, blocks) in [
        remount(&first, flip, &[Nothing], &[Nothing]),
        // The same remounted material under a different clock.
        remount(&retimed, flip, &[All], &[All]),
        // The incoming material changed.
        remount(&other, flip, &[Nothing], &[Nothing]),
        remount(&first, IDENTITY, &[Nothing], &[Nothing]),
    ] {
        run(4., 2., 120., SHAPE, mount, None, tiles, blocks);
    }
    let mut shifted = flip;
    shifted[3] += 0.25;
    run(
        4.,
        2.,
        120.,
        SHAPE,
        Some((&first, shifted)),
        None,
        &[Nothing],
        &[Nothing],
    );
    let canceled = AtomicBool::new(true);
    assert!(
        simulate_with_tiles(
            &machine,
            &[],
            SHAPE,
            &tools,
            None,
            settings,
            None,
            None,
            &canceled,
            Some(&memo),
            Some(&memo),
        )
        .is_err()
    );
    reports
}

/// A long raster followed by a changed slot. Compare complete run
/// provenance, including a rapid through the slot's remaining stock.
#[test]
fn tile_prefix_restarts_at_the_last_toolpath() {
    let machine = Xyz::default();
    let config = MachineConfig {
        initial_machine_xyz: [1., 1., 5.],
        initial_tool: Some(1),
        ..Default::default()
    };
    let memo = Store::default();
    let tools: Vec<_> = tools().into_values().collect();
    let raster: String = (0..48)
        .map(|i| {
            format!(
                "G1 X{} Y{} F100\n",
                if i % 2 == 0 { 5 } else { 1 },
                1. + i as f64 * 0.01
            )
        })
        .collect();
    for z in [2., 1.] {
        let mut program = decode(
            &format!("G90 G94\nG1 Z3 F100\n{raster}G0 Z{z}\nG1 X5 F100\nM2\n"),
            &config,
            &machine,
            &[],
            None,
        );
        assert_eq!(program.moves.len(), 51);
        for (index, movement) in program.moves.iter_mut().enumerate() {
            movement.op = Some(usize::from(index >= 49));
        }
        let sweep = |tiles| {
            sweep_joints(
                &machine,
                &program.moves,
                SHAPE,
                &tools,
                Settings {
                    spacing: Some(0.2),
                    ..Default::default()
                },
                None,
                &NEVER_CANCELED,
                tiles,
            )
            .unwrap()
        };
        let (fresh, contacts) = sweep(None);
        let (kept, actual) = sweep(Some(&memo));
        assert_eq!(
            kept.remaining_mm3().to_bits(),
            fresh.remaining_mm3().to_bits()
        );
        assert!(!contacts.is_empty());
        assert_eq!(format!("{contacts:?}"), format!("{actual:?}"));
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for slot in 0..fresh.grid().dims[u] * fresh.grid().dims[v] {
                let runs = |s: &SweptStock| {
                    s.runs(axis, slot)
                        .map(|r| (r.source, r.range.low.to_bits(), r.range.high.to_bits()))
                        .collect::<Vec<_>>()
                };
                assert_eq!(runs(&fresh), runs(&kept));
            }
        }
        let found = memo.prefix_counts.take();
        assert_eq!(found == Nothing, z == 2.);
    }
}

#[test]
fn compiled_turn_rebinds_lines_and_misses_changed_geometry() {
    let model = chipwise_kinematics::profiles::named("xyza-table").unwrap();
    let machine = model.kinematics(&Default::default()).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [3., 0., 23.],
        initial_tool: Some(1),
        rotary_a: Some(chipwise_gcode::contract::RotaryAxis::default()),
        ..Default::default()
    };
    let shape = StockShape::Box {
        min: [0., -4., 16.],
        max: [6., 4., 24.],
    };
    let memo = Store::default();
    for (prefix, angle, diameter, pitch, expected) in [
        ("", 10, 1., 0.25, Nothing),
        ("G0 X3.1\nG0 X3\n", 10, 1., 0.25, All),
        ("", 11, 1., 0.25, Nothing),
        ("", 11, 2., 0.25, Nothing),
        ("", 11, 2., 0.2, Nothing),
    ] {
        let tools = [Tool::from_shape(1, CutterShape::Flat { diameter }, 2., 6., 2., &[]).unwrap()];
        let mut program = decode(
            &format!("G90\n{prefix}G0 A{angle}\nM2\n"),
            &config,
            machine.as_ref(),
            &[],
            None,
        );
        program.moves.last_mut().unwrap().op = Some(1);
        let sweep = |tiles| {
            sweep_joints(
                machine.as_ref(),
                &program.moves,
                shape,
                &tools,
                Settings {
                    spacing: Some(pitch),
                    ..Default::default()
                },
                None,
                &NEVER_CANCELED,
                tiles,
            )
            .unwrap()
        };
        let (fresh, contacts) = sweep(None);
        let (kept, actual) = sweep(Some(&memo));
        assert_eq!(memo.compiled_counts.take(), expected);
        assert_eq!(
            kept.remaining_mm3().to_bits(),
            fresh.remaining_mm3().to_bits()
        );
        assert!(!contacts.is_empty());
        assert_eq!(format!("{contacts:?}"), format!("{actual:?}"));
    }
}
