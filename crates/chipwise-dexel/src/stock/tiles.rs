//! Replay stock kept per tile.
//!
//! A tile's final rays depend only on its blank and the ordered sweeps that
//! reach it. A tile is named by that content: the blank and the grid, the
//! tile's place on the grid, and for each sweep in the tile's list the digest
//! of the toolpath it belongs to and its place within that toolpath. Program
//! positions never enter the name, so an edit to one toolpath changes only
//! the tiles that its old or new sweeps reach.
//!
//! Cut attribution is kept as positions in the tile's list. A kept tile
//! also holds the program-wide sweep ids of the replay that stored it, which
//! is its table from position to id. A later replay whose ids differ
//! translates each run through that table into its own ids.

mod live;
pub use live::LiveSweep;

use super::{
    Grid, Interval, Range, Ray, RaySweep, RecordedMove, RecordedSweep, StockShape, StockSource,
    TILE,
};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// Sweeps hashed together before their digests are combined.
const HASH_CHUNK: usize = 4096;

/// A swept tile: its final rays, the archive bytes it was charged, and what
/// the replay sums from it.
pub struct ReplayTile {
    /// The program-wide sweep id at each position of the tile's list, as the
    /// replay that stored the tile numbered them.
    sources: Box<[u32]>,
    /// The final rays in row order, empty unless the tile is kept.
    rays: Vec<Ray>,
    charged: usize,
    /// The volume of each live run, by ray in row order.
    live: Vec<(u32, f64)>,
    /// Runs removed by a contact sweep, by ray in row order.
    contacts: Vec<Contact>,
    bytes: usize,
}

/// A run that a contact sweep removed.
#[derive(Clone, Copy)]
pub(super) struct Contact {
    /// The ray's position in the tile, in row order.
    pub(super) ray: u32,
    pub(super) range: Range,
    /// The sweep's position in the tile's list.
    pub(super) ordinal: u32,
}

impl ReplayTile {
    /// Conservative charge for a store's eviction policy.
    pub fn estimated_bytes(&self) -> usize {
        self.bytes
    }

    /// Summarize a tile swept by this replay. `sources` is the tile's list.
    pub(super) fn new(
        sources: &[u32],
        rays: &[Ray],
        charged: usize,
        sweeps: &[RecordedSweep],
        ray_area: f64,
        keep_rays: bool,
    ) -> Self {
        let mut live = Vec::new();
        let mut contacts = Vec::new();
        for (index, ray) in rays.iter().enumerate() {
            for Interval { range, source } in ray.intervals.iter() {
                if source == super::UNCUT {
                    live.push((index as u32, (range.high - range.low) * ray_area));
                } else if sweeps[source as usize].collision {
                    let ordinal = sources
                        .binary_search(&source)
                        .expect("a run's sweep is in its tile's list");
                    contacts.push(Contact {
                        ray: index as u32,
                        range,
                        ordinal: ordinal as u32,
                    });
                }
            }
        }
        let rays = if keep_rays { rays.to_vec() } else { Vec::new() };
        let bytes = size_of::<Self>()
            + size_of_val(sources)
            + rays.iter().map(Ray::bytes).sum::<usize>()
            + rays.capacity() * size_of::<Ray>()
            + live.capacity() * size_of::<(u32, f64)>()
            + contacts.capacity() * size_of::<Contact>();
        Self {
            sources: sources.into(),
            rays,
            charged,
            live,
            contacts,
            bytes,
        }
    }

    pub(super) fn charged(&self) -> usize {
        self.charged
    }

    pub(super) fn live(&self) -> &[(u32, f64)] {
        &self.live
    }

    pub(super) fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    /// The final rays with the sweep ids of `sources`, the current replay's
    /// list for this tile.
    pub(super) fn rays_for(&self, sources: &[u32]) -> Vec<Ray> {
        debug_assert_eq!(self.sources.len(), sources.len());
        if *self.sources == *sources {
            return self.rays.clone();
        }
        #[cfg(test)]
        tests::TRANSLATED.fetch_add(1, Ordering::Relaxed);
        let current = |id: u32| {
            let ordinal = self
                .sources
                .binary_search(&id)
                .expect("a kept run's sweep is in its tile's list");
            sources[ordinal]
        };
        self.rays
            .iter()
            .map(|ray| ray.with_sources(current))
            .collect()
    }
}

/// A process-local, bounded store of swept tiles, keyed by their names.
/// A lookup must return only a tile previously inserted under that key.
pub trait ReplayTileStore: Sync {
    /// Optional weak slot for whole contact-free grids after compilation.
    fn live_sweep(&self) -> Option<&LiveSweep> {
        None
    }

    fn compiled(&self) -> Option<&dyn super::CompiledStore> {
        None
    }

    /// Optional independent budget for resumable tiles.
    fn checkpoints(&self) -> Option<&dyn CheckpointStore> {
        None
    }

    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayTile>>;
    fn insert(&self, key: [u8; 32], tile: Arc<ReplayTile>);
}

/// A replay checkpoint is the working set immediately before the last
/// toolpath in the tile. Keeping the live lists and row masks preserves
/// the exact clipping and archive accounting of an uninterrupted sweep.
pub struct Checkpoint {
    sources: Box<[u32]>,
    changed: Vec<Option<RaySweep>>,
    axial: std::collections::BTreeMap<[u64; 2], [u32; TILE]>,
    intervals: usize,
}

pub trait CheckpointStore: Sync {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<Checkpoint>>;
    fn insert(&self, key: [u8; 32], checkpoint: Arc<Checkpoint>);
}

impl Checkpoint {
    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            + size_of_val(self.sources.as_ref())
            + self.changed.capacity() * size_of::<Option<RaySweep>>()
            + self.intervals * size_of::<Interval>()
            + self.axial.len() * 256
    }

    pub(super) fn restore(
        &self,
        sources: &[u32],
        changed: &mut Vec<Option<RaySweep>>,
        axial: &mut std::collections::BTreeMap<[u64; 2], [u32; TILE]>,
    ) -> usize {
        changed.clone_from(&self.changed);
        axial.clone_from(&self.axial);
        if *self.sources != *sources {
            for interval in changed
                .iter_mut()
                .flatten()
                .flat_map(|ray| &mut ray.removed)
            {
                let at = self
                    .sources
                    .binary_search(&interval.source)
                    .expect("prefix source");
                interval.source = sources[at];
            }
        }
        self.intervals
    }
}

pub(super) struct Resume {
    pub(super) split: usize,
    key: [u8; 32],
    pub(super) hit: Option<Arc<Checkpoint>>,
}

/// The tile names of one replay, and the tiles it swept for the store.
pub(super) struct Run<'a> {
    store: Option<&'a dyn ReplayTileStore>,
    /// The blank, grid and replay form every tile name starts with; `None`
    /// when this replay names no tile.
    prefix: Option<[u8; 32]>,
    /// Each sweep's toolpath group.
    group_of: Vec<u32>,
    groups: Vec<Group>,
    swept: Mutex<Vec<([u8; 32], Arc<ReplayTile>)>>,
    checkpoints: Mutex<Vec<([u8; 32], Arc<Checkpoint>)>>,
    pending: AtomicUsize,
}

/// The sweeps of one toolpath: a run of sweeps of moves of one operation.
struct Group {
    first: u32,
    digest: [u8; 32],
    op: Option<usize>,
}

/// A tile's name, and what a verdict on its cells also depends on.
#[derive(Clone, Copy)]
pub(super) struct TileName {
    pub(super) key: [u8; 32],
    /// The name with the program position and operation of each toolpath in
    /// the tile. Which of two sweeps in different tiles came first, and the
    /// operation a removal is authorized by, follow from it.
    pub(super) order: [u8; 32],
}

/// The names of a replay's tiles.
pub struct ReplayNames {
    /// The whole replay, when every tile has a name.
    whole: Option<[u8; 32]>,
    /// Each tile's order name, by axis in tile order.
    order: [Vec<Option<[u8; 32]>>; 3],
}

impl ReplayNames {
    /// The order name of tile `index` of the rays along `axis`, numbered as
    /// [super::SweptStock::tile_order] describes.
    pub(super) fn order(&self, axis: usize, index: usize) -> Option<[u8; 32]> {
        self.order[axis].get(index).copied().flatten()
    }
}

impl<'a> Run<'a> {
    /// Without a store, tiles are summarized but never named.
    pub(super) fn new(
        stock: &StockSource<'_>,
        grid: Grid,
        sweeps: &[RecordedSweep],
        moves: &[RecordedMove],
        canceled: &AtomicBool,
        store: Option<&'a dyn ReplayTileStore>,
    ) -> Result<Self, String> {
        let unnamed = Self {
            store,
            prefix: None,
            group_of: Vec::new(),
            groups: Vec::new(),
            swept: Mutex::new(Vec::new()),
            checkpoints: Mutex::new(Vec::new()),
            pending: AtomicUsize::new(0),
        };
        let Some(prefix) = store.and_then(|_| prefix(stock, grid)) else {
            return Ok(unnamed);
        };
        // A toolpath is a run of sweeps of moves of one operation. Empty
        // motion and renaming an operation change no group.
        let mut group_of = Vec::with_capacity(sweeps.len());
        let mut bounds = Vec::new();
        let mut first = 0;
        for group in sweeps.chunk_by(|a, b| moves[a.motion].op == moves[b.motion].op) {
            group_of.extend(std::iter::repeat_n(bounds.len() as u32, group.len()));
            bounds.push((first..first + group.len(), moves[group[0].motion].op));
            first += group.len();
        }
        let chunks: Vec<_> = bounds
            .iter()
            .flat_map(|(group, _)| {
                group
                    .clone()
                    .step_by(HASH_CHUNK)
                    .map(move |start| start..(start + HASH_CHUNK).min(group.end))
            })
            .collect();
        let digests: Vec<[u8; 32]> = chunks
            .par_iter()
            .map(|chunk| {
                super::check_canceled(canceled)?;
                let mut hash = Sha256::new();
                for record in &sweeps[chunk.clone()] {
                    record.sweep.hash_replay_geometry(&mut hash);
                    hash.update([u8::from(record.collision), u8::from(record.rotary)]);
                }
                Ok(hash.finalize().into())
            })
            .collect::<Result<_, String>>()?;
        super::check_canceled(canceled)?;
        let mut chunk = digests.into_iter();
        let groups = bounds
            .into_iter()
            .map(|(group, op)| {
                let mut hash = Sha256::new();
                hash.update(b"chipwise replay toolpath");
                hash.update((group.len() as u64).to_le_bytes());

                for _ in 0..group.len().div_ceil(HASH_CHUNK) {
                    hash.update(chunk.next().expect("chunk digest"));
                }
                Group {
                    first: group.start as u32,
                    digest: hash.finalize().into(),
                    op,
                }
            })
            .collect();
        Ok(Self {
            prefix: Some(prefix),
            group_of,
            groups,
            ..unnamed
        })
    }

    /// The name of a tile from its list of sweeps. `transverse` says which
    /// sweeps the replay solves from cached transverse rows.
    pub(super) fn name(
        &self,
        axis: usize,
        begin: [usize; 2],
        end: [usize; 2],
        sources: &[u32],
        transverse: &[bool],
    ) -> Option<TileName> {
        let prefix = self.prefix?;
        let mut order = Vec::new();
        let mut bytes = Vec::with_capacity(64 + 8 * sources.len());
        bytes.extend_from_slice(&prefix);
        for value in [axis, begin[0], begin[1], end[0], end[1], sources.len()] {
            bytes.extend_from_slice(&(value as u64).to_le_bytes());
        }
        for run in sources.chunk_by(|a, b| self.group_of[*a as usize] == self.group_of[*b as usize])
        {
            let index = self.group_of[run[0] as usize];
            let group = &self.groups[index as usize];
            bytes.extend_from_slice(&group.digest);
            bytes.extend_from_slice(&(run.len() as u32).to_le_bytes());
            for &source in run {
                let flag = if transverse[source as usize] {
                    1 << 31
                } else {
                    0
                };
                bytes.extend_from_slice(&((source - group.first) | flag).to_le_bytes());
            }
            // Surface witnesses store absolute sweep ids. Include the base
            // here even when a changed earlier group never reached this tile.
            order.extend_from_slice(&group.first.to_le_bytes());
            order.extend_from_slice(&index.to_le_bytes());
            order.extend_from_slice(&group.op.map_or(u64::MAX, |op| op as u64).to_le_bytes());
        }
        let key = Sha256::digest(&bytes).into();
        let mut hash = Sha256::new();
        hash.update(b"order");
        hash.update(key);
        hash.update(&order);
        Some(TileName {
            key,
            order: hash.finalize().into(),
        })
    }

    /// Only retain a substantial prefix. Small tiles cost less to
    /// resweep than to copy, and an unchanged tile needs no checkpoint.
    pub(super) fn resume(
        &self,
        axis: usize,
        begin: [usize; 2],
        end: [usize; 2],
        sources: &[u32],
        transverse: &[bool],
    ) -> Option<Resume> {
        let store = self.store?.checkpoints()?;
        self.prefix?;
        let group = self.group_of[*sources.last()? as usize];
        let split = sources.partition_point(|&source| self.group_of[source as usize] < group);
        if split < 32 {
            return None;
        }
        let key = self
            .name(axis, begin, end, &sources[..split], transverse)?
            .key;
        Some(Resume {
            split,
            key,
            hit: store.lookup(&key),
        })
    }

    pub(super) fn save(
        &self,
        resume: &Resume,
        sources: &[u32],
        changed: &[Option<RaySweep>],
        axial: &std::collections::BTreeMap<[u64; 2], [u32; TILE]>,
        intervals: usize,
    ) {
        let charge = size_of::<Checkpoint>()
            + size_of_val(sources)
            + size_of_val(changed)
            + intervals * size_of::<Interval>()
            + axial.len() * 256;
        if self.pending.fetch_add(charge, Ordering::Relaxed) + charge > 128 << 20 {
            return;
        }
        let checkpoint = Checkpoint {
            sources: sources.into(),
            changed: changed.to_owned(),
            axial: axial.clone(),
            intervals,
        };
        self.checkpoints
            .lock()
            .expect("tile checkpoints")
            .push((resume.key, Arc::new(checkpoint)));
    }

    pub(super) fn find(&self, key: &[u8; 32]) -> Option<Arc<ReplayTile>> {
        self.store?.lookup(key)
    }

    /// Whether a named tile is kept with its rays.
    pub(super) fn keeps(&self) -> bool {
        self.store.is_some() && self.prefix.is_some()
    }

    /// Hold a tile this replay swept until the replay succeeds.
    pub(super) fn swept(&self, key: [u8; 32], tile: Arc<ReplayTile>) {
        self.swept.lock().expect("swept tiles").push((key, tile));
    }

    /// Store the swept tiles, and name the replay. The whole replay has a
    /// name when every tile, in axis and tile order, has one.
    pub(super) fn publish(self, names: [Vec<Option<TileName>>; 3]) -> Option<Arc<ReplayNames>> {
        if let Some(store) = self.store {
            for (key, tile) in self.swept.into_inner().expect("swept tiles") {
                store.insert(key, tile);
            }
        }
        if let Some(store) = self.store.and_then(|s| s.checkpoints()) {
            for (key, value) in self.checkpoints.into_inner().expect("tile checkpoints") {
                store.insert(key, value);
            }
        }
        let prefix = self.prefix?;
        let mut hash = Sha256::new();
        hash.update(prefix);
        let whole = names
            .iter()
            .flatten()
            .try_for_each(|name| name.map(|name| hash.update(name.key)))
            .map(|()| hash.finalize().into());
        Some(Arc::new(ReplayNames {
            whole,
            order: names.map(|axis| {
                axis.iter()
                    .map(|name| name.map(|name| name.order))
                    .collect()
            }),
        }))
    }
}

impl super::StockTransfer<'_> {
    /// Identity of the previous grid and material in this mounting. Use the
    /// tile store's own naming rule, including its refusal of unnamed stock.
    pub fn replay_key(&self) -> Option<[u8; 32]> {
        prefix(&StockSource::Transferred(self.clone()), self.previous.grid)
    }
}

/// The blank and grid every tile name of a replay starts with. A mesh
/// blank has none.
fn prefix(stock: &StockSource<'_>, grid: Grid) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(b"chipwise replay tile 1");
    match stock {
        StockSource::Shape(StockShape::Box { min, max }) => {
            hash.update(b"box");
            for v in min.iter().chain(max) {
                hash.update(v.to_bits().to_le_bytes());
            }
        }
        StockSource::Shape(StockShape::Cylinder { start, end, radius }) => {
            hash.update(b"cylinder");
            for v in start.iter().chain(end).chain([radius]) {
                hash.update(v.to_bits().to_le_bytes());
            }
        }
        StockSource::Transferred(transfer) => {
            hash.update(b"remount");
            hash.update(transfer.previous.replay_geometry.as_ref()?.whole?);
            for coord in transfer.transform {
                hash.update(coord.to_bits().to_le_bytes());
            }
        }
        StockSource::Mesh(_) => return None,
    }
    for value in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
        hash.update(value.to_bits().to_le_bytes());
    }
    for n in grid.dims {
        hash.update(n.to_le_bytes());
    }
    Some(hash.finalize().into())
}

impl Ray {
    /// The same ray with each removed run's sweep id mapped.
    fn with_sources(&self, map: impl Fn(u32) -> u32) -> Self {
        if self
            .intervals
            .filtered(|source| source != super::UNCUT)
            .next()
            .is_none()
        {
            return self.clone();
        }
        Self::new(
            self.intervals.map_sources(map),
            self.material,
            self.live_check,
        )
    }
}

#[cfg(test)]
mod tests {
    mod live;
    use super::super::{
        Collision, NEVER_CANCELED, PoseMove, ReplayInput, Settings, StockShape, StockSource,
        SweptStock, sweep_input_remembering,
    };
    use super::*;
    use crate::tool::{Component, Tool};
    use chipwise_cutter::CutterShape;
    use chipwise_geom::array::Pose;
    use std::collections::{BTreeMap, HashMap};

    const SHAPE: StockShape = StockShape::Box {
        min: [0.0; 3],
        max: [8.0, 6.0, 4.0],
    };
    /// Tiles on an 80 by 60 by 40 grid: 12 along X, 15 along Y, 20 along Z.
    const TILES: usize = 47;

    /// Kept tiles whose sweep ids a later replay translated.
    pub(super) static TRANSLATED: AtomicUsize = AtomicUsize::new(0);

    #[derive(Default)]
    struct Store {
        tiles: Mutex<HashMap<[u8; 32], Arc<ReplayTile>>>,
        hits: AtomicUsize,
        misses: AtomicUsize,
    }

    impl ReplayTileStore for Store {
        fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayTile>> {
            let found = self.tiles.lock().unwrap().get(key).cloned();
            let counter = if found.is_some() {
                &self.hits
            } else {
                &self.misses
            };
            counter.fetch_add(1, Ordering::Relaxed);
            found
        }

        fn insert(&self, key: [u8; 32], tile: Arc<ReplayTile>) {
            self.tiles.lock().unwrap().insert(key, tile);
        }
    }

    impl Store {
        /// Hits and misses since the last call.
        fn take(&self) -> (usize, usize) {
            (
                self.hits.swap(0, Ordering::Relaxed),
                self.misses.swap(0, Ordering::Relaxed),
            )
        }
    }

    /// A 1 mm cutter with 1 mm of flute, under a 1.2 mm shank that may not cut.
    fn tools() -> BTreeMap<u32, Tool> {
        BTreeMap::from([(
            1,
            Tool::from_shape(1, CutterShape::Flat { diameter: 1.0 }, 1.0, 5.0, 1.2, &[]).unwrap(),
        )])
    }

    /// The coupon program's edits.
    #[derive(Clone, Copy)]
    struct Program {
        /// The height of the facing passes, the first toolpath.
        face_z: f64,
        /// Cut the first facing pass as two moves.
        split_face: bool,
        /// Seconds per facing pass: its feed.
        face_seconds: f64,
        /// Where the last toolpath plunges.
        plunge_x: f64,
    }

    const INITIAL: Program = Program {
        face_z: 3.7,
        split_face: false,
        face_seconds: 2.0,
        plunge_x: 3.0,
    };

    fn moves(program: Program) -> Vec<PoseMove> {
        let at = |x, y, z| Pose {
            tip: [x, y, z],
            axis: [0.0, 0.0, 1.0],
        };
        let z = program.face_z;
        let mut paths = Vec::new();
        if program.split_face {
            paths.push((0, false, 0.5, at(-1.0, 1.0, z), at(4.0, 1.0, z)));
            paths.push((0, false, 0.5, at(4.0, 1.0, z), at(9.0, 1.0, z)));
        } else {
            paths.push((0, false, 1.0, at(-1.0, 1.0, z), at(9.0, 1.0, z)));
        }
        paths.push((0, false, 1.0, at(9.0, 1.8, z), at(-1.0, 1.8, z)));
        // A slot deeper than the flutes: the shank meets stock.
        paths.push((1, false, 2.0, at(1.0, 4.5, 2.0), at(7.0, 4.5, 2.0)));
        // A rapid through the stock.
        paths.push((2, true, 0.5, at(6.5, 0.5, 3.0), at(6.5, 5.5, 3.0)));
        let x = program.plunge_x;
        paths.push((3, false, 1.0, at(x, 3.0, 5.0), at(x, 3.0, 1.0)));
        let mut t = 0.0;
        paths
            .into_iter()
            .enumerate()
            .map(|(line, (op, rapid, share, from, to))| {
                let seconds = if op == 0 {
                    share * program.face_seconds
                } else {
                    share
                };
                t += seconds;
                PoseMove {
                    from,
                    to,
                    rapid,
                    tool: Some(1),
                    op: Some(op),
                    line,
                    t0: t - seconds,
                    t1: t,
                }
            })
            .collect()
    }

    fn sweep(
        program: Program,
        store: Option<&dyn ReplayTileStore>,
    ) -> (SweptStock, Vec<Collision>) {
        let moves = moves(program);
        let tools = tools();
        let settings = Settings {
            spacing: Some(0.1),
            ..Settings::default()
        };
        sweep_input_remembering(
            ReplayInput::Poses(&moves, &tools),
            StockSource::Shape(SHAPE),
            settings,
            &NEVER_CANCELED,
            store,
        )
        .unwrap()
    }

    /// Every bit the replay produces: each ray's runs and sources, its cached
    /// material and live check, the remaining volume and the contacts.
    fn report((stock, collisions): &(SweptStock, Vec<Collision>)) -> String {
        let mut text = String::new();
        for rays in &stock.rays {
            for index in 0..rays.len() {
                let ray = &rays[index];
                let runs: Vec<_> = ray
                    .intervals
                    .iter()
                    .map(|i| (i.range.low.to_bits(), i.range.high.to_bits(), i.source))
                    .collect();
                let material = ray.material.map(|m| (m.low.to_bits(), m.high.to_bits()));
                text += &format!("{runs:?} {material:?} {:?}\n", ray.live_check);
            }
        }
        text += &format!("{} {collisions:?}\n", stock.remaining_mm3.to_bits());
        text
    }

    fn check_edits() -> Vec<String> {
        let store = Store::default();
        let deeper = Program {
            face_z: 3.5,
            ..INITIAL
        };
        let split = Program {
            split_face: true,
            ..deeper
        };
        // Each program, and the least and most tiles a store keeps for it.
        let edits = [
            (INITIAL, 0, 0),
            (INITIAL, TILES, TILES),
            // A feed edit on the first toolpath moves no sweep.
            (
                Program {
                    face_seconds: 3.0,
                    ..INITIAL
                },
                TILES,
                TILES,
            ),
            // An edit to the first toolpath sweeps again only what it reaches.
            (deeper, 1, TILES - 1),
            // More sweeps in the first toolpath renumber every later sweep,
            // so the tiles it does not reach are kept under other ids.
            (split, 1, TILES - 1),
            // An edit to the last toolpath.
            (
                Program {
                    plunge_x: 5.0,
                    ..split
                },
                1,
                TILES - 1,
            ),
            (INITIAL, TILES, TILES),
        ];
        let mut reports = Vec::new();
        for (step, (program, least, most)) in edits.into_iter().enumerate() {
            let fresh = sweep(program, None);
            let components: Vec<_> = fresh.1.iter().map(|c| c.component).collect();
            assert!(
                components.contains(&Component::Shank) && components.contains(&Component::Cutter),
                "step {step}: the coupon makes a shank contact and a rapid contact"
            );
            let fresh = report(&fresh);
            let translated = TRANSLATED.load(Ordering::Relaxed);
            let kept = report(&sweep(program, Some(&store)));
            if step == 4 {
                assert!(TRANSLATED.load(Ordering::Relaxed) > translated);
            }
            let (hits, misses) = store.take();
            assert_eq!(hits + misses, TILES, "step {step}");
            assert!(
                (least..=most).contains(&hits),
                "step {step}: {hits} tiles kept"
            );
            assert!(fresh == kept, "step {step}: a kept tile changed the replay");
            reports.push(fresh);
        }
        reports
    }

    #[test]
    fn kept_tiles_replay_bit_for_bit_through_edits_at_one_and_four_threads() {
        let pool = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
        };
        let serial = pool(1).install(check_edits);
        let parallel = pool(4).install(check_edits);
        assert!(serial == parallel, "thread count changed the replay");
    }
    #[test]
    fn wedge_turn_tiles_are_named_and_reused() {
        let store = Store::default();
        let tools = tools();
        let pose = |angle: f64| {
            let axis = chipwise_geom::array::rotate([0., 1., 0.], [1., 0., 0.], angle.to_radians());
            Pose {
                axis,
                tip: chipwise_geom::array::add([4., 0., 1.], chipwise_geom::array::scale(axis, 2.)),
            }
        };
        for (step, angle) in [10., 10., 12.].into_iter().enumerate() {
            let motions = [PoseMove {
                from: pose(0.),
                to: pose(angle),
                tool: Some(1),
                op: Some(0),
                rapid: false,
                line: 1,
                t0: 0.,
                t1: 1.,
            }];
            let sweep = |tiles| {
                sweep_input_remembering(
                    ReplayInput::Poses(&motions, &tools),
                    StockSource::Shape(SHAPE),
                    Settings {
                        spacing: Some(0.1),
                        ..Default::default()
                    },
                    &NEVER_CANCELED,
                    tiles,
                )
                .unwrap()
            };
            let fresh = sweep(None);
            let hit = sweep(Some(&store));
            assert!(fresh.0.sweeps.iter().any(|s| s.sweep.is_turn()));
            assert!(report(&hit) == report(&fresh));
            let (hits, misses) = store.take();
            assert_eq!(hits + misses, TILES);
            if step == 1 {
                assert_eq!(hits, TILES)
            } else {
                assert!(misses > 0);
            }
        }
    }
}
