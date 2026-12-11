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

fn judge_edits() -> Vec<Vec<u8>> {
    use crate::{
        motion::OperationLines,
        verdict::{RemovalAuthorization, VerdictBlock, VerdictStore},
    };
    use Kept::{All, Nothing};
    use chipwise_dexel::stock::{ReplayTile, ReplayTileStore, axes};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Store {
        tiles: Mutex<BTreeMap<[u8; 32], Arc<ReplayTile>>>,
        blocks: Mutex<BTreeMap<[u8; 32], Arc<VerdictBlock>>>,
        tile_counts: Counts,
        block_counts: Counts,
    }
    impl ReplayTileStore for Store {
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
            self.block_counts.count(blocks.get(key).cloned())
        }
        fn insert(&self, key: [u8; 32], block: Arc<VerdictBlock>) {
            self.blocks.lock().unwrap().insert(key, block);
        }
    }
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
