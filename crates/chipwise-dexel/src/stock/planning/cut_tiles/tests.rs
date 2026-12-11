use super::*;

const SHAPE: StockShape = StockShape::Box {
    min: [0.0; 3],
    max: [24.0, 20.0, 10.0],
};

fn settings() -> Settings {
    Settings {
        spacing: Some(0.25),
        ..Settings::default()
    }
}

/// A cutter, and a cutter under a holder whose contacts are collisions.
fn slabs(holder: bool) -> BTreeMap<u32, Vec<ProfileSlab>> {
    let cutter = ProfileSlab {
        z: [0.0, 6.0],
        radius: SlabRadius::Linear {
            low: 1.5,
            high: 1.5,
        },
        component: Component::Cutter,
    };
    let holder_slab = ProfileSlab {
        z: [6.0, 8.0],
        radius: SlabRadius::Linear {
            low: 2.5,
            high: 2.5,
        },
        component: Component::Holder,
    };
    let slabs = if holder {
        vec![cutter, holder_slab]
    } else {
        vec![cutter]
    };
    BTreeMap::from([(1, slabs)])
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }
}

/// A short random cut: a few straight moves at one depth, a plunge, or a
/// tilted pass, sometimes rapid.
fn random_cut(random: &mut Random) -> (Vec<(Pose, Pose, bool)>, bool) {
    let pose = |tip, axis| Pose { tip, axis };
    let z = random.between(6.0, 10.5);
    let kind = random.next();
    let moves = if kind < 0.2 {
        let (x, y) = (random.between(1.0, 23.0), random.between(1.0, 19.0));
        vec![(
            pose([x, y, 12.0], [0.0, 0.0, 1.0]),
            pose([x, y, z - 2.0], [0.0, 0.0, 1.0]),
            false,
        )]
    } else if kind < 0.35 {
        let tilt = random.between(-0.4, 0.4);
        let axis = [tilt, 0.0, (1.0 - tilt * tilt).sqrt()];
        let y = random.between(1.0, 19.0);
        vec![(
            pose([random.between(-2.0, 8.0), y, z], axis),
            pose([random.between(14.0, 26.0), y, z], axis),
            false,
        )]
    } else {
        let mut tip = [random.between(0.0, 24.0), random.between(0.0, 20.0), z];
        (0..1 + (random.next() * 4.0) as usize)
            .map(|_| {
                let from = tip;
                tip = [
                    (tip[0] + random.between(-8.0, 8.0)).clamp(-2.0, 26.0),
                    (tip[1] + random.between(-8.0, 8.0)).clamp(-2.0, 22.0),
                    z,
                ];
                let axis = [0.0, 0.0, 1.0];
                (pose(from, axis), pose(tip, axis), random.next() < 0.15)
            })
            .collect()
    };
    (moves, random.next() < 0.3)
}

/// One history of cuts on the coupon: each step is swept fresh and, when
/// `tiles` is given, with the tiles it keeps.
struct History {
    stock: PlanningStock,
    clock: f64,
    collisions: usize,
}

impl History {
    fn new() -> Self {
        Self {
            stock: sweep(&[], SHAPE, &slabs(false), settings(), None)
                .unwrap()
                .stock,
            clock: 0.0,
            collisions: 0,
        }
    }

    fn moves(&mut self, cut: &[(Pose, Pose, bool)]) -> Vec<PoseMove> {
        cut.iter()
            .enumerate()
            .map(|(line, &(from, to, rapid))| {
                self.clock += 1.0;
                PoseMove {
                    from,
                    to,
                    rapid,
                    tool: Some(1),
                    op: Some(0),
                    line,
                    t0: self.clock - 1.0,
                    t1: self.clock,
                }
            })
            .collect()
    }

    fn cut(&mut self, cut: &(Vec<(Pose, Pose, bool)>, bool), tiles: Option<&CutTiles>) {
        let moves = self.moves(&cut.0);
        let slabs = slabs(cut.1);
        let fresh =
            sweep_prepared_with_cutting_inset(&moves, SHAPE, &slabs, settings(), &self.stock, None)
                .unwrap();
        if let Some(tiles) = tiles {
            let reused =
                sweep_prepared_reusing(&moves, SHAPE, &slabs, settings(), &self.stock, None, tiles)
                    .unwrap();
            same(&fresh, &reused);
        }
        self.collisions += fresh.collisions.len();
        self.stock = fresh.stock;
    }
}

/// Every ray, the totals, the collisions and both fingerprints are the
/// bits of the fresh sweep.
fn same(fresh: &PlanningSweep, reused: &PlanningSweep) {
    for axis in 0..3 {
        let (a, b) = (
            &fresh.stock.stock.rays[axis],
            &reused.stock.stock.rays[axis],
        );
        assert_eq!(a.len(), b.len());
        for index in 0..a.len() {
            assert!(a[index] == b[index], "axis {axis} ray {index} differs");
        }
    }
    assert_eq!(fresh.removed_mm3.to_bits(), reused.removed_mm3.to_bits());
    assert_eq!(
        format!("{:?}", fresh.collisions),
        format!("{:?}", reused.collisions)
    );
    assert_eq!(
        fresh.stock.remaining_mm3().to_bits(),
        reused.stock.remaining_mm3().to_bits()
    );
    assert_eq!(fresh.stock.is_empty(), reused.stock.is_empty());
    assert_eq!(
        fresh.stock.material_fingerprint(),
        reused.stock.material_fingerprint()
    );
    assert_eq!(
        fresh.stock.cutting_fingerprint(),
        reused.stock.cutting_fingerprint()
    );
}

/// Random cut sequences replayed after a different first cut, and after a
/// cut in a corner first, which numbers every later sweep differently: the
/// later cuts take the tiles the change left alone from the record of the
/// first sequence, and every step equals a fresh sweep.
#[test]
fn reused_tiles_match_fresh_sweeps_on_random_cuts() {
    let corner = (
        vec![(
            Pose {
                tip: [-1.0, -1.0, 4.0],
                axis: [0.0, 0.0, 1.0],
            },
            Pose {
                tip: [1.0, -1.0, 4.0],
                axis: [0.0, 0.0, 1.0],
            },
            false,
        )],
        false,
    );
    let mut edited_hits = 0;
    let mut collisions = 0;
    for seed in 0..12 {
        let mut random = Random(seed);
        let cuts: Vec<_> = (0..6).map(|_| random_cut(&mut random)).collect();
        let edited = random_cut(&mut random);
        let tiles = CutTiles::new(usize::MAX);
        let mut first = History::new();
        for cut in &cuts {
            first.cut(cut, Some(&tiles));
        }
        let before = tiles.stats();
        let mut second = History::new();
        second.cut(&edited, Some(&tiles));
        for cut in &cuts[1..] {
            second.cut(cut, Some(&tiles));
        }
        edited_hits += tiles.stats().hits - before.hits;
        collisions += second.collisions;
        let before = tiles.stats();
        let mut shifted = History::new();
        shifted.cut(&corner, Some(&tiles));
        for cut in &cuts {
            shifted.cut(cut, Some(&tiles));
        }
        assert!(tiles.stats().hits > before.hits, "seed {seed}");
        // The same cuts again reuse every tile.
        let before = tiles.stats();
        let mut again = History::new();
        for cut in &cuts {
            again.cut(cut, Some(&tiles));
        }
        assert_eq!(tiles.stats().misses, before.misses, "seed {seed}");
    }
    assert!(edited_hits > 0);
    assert!(collisions > 0);
}

/// The same material left by one pass or by two: a later cut rebuilds its
/// rays around the removals of the history it is given.
#[test]
fn tiles_rebuild_around_another_removal_history() {
    let pose = |x, z| Pose {
        tip: [x, 10.0, z],
        axis: [0.0, 0.0, 1.0],
    };
    let slot = |z| (vec![(pose(-2.0, z), pose(26.0, z), false)], false);
    let across = (
        vec![(
            Pose {
                tip: [12.0, -2.0, 5.0],
                axis: [0.0, 0.0, 1.0],
            },
            Pose {
                tip: [12.0, 22.0, 5.0],
                axis: [0.0, 0.0, 1.0],
            },
            false,
        )],
        true,
    );
    let tiles = CutTiles::new(usize::MAX);
    let mut once = History::new();
    once.cut(&slot(7.0), Some(&tiles));
    once.cut(&across, Some(&tiles));
    let mut twice = History::new();
    twice.cut(&slot(8.0), Some(&tiles));
    twice.cut(&slot(7.0), Some(&tiles));
    let before = tiles.stats();
    twice.cut(&across, Some(&tiles));
    assert!(tiles.stats().hits > before.hits);
}

/// The recompute-on-hit mode sweeps reused tiles again and accepts them.
#[test]
fn verified_reuse_accepts_equal_tiles() {
    let mut random = Random(99);
    let cuts: Vec<_> = (0..4).map(|_| random_cut(&mut random)).collect();
    let tiles = CutTiles::new(usize::MAX);
    let mut first = History::new();
    for cut in &cuts {
        first.cut(cut, Some(&tiles));
    }
    tiles.set_verify(true);
    let hits = tiles.stats().hits;
    let mut second = History::new();
    for cut in &cuts {
        second.cut(cut, Some(&tiles));
    }
    assert!(tiles.stats().hits > hits);
}

/// A store too small for a tile keeps nothing and a full one evicts the
/// least recently used tiles. Either way the sweep is the same.
#[test]
fn eviction_only_costs_reuse() {
    let mut random = Random(7);
    let cuts: Vec<_> = (0..4).map(|_| random_cut(&mut random)).collect();
    for budget in [0, 4096, 64 * 1024] {
        let tiles = CutTiles::new(budget);
        for _ in 0..2 {
            let mut history = History::new();
            for cut in &cuts {
                history.cut(cut, Some(&tiles));
            }
        }
        assert!(tiles.bytes() <= budget);
        if budget == 0 {
            assert_eq!(tiles.stats().hits, 0);
        }
    }
}

#[test]
fn a_partial_hit_matches_a_fresh_sweep_across_the_tile_seam() {
    let pose = |x, y, z| Pose {
        tip: [x, y, z],
        axis: [0., 0., 1.],
    };
    let across = (
        vec![
            (pose(-1., 1., 5.), pose(25., 1., 5.), false),
            (pose(25., 19., 5.), pose(-1., 19., 5.), false),
        ],
        true,
    );
    let corner = (vec![(pose(0., 0., 4.), pose(1., 0., 4.), false)], false);
    let tiles = CutTiles::new(usize::MAX);
    History::new().cut(&across, Some(&tiles));
    let mut edited = History::new();
    edited.cut(&corner, None);
    let before = tiles.stats();
    edited.cut(&across, Some(&tiles));
    let after = tiles.stats();
    assert!(after.hits > before.hits && after.misses > before.misses);
}

/// A repeated first pass moves the next pass's source numbers without
/// changing its input material. Some rays already contain an earlier cut.
#[test]
fn shifted_sources_preserve_earlier_removals_and_live_slots() {
    let pose = |x, z| Pose {
        tip: [x, 10., z],
        axis: [0., 0., 1.],
    };
    let pass = |z| (vec![(pose(-1., z), pose(25., z), false)], false);
    let mut history = History::new();
    history.cut(&pass(8.), None);
    let tiles = CutTiles::new(usize::MAX);
    let moves = history.moves(&pass(5.).0);
    let first = sweep_prepared_reusing(
        &moves,
        SHAPE,
        &slabs(false),
        settings(),
        &history.stock,
        None,
        &tiles,
    )
    .unwrap();
    let before = tiles.stats();
    history.cut(&pass(8.), None);
    history.cut(&pass(5.), Some(&tiles));
    assert!(tiles.stats().hits > before.hits);
    assert_eq!(tiles.stats().misses, before.misses);
    assert_eq!(
        history.stock.material_fingerprint(),
        first.stock.material_fingerprint()
    );
}
