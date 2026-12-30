//! Material in the stationary part frame, represented by three Cartesian
//! dexel grids. Each ray keeps its entire original interval partitioned by
//! removal sweep so the final result and playback share the same stock.

use crate::{
    part::PartMesh,
    sweep::{Range, Sweep},
    tool::{Component, Layer, Radius, Tool},
};
use archive::Archive;
use chipwise_geom::array::{Point, Pose, Transform, add, dot, norm, scale, sub};
use rayon::prelude::*;
use replay_vec::ReplayVec;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{Hash, Hasher},
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

const TILE: usize = 16;
/// Rays per side of a replay tile.
pub const REPLAY_TILE: usize = TILE;
/// Sparse continuations with at least this many active tiles sweep them in parallel.
const SPARSE_PARALLEL_TILES: usize = 4;
/// A cancellation flag that is never set.
pub static NEVER_CANCELED: AtomicBool = AtomicBool::new(false);

/// Print how long a phase took when `CHIPWISE_PREVIEW_PROFILE=1`.
#[doc(hidden)]
pub fn profile_phase(label: &str, started: std::time::Instant) {
    if std::env::var_os("CHIPWISE_PREVIEW_PROFILE").is_some_and(|value| value == "1") {
        eprintln!(
            "preview {label}: {:.3} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// The error every stock computation returns once `canceled` is set.
#[inline]
pub fn check_canceled(canceled: &AtomicBool) -> Result<(), String> {
    if canceled.load(Ordering::Relaxed) {
        Err("Stock simulation canceled".into())
    } else {
        Ok(())
    }
}
const MAX_VOXELS: usize = 64_000_000;
/// Grids with more cells than this keep compact interval archives, and
/// their classes are stored as runs.
pub const DENSE_CLASS_LIMIT: usize = 8_000_000;
const MAX_ARCHIVE_BYTES: u64 = 12 * 1024 * 1024 * 1024;
const MAX_TILE_INTERVALS: usize = 4_000_000;
/// The most sweeps one program is cut with.
pub const MAX_SWEEPS: usize = 2_000_000;
const MAX_AXIS_CELLS: usize = 2048;
/// The source of a run that no sweep has removed.
pub const UNCUT: u32 = u32::MAX;
/// Class bytes of a [StockMesh] and of a playback volume.
pub const AIR: u8 = 0;
pub const LEFTOVER: u8 = 1;
pub const STOCK: u8 = 2;
pub const GOUGE: u8 = 3;
pub const COLLISION: u8 = 4;
pub const COLLISION_GOUGE: u8 = 5;
/// Playback volumes only: a voxel whose centre misses stock it holds.
pub const THIN: u8 = 6;

fn charge_archive(budget: Option<&AtomicUsize>, bytes: usize) -> Result<(), String> {
    if let Some(budget) = budget {
        let needed = budget.fetch_add(bytes, Ordering::Relaxed) + bytes;
        if needed as u64 > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "Stock needs at least {needed} bytes, exceeding the {MAX_ARCHIVE_BYTES} byte dexel archive budget"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StockShape {
    Box {
        min: Point,
        max: Point,
    },
    Cylinder {
        start: Point,
        end: Point,
        radius: f64,
    },
}

/// Material for a new replay, in the replay's part frame.
pub enum StockSource<'a> {
    Shape(StockShape),
    /// A closed triangle mesh. Face IDs and triangle winding are immaterial.
    Mesh(&'a PartMesh),
    /// Final material from a simulation or planning snapshot.
    Transferred(StockTransfer<'a>),
}

impl<'a> StockSource<'a> {
    /// The transferred stock when there is one, otherwise the shape.
    pub fn from_shape_and_transfer(shape: StockShape, transfer: Option<StockTransfer<'a>>) -> Self {
        transfer.map_or(Self::Shape(shape), Self::Transferred)
    }
}

impl StockShape {
    pub fn bounds(self) -> Result<(Point, Point), String> {
        let (min, max) = match self {
            Self::Box { min, max } => (min, max),
            Self::Cylinder { start, end, radius } => {
                let length = norm(sub(end, start));
                if !length.is_finite() || length <= 0.0 || !radius.is_finite() || radius <= 0.0 {
                    return Err("Stock cylinder needs a positive length and radius".into());
                }
                let axis = scale(sub(end, start), length.recip());
                let spread = |i: usize| radius * (1.0 - axis[i] * axis[i]).max(0.0).sqrt();
                (
                    std::array::from_fn(|i| start[i].min(end[i]) - spread(i)),
                    std::array::from_fn(|i| start[i].max(end[i]) + spread(i)),
                )
            }
        };
        if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] >= max[i]) {
            return Err("Stock bounds need three finite positive dimensions".into());
        }
        Ok((min, max))
    }

    fn cylinder(self) -> Option<Sweep> {
        let Self::Cylinder { start, end, radius } = self else {
            return None;
        };
        let length = norm(sub(end, start));
        let axis = scale(sub(end, start), length.recip());
        let pose = Pose { tip: start, axis };
        let layer = Layer {
            low: 0.0,
            high: length,
            radius: Radius::Linear {
                at_low: radius,
                slope: 0.0,
            },
            max_radius: radius,
            component: Component::Cutter,
        };
        Some(Sweep::new(pose, pose, axis, layer))
    }
}

/// The dexel pitch used when [Settings::spacing] is `None`: 256 cells along
/// the longest side of the stock, and no finer than 0.2 mm.
pub fn default_spacing(longest: f64) -> f64 {
    0.2f64.max(longest / 256.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Dexel pitch target in millimeters. The longest side is at least one cell.
    pub spacing: Option<f64>,
    pub finish_tolerance: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            spacing: None,
            finish_tolerance: 0.1,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collision {
    pub t: f64,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<MoveSource>,
    pub op: Option<usize>,
    pub rotary: bool,
    /// The contact occurred on a commanded feed move with non-cutting intent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub noncutting_feed: bool,
    pub component: Component,
    pub location: Point,
    pub volume_mm3: f64,
}

/// A blank and the sweeps that cut it: three Cartesian ray grids in which
/// every removed run names the sweep that first removed it. It knows no
/// part. `chipwise-sim`'s `Simulation` judges one against a part; the planning stock holds
/// one and nothing else of a replay.
pub struct SweptStock {
    // Keep an analytic seed when available so display samples on another
    // lattice can test both the blank and the cuts at the same position.
    // Transfers and mesh seeds retain their original ray support instead.
    initial_shape: Option<StockShape>,
    // Independently bound continuous material. A sampled continuation
    // never substitutes a mesh, vote or surviving-ray box for this.
    proof: Option<proof::Prefix>,
    // The names of the replay's tiles, when a replay named them. These
    // name only the sampled remount. Continuous evidence has a separate
    // immutable source and must never be restored from a tile key.
    replay_geometry: Option<Arc<ReplayNames>>,
    grid: Grid,
    rays: [ReplayVec<Ray>; 3],
    sweeps: ReplayVec<RecordedSweep>,
    moves: ReplayVec<RecordedMove>,
    remaining_mm3: f64,
}

impl AsRef<SweptStock> for SweptStock {
    fn as_ref(&self) -> &SweptStock {
        self
    }
}

#[derive(Clone)]
struct RecordedMove {
    op: Option<usize>,
    line: usize,
    source: Option<MoveSource>,
    noncutting_feed: bool,
    timing: RecordedTiming,
}

#[derive(Clone)]
enum RecordedTiming {
    /// Move `index` of a machine program, timed by its own model.
    Machine(Arc<dyn MoveClock>, usize),
    Linear {
        start: f64,
        end: f64,
    },
}

impl RecordedMove {
    fn time_at(&self, fraction: f64) -> f64 {
        match &self.timing {
            RecordedTiming::Machine(clock, index) => clock.time_at(*index, fraction),
            &RecordedTiming::Linear { start, end } => start + (end - start) * fraction,
        }
    }

    fn end_time(&self) -> f64 {
        self.time_at(1.0)
    }
}

/// The moves a blank is swept with, and their tools.
pub enum ReplayInput<'a> {
    Machine(&'a dyn MachineMoves, &'a [Tool]),
    Poses(&'a [PoseMove], &'a BTreeMap<u32, Tool>),
}

/// A move between two part-frame tool poses, without any controller state.
/// Tip interpolation is linear and the tool axis turns uniformly on the shortest arc.
#[derive(Clone, Copy, Debug)]
pub struct PoseMove {
    pub from: Pose,
    pub to: Pose,
    pub rapid: bool,
    pub tool: Option<u32>,
    pub op: Option<usize>,
    /// Callers without a source line may use zero.
    pub line: usize,
    /// Start and end time in seconds.
    pub t0: f64,
    pub t1: f64,
}

mod remount;

/// Final stock from a previous setup, remounted by a rigid transform.
#[derive(Clone)]
pub struct StockTransfer<'a> {
    previous: &'a SweptStock,
    /// For each new axis, the corresponding previous axis and its sign.
    axes: Option<[(usize, f64); 3]>,
    transform: Transform,
    shift: Point,
}

impl<'a> StockTransfer<'a> {
    /// `previous` is a swept stock, or a simulation of one.
    pub fn new(
        previous: &'a (impl AsRef<SweptStock> + ?Sized),
        new_to_previous: Transform,
    ) -> Option<Self> {
        let previous = previous.as_ref();
        if new_to_previous.iter().any(|value| !value.is_finite())
            || new_to_previous[12..] != [0.0, 0.0, 0.0, 1.0]
        {
            return None;
        }
        let basis: [Point; 3] =
            std::array::from_fn(|i| std::array::from_fn(|j| new_to_previous[j * 4 + i]));
        for i in 0..3 {
            if (dot(basis[i], basis[i]) - 1.).abs() > 1e-9
                || dot(basis[i], basis[(i + 1) % 3]).abs() > 1e-9
            {
                return None;
            }
        }
        let axes = basis.map(|column| {
            let axis = (0..3)
                .find(|&i| column[i].abs() > 0.5)
                .expect("unit vector");
            (axis, column[axis].signum())
        });
        let aligned = (0..3).all(|i| {
            (0..3).all(|j| {
                let expected = if axes[i].0 == j { axes[i].1 } else { 0. };
                (basis[i][j] - expected).abs() <= 1e-9
            })
        });
        Some(Self {
            previous,
            axes: aligned.then_some(axes),
            transform: new_to_previous,
            shift: [new_to_previous[3], new_to_previous[7], new_to_previous[11]],
        })
    }

    /// Full transferred replay grid bounds in the new setup frame.
    pub fn bounds(&self) -> (Point, Point) {
        let old = self.previous.grid;
        self.remount_bounds(old.min, old.max)
    }

    fn inherited_dims(&self) -> Option<[usize; 3]> {
        Some(self.axes?.map(|(axis, _)| self.previous.grid.dims[axis]))
    }

    /// Bounds of sampled material expressed in the new setup's frame.
    /// The live intervals can miss thin remnants. Use [StockSource::proof]
    /// to bind the continuous solid instead.
    pub fn material_bounds(&self) -> Option<(Point, Point)> {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for (axis, rays) in self.previous.rays.iter().enumerate() {
            for interval in rays.iter().flat_map(|ray| ray.intervals.iter()) {
                if interval.source == UNCUT {
                    min[axis] = min[axis].min(interval.range.low);
                    max[axis] = max[axis].max(interval.range.high);
                }
            }
            if min[axis] > max[axis] {
                return None;
            }
        }
        Some(self.remount_bounds(min, max))
    }

    fn remount_bounds(&self, min: Point, max: Point) -> (Point, Point) {
        // The inverse rotation is the transpose. Project the full box,
        // taking the smaller and larger contribution of each old axis.
        let bound = |new: usize, pick: fn(f64, f64) -> f64| {
            (0..3)
                .map(|old| {
                    let factor = self.transform[4 * old + new];
                    pick(
                        (min[old] - self.shift[old]) * factor,
                        (max[old] - self.shift[old]) * factor,
                    )
                })
                .sum()
        };
        (
            std::array::from_fn(|i| bound(i, f64::min)),
            std::array::from_fn(|i| bound(i, f64::max)),
        )
    }

    fn ray(&self, direction: usize, origin: Point) -> Ray {
        let old = self.previous.grid;
        let Some(permutation) = self.axes else {
            return self.oblique_ray(direction, origin);
        };
        let (old_axis, sign) = permutation[direction];
        let (u, v) = axes(old_axis);
        let mut position = self.shift;
        for (new, (axis, sign)) in permutation.into_iter().enumerate() {
            position[axis] += origin[new] * sign;
        }
        let indices = old.coord_index(position);
        let source = &self.previous.rays[old_axis][indices[u] + indices[v] * old.dims[u]];
        if sign == 1.0
            && self.shift[old_axis] == 0.0
            && source
                .intervals
                .iter()
                .all(|interval| interval.source == UNCUT)
        {
            return source.clone();
        }
        let mut intervals = Vec::new();
        for interval in source.intervals.iter() {
            if interval.source == UNCUT {
                let a = (interval.range.low - self.shift[old_axis]) * sign;
                let b = (interval.range.high - self.shift[old_axis]) * sign;
                intervals.push(Interval {
                    range: Range::new(a.min(b), a.max(b)),
                    source: UNCUT,
                });
            }
        }
        if sign < 0.0 {
            intervals.reverse();
        }
        Ray::from_intervals(intervals)
    }
}

#[derive(Clone, Copy)]
enum InitialStock<'a> {
    Box,
    Cylinder(Sweep),
    Mesh(&'a PartMesh),
    Transferred(&'a StockTransfer<'a>),
    Continued(&'a ReplayVec<Ray>),
}

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub min: Point,
    pub max: Point,
    pub dims: [usize; 3],
    pub pitch: Point,
}

impl Grid {
    /// A grid over a box at about `pitch`, within the cell budget.
    pub fn new(min: Point, max: Point, pitch: f64) -> Result<Self, String> {
        let grid = Self::with_pitch(min, max, pitch)?;
        if grid
            .dims
            .into_iter()
            .try_fold(1usize, usize::checked_mul)
            .is_none_or(|count| count > MAX_VOXELS)
        {
            return Err("Stock resolution exceeds the simulator grid budget".into());
        }
        Ok(grid)
    }

    fn with_pitch(min: Point, max: Point, pitch: f64) -> Result<Self, String> {
        if !pitch.is_finite() || pitch <= 0.0 {
            return Err("Stock spacing must be finite and positive".into());
        }
        if (0..3).any(|i| !(max[i] - min[i]).is_finite() || max[i] <= min[i]) {
            return Err("Stock bounds need three finite positive dimensions".into());
        }
        let dims = Self::cells(min, max, pitch);
        if dims.iter().any(|&n| n > MAX_AXIS_CELLS) {
            return Err(format!(
                "Stock needs a {}×{}×{} grid at {pitch:.6} mm, exceeding the {MAX_AXIS_CELLS} cells per axis budget",
                dims[0], dims[1], dims[2]
            ));
        }
        Self::with_dims(min, max, dims)
    }

    /// Cells along each axis at a requested pitch, before applying grid
    /// budgets. For aligning a small window without allocating the full grid.
    pub fn cells(min: Point, max: Point, pitch: f64) -> [usize; 3] {
        std::array::from_fn(|i| (((max[i] - min[i]) / pitch - 1e-9).ceil() as usize).max(1))
    }

    fn with_dims(min: Point, max: Point, dims: [usize; 3]) -> Result<Self, String> {
        let pitch = std::array::from_fn(|i| (max[i] - min[i]) / dims[i] as f64);
        if pitch.iter().any(|p| !p.is_finite() || *p <= 0.0) {
            return Err("Stock grid needs three finite positive pitches".into());
        }
        Ok(Self {
            min,
            max,
            dims,
            pitch,
        })
    }

    #[inline]
    pub fn count(&self) -> usize {
        self.dims.iter().product()
    }

    /// The centre of a cell.
    #[inline]
    pub fn point(&self, index: [usize; 3]) -> Point {
        std::array::from_fn(|i| self.coordinate(i, index[i]))
    }

    /// The centre of cell `index` along one axis.
    #[inline]
    pub fn coordinate(&self, axis: usize, index: usize) -> f64 {
        self.min[axis] + (index as f64 + 0.5) * self.pitch[axis]
    }

    /// The cell that holds a point, clamped to the grid.
    #[inline]
    pub fn coord_index(&self, point: Point) -> [usize; 3] {
        std::array::from_fn(|i| {
            (((point[i] - self.min[i]) / self.pitch[i]) as usize).min(self.dims[i] - 1)
        })
    }

    /// A cell's position in X-fast order.
    #[inline]
    pub fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        x + self.dims[0] * (y + self.dims[1] * z)
    }

    #[inline]
    pub fn xyz(&self, index: usize) -> [usize; 3] {
        let [nx, ny, _] = self.dims;
        [index % nx, (index / nx) % ny, index / (nx * ny)]
    }
}

/// One run along a ray: its extent, and the sweep that removed it or
/// [UNCUT].
#[derive(Clone, Copy, Debug)]
pub struct Interval {
    pub range: Range,
    pub source: u32,
}

#[derive(Clone, Debug, Default)]
struct Ray(Arc<RayState>);

#[derive(Debug, Default)]
struct RayState {
    intervals: Archive,
    material: Option<Range>,
    live_check: LiveCheck,
}

/// Most cut rays have one to three live intervals, even when they retain a
/// long history of cuts. Keep their slot indices in the ray state's padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum LiveCheck {
    #[default]
    Search,
    Envelope,
    /// Live slot indices in order. Fewer live intervals repeat a slot.
    Slots([u16; 3]),
}

impl LiveCheck {
    fn new(intervals: &[Interval], live_count: usize, exact_envelope: bool) -> Self {
        if exact_envelope {
            return Self::Envelope;
        }
        if !(1..=3).contains(&live_count) || intervals.len() > usize::from(u16::MAX) {
            return Self::Search;
        }
        let mut live = intervals
            .iter()
            .enumerate()
            .filter(|(_, interval)| interval.source == UNCUT)
            .map(|(index, _)| index as u16);
        let first = live.next().expect("live interval");
        let middle = live.next().unwrap_or(first);
        Self::Slots([first, middle, live.next().unwrap_or(middle)])
    }
}

// Interned planning snapshots hold millions of ray states.
const _: () = assert!(size_of::<RayState>() <= 64);

impl Deref for Ray {
    type Target = RayState;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl PartialEq for Ray {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.material_key() == other.material_key()
                && self.live_check == other.live_check
                && self.intervals == other.intervals)
    }
}

impl Eq for Ray {}

impl Hash for Ray {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.material_key().hash(state);
        self.live_check.hash(state);
        self.intervals.hash(state);
    }
}

impl Ray {
    fn new(intervals: Archive, material: Option<Range>, live_check: LiveCheck) -> Self {
        Self(Arc::new(RayState {
            intervals,
            material,
            live_check,
        }))
    }

    fn material_key(&self) -> Option<(u64, u64)> {
        self.material
            .map(|range| (range.low.to_bits(), range.high.to_bits()))
    }

    fn bytes(&self) -> usize {
        self.intervals.bytes() + size_of::<RayState>() - size_of::<Archive>()
    }

    fn from_intervals(intervals: Vec<Interval>) -> Self {
        // Mesh and transferred stock seed only live intervals.
        let live_check = LiveCheck::new(&intervals, intervals.len(), intervals.len() == 1);
        let material = intervals
            .first()
            .zip(intervals.last())
            .map(|(a, b)| Range::new(a.range.low, b.range.high));
        Self::new(Archive::Plain(intervals), material, live_check)
    }

    fn uncut(material: Option<Range>) -> Self {
        Self::new(
            Archive::Plain(
                material
                    .into_iter()
                    .map(|range| Interval {
                        range,
                        source: UNCUT,
                    })
                    .collect(),
            ),
            material,
            if material.is_some() {
                LiveCheck::Envelope
            } else {
                LiveCheck::Search
            },
        )
    }

    fn at(&self, coordinate: f64) -> Option<u32> {
        self.interval_at(coordinate).map(|interval| interval.source)
    }

    fn interval_at(&self, coordinate: f64) -> Option<Interval> {
        let index = self.intervals.partition_upper(|high| high < coordinate);
        self.intervals
            .get(index)
            .filter(|interval| coordinate >= interval.range.low)
    }

    fn has_material(&self, range: Range) -> bool {
        if self
            .material
            .is_none_or(|bounds| bounds.high <= range.low || bounds.low >= range.high)
        {
            return false;
        }
        match self.live_check {
            LiveCheck::Envelope => true,
            LiveCheck::Search => self.intervals.has_material(range),
            LiveCheck::Slots([first, middle, last]) => {
                let overlaps = |slot| {
                    let interval = self.intervals.get(usize::from(slot)).expect("live slot");
                    let ends_before = interval.range.high <= range.low;
                    !ends_before && interval.range.low < range.high
                };
                overlaps(first)
                    || (middle != first && overlaps(middle))
                    || (last != middle && overlaps(last))
            }
        }
    }
}

// Snap tiny end remnants with the same rule in both replay representations.
const RAY_SNAP_MM: f64 = 1e-9;

/// A non-cutting sweep is contact only if it removes at least this much
/// stock along some ray.
///
/// A rapid back up a hole, or along a wall, sweeps the cylinder the cut
/// before it swept. Where a ray grazes that cylinder the two sweeps round
/// differently, and the square root in the chord turns about 1e-13 mm of
/// rounding into about 1e-6 mm of chord: a sliver owned by the rapid. A
/// micrometre is a thousand times that, and a real contact shallower than a
/// micrometre is below what the replay claims to resolve.
///
/// The planning replay applies the same rule, so a planner judging its
/// moves on it sees the contacts the posted replay will report (#531).
const CONTACT_NOISE_MM: f64 = 1e-3;

fn clipped_removal(live: Range, range: Range) -> Option<Range> {
    let mut removed = live.intersect(range)?;
    if removed.low - live.low < RAY_SNAP_MM {
        removed.low = live.low;
    }
    if live.high - removed.high < RAY_SNAP_MM {
        removed.high = live.high;
    }
    Some(removed)
}

fn compare_intervals(a: &Interval, b: &Interval) -> std::cmp::Ordering {
    // Signed zeros compare as equal coordinates. The upper endpoint orders
    // any zero-length transferred slots before a longer slot.
    let compare = |a: f64, b: f64| (a + 0.0).total_cmp(&(b + 0.0));
    compare(a.range.low, b.range.low).then_with(|| compare(a.range.high, b.range.high))
}

/// A continuation starts with its predecessor's ordered removal history.
/// A short cut often appends only a few new removals and live intervals.
/// Bound the number of shifts through that history, then fall back to the
/// general stable sort for larger batches or uncertain prefix order.
fn order_intervals(entries: &mut [Interval]) {
    const MAX_INSERTIONS: usize = 8;
    if entries.len() >= 4 * MAX_INSERTIONS {
        // Strictly increasing lower endpoints suffice for compare_intervals,
        // without assuming that tied or signed-zero endpoints are ordered.
        let mut sorted = 1;
        while sorted < entries.len() && entries[sorted - 1].range.low < entries[sorted].range.low {
            sorted += 1;
        }
        if entries.len() - sorted <= MAX_INSERTIONS {
            for i in sorted..entries.len() {
                let entry = entries[i];
                // Insert after ties, preserving first-removal ownership.
                let pos = entries[..i].partition_point(|e| !compare_intervals(e, &entry).is_gt());
                entries.copy_within(pos..i, pos + 1);
                entries[pos] = entry;
            }
            return;
        }
    }
    entries.sort_by(compare_intervals);
}

impl Ray {
    /// A single sweep can splice one sorted interval archive in place order.
    /// Keep all first-removal sources and the regular replay's bound cache.
    fn after_single_removal(&self, range: Range, source: u32, compact: bool) -> Self {
        if compact && let Some(ray) = self.contiguous_single_removal(range, source) {
            return ray;
        }
        self.general_single_removal(range, source, compact)
    }

    fn general_single_removal(&self, range: Range, source: u32, compact: bool) -> Self {
        // Disjoint live intervals can add at most two boundary fragments.
        let mut intervals = Vec::with_capacity(self.intervals.len() + 2);
        let mut first_live = None::<Range>;
        let mut last_live = None::<Range>;
        let mut live_count = 0;
        let mut append = |range: Range, source| {
            if source == UNCUT {
                first_live.get_or_insert(range);
                last_live = Some(range);
                live_count += 1;
            }
            intervals.push(Interval { range, source });
        };
        let mut changed = false;
        for interval in self.intervals.iter() {
            let live = interval.range;
            if live.low == live.high {
                // Transferred placeholders can tie with slots emitted by
                // both sides of the split. Preserve the general stable order.
                let mut updated = RaySweep::from_ray(self);
                updated.remove(range, source);
                return updated.finish(compact);
            }
            if interval.source != UNCUT || live.high <= range.low || live.low >= range.high {
                append(live, interval.source);
                continue;
            }
            let Some(removed) = clipped_removal(live, range) else {
                append(live, UNCUT);
                continue;
            };
            changed = true;
            if removed.low > live.low + RAY_SNAP_MM {
                append(Range::new(live.low, removed.low), UNCUT);
            }
            append(removed, source);
            if removed.high < live.high - RAY_SNAP_MM {
                append(Range::new(removed.high, live.high), UNCUT);
            }
        }
        let material = if changed
            && self
                .material
                .is_some_and(|m| range.low <= m.low || range.high >= m.high)
        {
            first_live
                .zip(last_live)
                .map(|(first, last)| Range::new(first.low, last.high))
        } else {
            self.material
        };
        // Preserve the general archive order even at snapped endpoints.
        if !intervals.is_sorted_by(|a, b| !compare_intervals(a, b).is_gt()) {
            intervals.sort_by(compare_intervals);
        }
        let exact_envelope = live_count == 1
            && first_live
                .zip(material)
                .is_some_and(|(live, bounds)| bounds.low == live.low && bounds.high == live.high);
        let live_check = LiveCheck::new(&intervals, live_count, exact_envelope);
        Ray::new(Archive::new(intervals, compact), material, live_check)
    }
}

impl Ray {
    /// The general single removal for a contiguous archive with known live
    /// slots, copying the unaffected history instead of rebuilding it. Returns
    /// `None` wherever the general path could differ: unknown live slots,
    /// history that is not strictly increasing (including placeholders), or
    /// fragments that would break contiguity.
    fn contiguous_single_removal(&self, range: Range, source: u32) -> Option<Self> {
        let Archive::Contiguous { low, entries } = &self.intervals else {
            return None;
        };
        let (low, n) = (*low, entries.len());
        let lower = |i: usize| {
            if i == 0 {
                low
            } else {
                archive::endpoint(entries[i - 1])
            }
        };
        let mut slots = [0; 3];
        let slots = match self.live_check {
            LiveCheck::Slots([first, middle, last]) => {
                let mut count = 0;
                for slot in [first, middle, last] {
                    if count == 0 || slots[count - 1] != usize::from(slot) {
                        slots[count] = usize::from(slot);
                        count += 1;
                    }
                }
                &slots[..count]
            }
            LiveCheck::Envelope => {
                let bounds = self.material?;
                let i = entries.partition_point(|&e| archive::endpoint(e) < bounds.high);
                if i >= n || lower(i) != bounds.low || archive::endpoint(entries[i]) != bounds.high
                {
                    return None;
                }
                slots[0] = i;
                &slots[..1]
            }
            LiveCheck::Search => return None,
        };
        let mut previous = low;
        for &e in entries.iter() {
            let high = archive::endpoint(e);
            if !(previous < high) {
                return None;
            }
            previous = high;
        }
        let mut output = Vec::with_capacity(n + 2 * slots.len());
        let mut live = Vec::with_capacity(slots.len() + 2);
        let mut copied = 0;
        let mut changed = false;
        for &i in slots {
            let span = Range::new(lower(i), archive::endpoint(*entries.get(i)?));
            if entries[i][2] != UNCUT || !slots.windows(2).all(|pair| pair[0] < pair[1]) {
                return None;
            }
            output.extend_from_slice(&entries[copied..i]);
            copied = i + 1;
            let removed = (span.high > range.low && span.low < range.high)
                .then(|| clipped_removal(span, range))
                .flatten();
            let Some(removed) = removed else {
                live.push((output.len(), span));
                output.push(entries[i]);
                continue;
            };
            changed = true;
            if removed.low > span.low + RAY_SNAP_MM {
                live.push((output.len(), Range::new(span.low, removed.low)));
                output.push(archive::entry(removed.low, UNCUT));
            } else if removed.low.to_bits() != span.low.to_bits() {
                return None;
            }
            output.push(archive::entry(removed.high, source));
            if removed.high < span.high - RAY_SNAP_MM {
                live.push((output.len(), Range::new(removed.high, span.high)));
                output.push(archive::entry(span.high, UNCUT));
            } else if removed.high.to_bits() != span.high.to_bits() {
                return None;
            }
        }
        output.extend_from_slice(&entries[copied..]);
        let first_live = live.first().map(|&(_, range)| range);
        let last_live = live.last().map(|&(_, range)| range);
        let material = if changed
            && self
                .material
                .is_some_and(|m| range.low <= m.low || range.high >= m.high)
        {
            first_live
                .zip(last_live)
                .map(|(first, last)| Range::new(first.low, last.high))
        } else {
            self.material
        };
        let exact_envelope = live.len() == 1
            && first_live
                .zip(material)
                .is_some_and(|(live, bounds)| bounds.low == live.low && bounds.high == live.high);
        let live_check = if exact_envelope {
            LiveCheck::Envelope
        } else if !(1..=3).contains(&live.len()) || output.len() > usize::from(u16::MAX) {
            LiveCheck::Search
        } else {
            let slot = |k: usize| live[k.min(live.len() - 1)].0 as u16;
            LiveCheck::Slots([slot(0), slot(1), slot(2)])
        };
        Some(Ray::new(
            Archive::Contiguous {
                low,
                entries: output.into_boxed_slice(),
            },
            material,
            live_check,
        ))
    }
}

/// Temporary sweep state. Only live material participates in clipping.
/// Archived intervals keep their first-removal source through finalization.
#[derive(Clone)]
struct RaySweep {
    live: Vec<Range>,
    removed: Vec<Interval>,
    material: Option<Range>,
}

impl RaySweep {
    // Equal inputs to finish produce identical archives, including the
    // first-removal sources, live slots and conservative snapped envelope.
    fn same_history(&self, other: &Self) -> bool {
        let bits = |r: &Range| (r.low.to_bits(), r.high.to_bits());
        let slot = |i: &Interval| (bits(&i.range), i.source);
        self.material.as_ref().map(bits) == other.material.as_ref().map(bits)
            && self.live.iter().map(bits).eq(other.live.iter().map(bits))
            && self
                .removed
                .iter()
                .map(slot)
                .eq(other.removed.iter().map(slot))
    }

    fn from_ray(ray: &Ray) -> Self {
        let mut live = Vec::new();
        let mut removed = Vec::new();
        for interval in ray.intervals.iter() {
            if interval.source == UNCUT {
                live.push(interval.range);
            } else {
                removed.push(interval);
            }
        }
        Self {
            live,
            removed,
            material: ray.material,
        }
    }

    fn has_material(&self, range: Range) -> bool {
        let first = self.live.partition_point(|live| live.high <= range.low);
        self.live
            .get(first)
            .is_some_and(|live| live.low < range.high)
    }

    fn remove(&mut self, range: Range, source: u32) {
        let mut i = self.live.partition_point(|live| live.high <= range.low);
        let mut changed = false;
        while let Some(&live) = self.live.get(i) {
            if live.low >= range.high {
                break;
            }
            let Some(removed) = clipped_removal(live, range) else {
                i += 1;
                continue;
            };
            changed = true;
            self.removed.push(Interval {
                range: removed,
                source,
            });
            if removed.low > live.low + RAY_SNAP_MM {
                self.live[i].high = removed.low;
                i += 1;
                if removed.high < live.high - RAY_SNAP_MM {
                    self.live.insert(i, Range::new(removed.high, live.high));
                    break;
                }
            } else if removed.high < live.high - RAY_SNAP_MM {
                self.live[i].low = removed.high;
                break;
            } else {
                self.live.remove(i);
            }
        }
        // Use the raw cut range for cache refresh. Snapping may leave a
        // conservative cached edge that later sweeps still clip against.
        if changed
            && self
                .material
                .is_some_and(|material| range.low <= material.low || range.high >= material.high)
        {
            self.material = self
                .live
                .first()
                .zip(self.live.last())
                .map(|(a, b)| Range::new(a.low, b.high));
        }
    }

    fn finish(mut self, compact: bool) -> Ray {
        // The cached envelope may conservatively retain a snapped edge.
        // Use it without an archive lookup only when it is the live interval.
        let live_count = self.live.len();
        let exact_envelope = matches!(self.live.as_slice(), [live] if self.material.is_some_and(
            |bounds| bounds.low == live.low && bounds.high == live.high
        ));
        self.removed
            .extend(self.live.into_iter().map(|range| Interval {
                range,
                source: UNCUT,
            }));
        order_intervals(&mut self.removed);
        let live_check = LiveCheck::new(&self.removed, live_count, exact_envelope);
        Ray::new(
            Archive::new(self.removed, compact),
            self.material,
            live_check,
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct RecordedSweep {
    sweep: Sweep,
    motion: usize,
    f0: f64,
    f1: f64,
    component: Component,
    collision: bool,
    rotary: bool,
}

impl RecordedSweep {
    /// Whether both are the same sweep of the same move, bit for bit in
    /// everything the ray solver and the replay's totals read.
    fn same(&self, other: &Self) -> bool {
        self.sweep.same_replay_geometry(&other.sweep)
            && self.motion == other.motion
            && self.f0.to_bits() == other.f0.to_bits()
            && self.f1.to_bits() == other.f1.to_bits()
            && self.component == other.component
            && self.collision == other.collision
            && self.rotary == other.rotary
    }
}

struct Tile {
    begin: [usize; 2],
    end: [usize; 2],
    rays: TileRays,
    sweeps: Vec<u32>,
    /// A replay's name for the tile, when it has one.
    name: Option<TileName>,
    /// A replay's summary of the tile: kept by a store, or made by this sweep.
    kept: Option<Arc<ReplayTile>>,
    resume: Option<tiles::Resume>,
}

/// A replay tile read ray by ray in row order.
struct TileReader {
    columns: std::ops::Range<usize>,
    rays: std::vec::IntoIter<Ray>,
    kept: Arc<ReplayTile>,
    sources: Vec<u32>,
    /// The next ray, live run and contact.
    ray: u32,
    live: usize,
    contact: usize,
}

impl TileReader {
    fn new(tile: Tile) -> Self {
        let TileRays::Dense(rays) = tile.rays else {
            unreachable!("dense sweep")
        };
        Self {
            columns: tile.begin[0]..tile.end[0],
            rays: rays.into_iter(),
            kept: tile.kept.expect("replay tile summary"),
            sources: tile.sweeps,
            ray: 0,
            live: 0,
            contact: 0,
        }
    }
}

#[derive(Debug)]
enum TileRays {
    Dense(Vec<Ray>),
    Changed(Vec<(usize, Ray)>),
}

/// The two axes across a ray along `axis`, in the order rays are stored:
/// ray `(a, b)` is slot `a + dims[u] * b`.
#[inline]
pub fn axes(axis: usize) -> (usize, usize) {
    ((axis + 1) % 3, (axis + 2) % 3)
}

/// Where ray `(a, b)` along `axis` crosses the other two axes. Its own
/// coordinate is zero.
#[inline]
pub fn ray_point(grid: Grid, axis: usize, a: usize, b: usize) -> Point {
    let (u, v) = axes(axis);
    let mut point = [0.0; 3];
    point[u] = grid.coordinate(u, a);
    point[v] = grid.coordinate(v, b);
    point
}

/// Why a sweep stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepCause {
    /// The program exceeded the sweep count or refinement budget.
    Budget,
    /// Anything else; the message says what.
    Failed,
}

/// A failure of the sweep, with the offending move when known. The index
/// refers to the current input, including when a compiled toolpath was reused.
#[derive(Debug)]
pub struct SweepError {
    pub motion: Option<usize>,
    pub cause: SweepCause,
    pub message: String,
}

impl std::fmt::Display for SweepError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)?;
        if let Some(index) = self.motion {
            write!(formatter, " at move {}", index + 1)?;
        }
        Ok(())
    }
}

impl std::error::Error for SweepError {}

impl From<String> for SweepError {
    fn from(message: String) -> Self {
        Self {
            motion: None,
            cause: SweepCause::Failed,
            message,
        }
    }
}

impl SweepError {
    fn budget(motion: usize) -> Self {
        Self {
            motion: Some(motion),
            cause: SweepCause::Budget,
            message: "Program exceeds the simulator sweep budget".into(),
        }
    }

    /// For callers without a named operation table, give the one-based
    /// operation ordinal and input line where available.
    pub fn describe(self, location: impl FnOnce(usize) -> (Option<usize>, usize)) -> String {
        let Some(index) = self.motion else {
            return self.message;
        };
        let (op, line) = location(index);
        let mut message = self.to_string();
        if let Some(op) = op {
            message.push_str(&format!(", operation {}", op + 1));
        }
        if line > 0 {
            message.push_str(&format!(", line {line}"));
        }
        message
    }
}

// A batch can straddle the limit. Report the first record that would
// overflow it, accounting for a cached batch's path-local move indices.
fn check_batch(used: usize, records: &[RecordedSweep], first: usize) -> Result<(), SweepError> {
    check_batch_motion(MAX_SWEEPS - used, first, |i| {
        records.get(i).map(|r| r.motion)
    })
}

fn check_batch_motion(
    remaining: usize,
    first: usize,
    motion_at: impl FnOnce(usize) -> Option<usize>,
) -> Result<(), SweepError> {
    if let Some(motion) = motion_at(remaining) {
        return Err(SweepError::budget(first + motion));
    }
    Ok(())
}

/// Cut a blank with the sweeps of a program: the swept stock, and every
/// contact between the stock and a part of the tool that may not cut.
pub fn sweep_input(
    input: ReplayInput<'_>,
    stock: StockSource<'_>,
    settings: Settings,
    canceled: &AtomicBool,
) -> Result<(SweptStock, Vec<Collision>), SweepError> {
    sweep_input_remembering(input, stock, settings, canceled, None)
}

/// An uncached replay on a subvolume of the original analytic blank.
/// Only the grid is cropped. Ray initialization still uses the full shape.
pub struct StockWindow<'a> {
    stock: StockSource<'a>,
    grid: Grid,
}

impl<'a> StockWindow<'a> {
    /// Restrict the replay to a box contained in the shape's bounds.
    pub fn new(shape: StockShape, min: Point, max: Point, spacing: f64) -> Result<Self, String> {
        let (low, high) = shape.bounds()?;
        // A box seeds each ray to both grid limits. Extending the grid
        // beyond the blank would manufacture material at a real edge.
        if (0..3).any(|i| min[i] < low[i] || max[i] > high[i]) {
            return Err("Stock window lies outside the blank bounds".into());
        }
        Ok(Self {
            stock: StockSource::Shape(shape),
            grid: Grid::new(min, max, spacing)?,
        })
    }

    /// A rigid remount preserves a cropped window only under an exact
    /// signed axis permutation. Even a small tilt can need outside rays.
    pub fn supports_remount(transform: Transform) -> bool {
        (0..3).all(|i| {
            (0..3).all(|j| {
                let x = transform[4 * i + j];
                x == 0. || x.abs() == 1.
            })
        })
    }

    /// Inherit the completed window's lattice under an axis permutation.
    pub fn remount(transfer: StockTransfer<'a>) -> Result<Self, String> {
        let dims = transfer
            .inherited_dims()
            .filter(|_| Self::supports_remount(transfer.transform))
            .ok_or("Stock window requires an aligned remount")?;
        let (min, max) = transfer.bounds();
        Ok(Self {
            stock: StockSource::Transferred(transfer),
            grid: Grid::with_dims(min, max, dims)?,
        })
    }

    /// The fitted grid, available before allocating rays.
    pub fn grid(&self) -> Grid {
        self.grid
    }

    /// The result describes only this window and carries no verification.
    pub fn sweep(
        self,
        input: ReplayInput<'_>,
        canceled: &AtomicBool,
    ) -> Result<SweptStock, SweepError> {
        check_canceled(canceled)?;
        let (stock, _) = sweep_on_grid(input, self.stock, self.grid, canceled, None)?;
        Ok(stock)
    }
}

/// Sweep the program, reusing the tiles a store kept from earlier replays.
/// A tile is reused when its blank and its ordered sweeps are the same, so
/// only the tiles an edited toolpath reaches are swept again. Motion
/// attribution, times, volume and contacts come from this invocation, summed
/// in the same axis and ray order as a sweep without a store.
pub fn sweep_input_remembering(
    input: ReplayInput<'_>,
    stock: StockSource<'_>,
    settings: Settings,
    canceled: &AtomicBool,
    store: Option<&dyn ReplayTileStore>,
) -> Result<(SweptStock, Vec<Collision>), SweepError> {
    check_canceled(canceled)?;
    let (min, max) = match &stock {
        StockSource::Shape(shape) => shape.bounds()?,
        StockSource::Mesh(mesh) => mesh.bounds(),
        StockSource::Transferred(transfer) => transfer.bounds(),
    };
    let longest = (0..3).map(|i| max[i] - min[i]).reduce(f64::max).unwrap();
    let spacing = settings.spacing.unwrap_or_else(|| default_spacing(longest));
    if !settings.finish_tolerance.is_finite() || settings.finish_tolerance < 0.0 {
        return Err("Finish tolerance must be finite and nonnegative"
            .to_string()
            .into());
    }
    let grid = match (&stock, settings.spacing) {
        (StockSource::Transferred(transfer), None) => match transfer.inherited_dims() {
            Some(dims) => Grid::with_dims(min, max, dims)?,
            None => Grid::with_pitch(min, max, spacing)?,
        },
        _ => Grid::with_pitch(min, max, spacing)?,
    };
    sweep_on_grid(input, stock, grid, canceled, store)
}

fn sweep_on_grid(
    input: ReplayInput<'_>,
    stock: StockSource<'_>,
    grid: Grid,
    canceled: &AtomicBool,
    store: Option<&dyn ReplayTileStore>,
) -> Result<(SweptStock, Vec<Collision>), SweepError> {
    let compile_started = std::time::Instant::now();
    let posed = match &input {
        ReplayInput::Poses(motions, tools) => Some((*motions, *tools)),
        ReplayInput::Machine(..) => None,
    };
    let (sweeps, moves) = match input {
        ReplayInput::Machine(program, tools) => {
            let layers = tools
                .iter()
                .map(Tool::layers)
                .collect::<Result<Vec<_>, _>>()?;
            let mut compiler = SweepCompiler {
                sweeps: Vec::new(),
                tools: &layers,
                compiled: store.and_then(|s| s.compiled()),
                grid,
            };
            program.compile(&mut compiler, canceled)?;
            let clock = program.clock();
            let moves = program
                .records()
                .into_iter()
                .enumerate()
                .map(|(index, record)| RecordedMove {
                    op: record.op,
                    line: record.line,
                    source: record.source,
                    noncutting_feed: record.noncutting_feed,
                    timing: RecordedTiming::Machine(clock.clone(), index),
                })
                .collect::<Vec<_>>();
            (compiler.sweeps, moves)
        }
        ReplayInput::Poses(moves, tools) => {
            let layers = tools
                .iter()
                .map(|(&number, tool)| Ok((number, tool.layers()?)))
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            let sweeps = pose::compile(moves, &layers, grid, canceled)?;
            let moves = moves
                .iter()
                .map(|movement| RecordedMove {
                    op: movement.op,
                    line: movement.line,
                    source: None,
                    noncutting_feed: false,
                    timing: RecordedTiming::Linear {
                        start: movement.t0,
                        end: movement.t1,
                    },
                })
                .collect::<Vec<_>>();
            (sweeps, moves)
        }
    };
    profile_phase("replay compile", compile_started);
    let started = std::time::Instant::now();
    let run = tiles::Run::new(&stock, grid, &sweeps, &moves, canceled, store)?;
    profile_phase("replay toolpath digests", started);
    check_canceled(canceled)?;
    let at = std::time::Instant::now();
    let live = run.live_key(&sweeps, &moves, canceled)?;
    let initial_shape = match &stock {
        StockSource::Shape(shape) => Some(*shape),
        StockSource::Transferred(_) | StockSource::Mesh(_) => None,
    };
    // Explicit poses have a known motion law. Never reconstruct machine
    // history from sampled sweeps or borrow a prefix with cached rays.
    let proof = match posed {
        Some((motions, tools)) => seed::posed(&stock, motions, tools, canceled),
        None if sweeps.is_empty() && moves.is_empty() => {
            seed::posed(&stock, &[], &BTreeMap::new(), canceled)
        }
        None => None,
    };
    check_canceled(canceled)?;
    if let Some((store, key)) = live {
        profile_phase("assembled proof", at);
        check_canceled(canceled)?;
        if let Some((rays, names, remaining_mm3)) = store.get(key) {
            check_canceled(canceled)?;
            profile_phase("assembled proof and hit", at);
            return Ok((
                SweptStock {
                    initial_shape,
                    proof,
                    replay_geometry: Some(names),
                    grid,
                    rays,
                    sweeps: sweeps.into(),
                    moves: moves.into(),
                    remaining_mm3,
                },
                Vec::new(),
            ));
        }
    }
    let initial = match &stock {
        StockSource::Transferred(transfer) => InitialStock::Transferred(transfer),
        StockSource::Mesh(mesh) => InitialStock::Mesh(mesh),
        StockSource::Shape(shape) => shape
            .cylinder()
            .map_or(InitialStock::Box, InitialStock::Cylinder),
    };
    let mut rays = std::array::from_fn(|_| Vec::new());
    let mut remaining_mm3 = 0.0;
    let mut collisions = BTreeMap::new();
    // The longest run of stock each contact removes along one ray.
    let mut reach = BTreeMap::new();
    let intervals = AtomicUsize::new(0);
    let mut names = [Vec::new(), Vec::new(), Vec::new()];
    let sweep_started = std::time::Instant::now();
    for axis in 0..3 {
        let (u, v) = axes(axis);
        let limits = Range::new(grid.min[axis], grid.max[axis]);
        let tiles = sweep_tiles(
            grid,
            axis,
            limits,
            initial,
            &sweeps,
            0,
            Some(&intervals),
            canceled,
            SweepBins::Dense,
            Some(&run),
        )?;
        names[axis] = tiles.iter().map(|tile| tile.name).collect();
        // Read each tile's sums in axis and ray order, the order of one pass
        // over the whole grid, so the totals do not depend on what was kept.
        let ray_area = grid.pitch[u] * grid.pitch[v] / 3.0;
        let ntu = grid.dims[u].div_ceil(TILE);
        let mut tiles: Vec<_> = tiles.into_iter().map(TileReader::new).collect();
        let mut grid_rays = Vec::with_capacity(grid.dims[u] * grid.dims[v]);
        for (band, tile_row) in tiles.chunks_mut(ntu).enumerate() {
            let first = band * TILE;
            for row in first..(first + TILE).min(grid.dims[v]) {
                check_canceled(canceled)?;
                for tile in tile_row.iter_mut() {
                    for column in tile.columns.clone() {
                        grid_rays.push(tile.rays.next().expect("tile ray"));
                        while let Some(&(ray, volume)) = tile.kept.live().get(tile.live)
                            && ray == tile.ray
                        {
                            remaining_mm3 += volume;
                            tile.live += 1;
                        }
                        while let Some(found) = tile.kept.contacts().get(tile.contact)
                            && found.ray == tile.ray
                        {
                            tile.contact += 1;
                            let length = found.range.high - found.range.low;
                            let volume = length * ray_area;
                            let record = &sweeps[tile.sources[found.ordinal as usize] as usize];
                            let m = &moves[record.motion];
                            let mut origin = ray_point(grid, axis, column, row);
                            origin[axis] = (found.range.low + found.range.high) * 0.5;
                            let time = contact_time(record, m, origin);
                            let key = (record.motion, record.component);
                            let longest: &mut f64 = reach.entry(key).or_default();
                            *longest = longest.max(length);
                            // Cached contacts store sweep ordinals. Read feed
                            // provenance from this replay's bound move.
                            let collision = collisions.entry(key).or_insert(Collision {
                                t: time,
                                line: m.line,
                                source: m.source,
                                op: m.op,
                                rotary: record.rotary,
                                noncutting_feed: m.noncutting_feed,
                                component: record.component,
                                location: origin,
                                volume_mm3: 0.0,
                            });
                            collision.volume_mm3 += volume;
                            if time < collision.t {
                                collision.t = time;
                                collision.location = origin;
                            }
                        }
                        tile.ray += 1;
                    }
                }
            }
        }
        rays[axis] = grid_rays;
    }
    profile_phase("replay sweep grids", sweep_started);
    check_canceled(canceled)?;
    let replay_geometry = run.publish(names);
    // Even sub-noise contacts take the normal time-dependent reduction.
    let live = live.filter(|_| collisions.is_empty() && replay_geometry.is_some());
    let result = SweptStock {
        initial_shape,
        proof,
        replay_geometry,
        grid,
        rays: if live.is_some() {
            rays.map(|axis| ReplayVec::Live(Arc::new(axis)))
        } else {
            rays.map(ReplayVec::from)
        },
        sweeps: sweeps.into(),
        moves: moves.into(),
        remaining_mm3,
    };
    if let Some((store, key)) = live {
        check_canceled(canceled)?;
        store.remember(key, &result);
    }
    collisions.retain(|key, _| reach[key] >= CONTACT_NOISE_MM);
    Ok((result, collisions.into_values().collect()))
}

#[derive(Clone, Copy)]
struct SweepMeta {
    motion: usize,
    line: usize,
    rapid: bool,
    rotary: bool,
    interpolation_error: f64,
}

fn append_span(
    sweeps: &mut Vec<RecordedSweep>,
    layers: &[Layer],
    grid: Grid,
    meta: SweepMeta,
    [f0, f1]: [f64; 2],
    from: Pose,
    to: Pose,
) -> Result<(), SweepError> {
    let orientation = add(from.axis, to.axis);
    let length = norm(orientation);
    let translation = sub(to.tip, from.tip);
    if !length.is_finite()
        || length <= 0.0
        || !from.tip.into_iter().chain(to.tip).all(f64::is_finite)
        || !translation.into_iter().all(f64::is_finite)
    {
        return Err(format!("Invalid tool pose on line {}", meta.line).into());
    }
    let axis = scale(orientation, length.recip());
    // A point crosses disjoint axial slabs in translation order. On an upward
    // move the holder can reach stock before the cutter reaches the same point.
    let upward = dot(translation, axis) > 0.0;
    let spacing = grid.pitch.into_iter().reduce(f64::min).unwrap();
    for i in 0..layers.len() {
        let layer = layers[if upward { layers.len() - 1 - i } else { i }];
        let collision = meta.rapid || layer.component != Component::Cutter;
        let sweep = Sweep::between(
            from,
            to,
            axis,
            layer,
            spacing,
            collision,
            meta.interpolation_error,
        )
        .map_err(|()| SweepError::budget(meta.motion))?;
        if (0..3).any(|i| sweep.min[i] > grid.max[i] || sweep.max[i] < grid.min[i]) {
            continue;
        }
        if sweeps.len() == MAX_SWEEPS {
            return Err(SweepError::budget(meta.motion));
        }
        sweeps.push(RecordedSweep {
            sweep,
            motion: meta.motion,
            f0,
            f1,
            component: layer.component,
            rotary: meta.rotary,
            collision,
        });
    }
    Ok(())
}

struct TransverseRows {
    across: usize,
    first: usize,
    sections: Vec<Option<Range>>,
}

#[allow(clippy::too_many_arguments)]
fn sweep_grid(
    grid: Grid,
    axis: usize,
    limits: Range,
    initial: InitialStock<'_>,
    sweeps: &[RecordedSweep],
    source_offset: u32,
    interval_budget: Option<&AtomicUsize>,
    canceled: &AtomicBool,
    replay: Option<&tiles::Run<'_>>,
) -> Result<Vec<Ray>, String> {
    let tiles = sweep_tiles(
        grid,
        axis,
        limits,
        initial,
        sweeps,
        source_offset,
        interval_budget,
        canceled,
        SweepBins::Dense,
        replay,
    )?;
    let (u, v) = axes(axis);
    let ntu = grid.dims[u].div_ceil(TILE);
    let mut tiles: Vec<_> = tiles
        .into_iter()
        .map(|tile| {
            let TileRays::Dense(rays) = tile.rays else {
                unreachable!("dense sweep")
            };
            (tile.begin[0]..tile.end[0], rays.into_iter())
        })
        .collect();
    let mut rays = Vec::with_capacity(grid.dims[u] * grid.dims[v]);
    for (band, tile_row) in tiles.chunks_mut(ntu).enumerate() {
        let first = band * TILE;
        for row in first..(first + TILE).min(grid.dims[v]) {
            let offset = row * grid.dims[u];
            for (columns, tile_rays) in tile_row.iter_mut() {
                if let InitialStock::Continued(previous) = initial
                    && tile_rays.len() == 0
                {
                    rays.extend(
                        columns
                            .clone()
                            .map(|column| previous[offset + column].clone()),
                    );
                } else {
                    rays.extend(tile_rays.by_ref().take(columns.len()));
                }
            }
        }
    }
    Ok(rays)
}

enum SweepBins<'a> {
    Dense,
    /// Only changed rays are returned. Skip tiles the caller already
    /// recovered from the same commit on identical live material.
    Sparse {
        reused: &'a [bool],
    },
}

/// Transverse rows one commit caches on one axis, over all its sweeps.
const MAX_CACHED_ROWS: usize = 4_000_000;
/// Broad tile references one commit's sweeps may make on one axis.
const MAX_SWEEP_REFERENCES: usize = 64_000_000;

/// A sweep's grid cells: the first, the last, and the axis of a band.
type Footprint = ([usize; 3], [usize; 3], Option<usize>);

fn footprints<'a>(
    grid: Grid,
    sweeps: impl IntoIterator<Item = &'a RecordedSweep>,
) -> Vec<Footprint> {
    sweeps
        .into_iter()
        .map(|record| {
            let swept = record.sweep;
            (
                grid.coord_index(swept.min),
                grid.coord_index(swept.max),
                swept.planar_axis(),
            )
        })
        .collect()
}

type CachedRows = Option<(usize, usize, std::ops::RangeInclusive<usize>)>;

/// The transverse ray intersection is identical for every spindle
/// coordinate within a horizontal cylindrical band, so [sweep_tiles] solves
/// each radial row once across all tiles. These are the rows it caches for
/// each sweep on `axis`, and whether the budget a commit spends over all its
/// sweeps left out a sweep that would otherwise have had them.
fn cached_rows(axis: usize, footprints: &[Footprint]) -> (Vec<CachedRows>, bool) {
    let (u, v) = axes(axis);
    let mut row_budget = MAX_CACHED_ROWS;
    let mut spent = false;
    let rows = footprints
        .iter()
        .map(|&(min, max, spindle)| {
            spindle
                .filter(|&spindle| spindle != axis)
                .and_then(|spindle| {
                    let across = if spindle == v { u } else { v };
                    let count = max[across] - min[across] + 1;
                    // The cache is only useful when a band spans multiple axial tiles.
                    if max[spindle] - min[spindle] < TILE {
                        return None;
                    }
                    if count > row_budget {
                        spent = true;
                        return None;
                    }
                    row_budget -= count;
                    Some((spindle, across, min[across]..=max[across]))
                })
        })
        .collect();
    (rows, spent)
}

/// The broad tile references [sweep_tiles] counts for a sweep on `axis`.
fn broad_references(axis: usize, min: [usize; 3], max: [usize; 3]) -> usize {
    let (u, v) = axes(axis);
    let [a, b] = [u, v].map(|axis| max[axis] / TILE - min[axis] / TILE + 1);
    a * b
}

/// Whether one commit of `sweeps` solves each of them as a commit of any
/// run of them does: [sweep_tiles] spends its row cache and its reference
/// limit over a whole commit, and here neither runs out.
fn solved_alike_in_runs<'a>(
    grid: Grid,
    sweeps: impl IntoIterator<Item = &'a RecordedSweep>,
) -> bool {
    let footprints = footprints(grid, sweeps);
    (0..3).all(|axis| {
        !cached_rows(axis, &footprints).1
            && footprints
                .iter()
                .map(|&(min, max, _)| broad_references(axis, min, max))
                .sum::<usize>()
                <= MAX_SWEEP_REFERENCES
    })
}

// Both full snapshots and prepared replay deltas use these exact same bins
// and per-ray solvers. A continued tile without a sweep keeps no local copy.
#[allow(clippy::too_many_arguments)]
fn sweep_tiles(
    grid: Grid,
    axis: usize,
    limits: Range,
    initial: InitialStock<'_>,
    sweeps: &[RecordedSweep],
    source_offset: u32,
    interval_budget: Option<&AtomicUsize>,
    canceled: &AtomicBool,
    bins: SweepBins<'_>,
    replay: Option<&tiles::Run<'_>>,
) -> Result<Vec<Tile>, String> {
    let sparse_bins = matches!(bins, SweepBins::Sparse { .. });
    let reused = match bins {
        SweepBins::Sparse { reused } => reused,
        SweepBins::Dense => &[][..],
    };
    let sparse_predecessor = match initial {
        InitialStock::Continued(previous) if sparse_bins => Some(previous),
        _ => None,
    };
    let (u, v) = axes(axis);
    let ntu = grid.dims[u].div_ceil(TILE);
    let ntv = grid.dims[v].div_ceil(TILE);
    let tile_at = |id: usize| {
        let begin = [id % ntu * TILE, id / ntu * TILE];
        let end = [
            (begin[0] + TILE).min(grid.dims[u]),
            (begin[1] + TILE).min(grid.dims[v]),
        ];
        Tile {
            begin,
            end,
            rays: if sparse_bins {
                TileRays::Changed(Vec::new())
            } else {
                TileRays::Dense(Vec::new())
            },
            sweeps: Vec::new(),
            name: None,
            kept: None,
            resume: None,
        }
    };
    let mut tiles: Vec<_> = if sparse_bins {
        Vec::new()
    } else {
        (0..ntu * ntv).map(tile_at).collect()
    };
    let mut active_tiles = BTreeMap::new();
    let footprints = footprints(grid, sweeps);
    let (rows_to_prepare, spent) = cached_rows(axis, &footprints);
    let coordinates = [u, v].map(|axis| {
        (0..grid.dims[axis])
            .map(|index| grid.coordinate(axis, index))
            .collect::<Vec<_>>()
    });
    let mut references = 0usize;
    let mut ray_ranges = Vec::with_capacity(sweeps.len());
    for (index, (record, &(min, max, _))) in sweeps.iter().zip(&footprints).enumerate() {
        if index % 128 == 0 {
            check_canceled(canceled)?;
        }
        references += broad_references(axis, min, max);
        if references > MAX_SWEEP_REFERENCES {
            return Err(format!(
                "Program needs more than {MAX_SWEEP_REFERENCES} sweep references in one dexel axis"
            ));
        }
        // The broad bin includes cells whose centers can lie outside the
        // sweep bounds. Trim them once before adding the sweep to tiles.
        let [columns, rows] = [0, 1].map(|direction| {
            let axis = [u, v][direction];
            let begin = min[axis];
            let end = max[axis] + 1;
            let centers = &coordinates[direction][begin..end];
            let inside = |&center: &f64| {
                center >= record.sweep.min[axis] && center <= record.sweep.max[axis]
            };
            centers
                .iter()
                .position(inside)
                .zip(centers.iter().rposition(inside))
                .map_or(begin..begin, |(first, last)| {
                    begin + first..begin + last + 1
                })
        });
        if !columns.is_empty() && !rows.is_empty() {
            for b in rows.start / TILE..rows.end.div_ceil(TILE) {
                for a in columns.start / TILE..columns.end.div_ceil(TILE) {
                    let bin = a + b * ntu;
                    // Count all broad references above, even for a cache hit:
                    // the limit must refuse the same jobs as a fresh sweep.
                    if reused.get(bin) == Some(&true) {
                        continue;
                    }
                    let tile = if sparse_bins {
                        active_tiles.entry(bin).or_insert_with(|| tile_at(bin))
                    } else {
                        &mut tiles[bin]
                    };
                    tile.sweeps.push(index as u32);
                }
            }
        }
        ray_ranges.push([columns, rows]);
    }
    if sparse_bins {
        tiles.extend(active_tiles.into_values());
    }
    // A replay names each tile and takes the tiles a store kept before it
    // prepares any sweep, so a sweep that reaches only kept tiles costs
    // nothing more.
    if let Some(run) = replay {
        let transverse: Vec<bool> = rows_to_prepare.iter().map(Option::is_some).collect();
        tiles.par_iter_mut().for_each(|tile| {
            tile.name = run.name(axis, tile.begin, tile.end, &tile.sweeps, &transverse);
            tile.kept = tile.name.and_then(|name| run.find(&name.key));
            if tile.kept.is_none() {
                tile.resume = run.resume(axis, tile.begin, tile.end, &tile.sweeps, &transverse);
            }
        });
    }
    // Planning omits reused tiles entirely. Keep the original row-budget
    // decisions, but prepare rows only for sweeps used by a remaining tile.
    let needed = (replay.is_some() || !reused.is_empty()).then(|| {
        let mut mask = vec![false; sweeps.len()];
        for tile in tiles.iter().filter(|tile| tile.kept.is_none()) {
            for &source in &tile.sweeps {
                mask[source as usize] = true;
            }
        }
        mask
    });
    let transverse_rows: Vec<_> = sweeps
        .par_iter()
        .zip(rows_to_prepare)
        .enumerate()
        .map(|(index, (record, rows))| {
            let Some((spindle, across, rows)) = rows else {
                return Ok(None);
            };
            if needed.as_ref().is_some_and(|needed| !needed[index]) {
                return Ok(None);
            }
            check_canceled(canceled)?;
            let swept = record.sweep;
            let middle = swept.min[spindle].midpoint(swept.max[spindle]);
            let first = *rows.start();
            let intersection = swept.along(axis);
            let sections = rows
                .map(|index| {
                    let mut point = [0.0; 3];
                    point[spindle] = middle;
                    point[across] = grid.coordinate(across, index);
                    intersection.at(point, limits)
                })
                .collect();
            Ok::<_, String>(Some(TransverseRows {
                across,
                first,
                sections,
            }))
        })
        .collect::<Result<_, _>>()?;
    let empty = Ray::default();
    let track_intervals = interval_budget.is_some();
    // Planning retains many snapshots and their interval history. Use the
    // same lossless archive representation as dense independent replays.
    let compact = !track_intervals || grid.count() > DENSE_CLASS_LIMIT;
    let sweep_tile = |[a0, b0]: [usize; 2],
                      [a1, b1]: [usize; 2],
                      sources: &[u32],
                      resume: Option<&tiles::Resume>| {
        check_canceled(canceled)?;
        let width = a1 - a0;
        // Keep the shared box ray local to the tile so workers do not
        // contend on one reference count when seeding the blank.
        let blank_ray = matches!(initial, InitialStock::Box).then(|| Ray::uncut(Some(limits)));
        let mut rays = Vec::new();
        if sparse_predecessor.is_none() {
            rays.reserve_exact(width * (b1 - b0));
            for b in b0..b1 {
                for a in a0..a1 {
                    let ray = match initial {
                        InitialStock::Box => blank_ray.as_ref().expect("box ray").clone(),
                        InitialStock::Cylinder(cylinder) => cylinder
                            .ray(ray_point(grid, axis, a, b), axis, limits)
                            .map_or_else(|| empty.clone(), |range| Ray::uncut(Some(range))),
                        InitialStock::Mesh(mesh) => {
                            let point = ray_point(grid, axis, a, b);
                            mesh_stock_ray(
                                mesh,
                                axis,
                                [point[u], point[v]],
                                [grid.pitch[u], grid.pitch[v]],
                            )
                            .unwrap_or_else(|| empty.clone())
                        }
                        InitialStock::Transferred(transfer) => {
                            transfer.ray(axis, ray_point(grid, axis, a, b))
                        }
                        InitialStock::Continued(rays) => rays[a + b * grid.dims[u]].clone(),
                    };
                    rays.push(ray);
                }
            }
        }
        let seeded_bytes = if interval_budget.is_none() {
            0
        } else if matches!(initial, InitialStock::Box) {
            blank_ray.as_ref().map_or(0, |ray| ray.intervals.bytes())
        } else {
            rays.iter().map(|ray| ray.intervals.bytes()).sum()
        };
        if sources.is_empty() {
            charge_archive(interval_budget, seeded_bytes)?;
            return Ok(Some((TileRays::Dense(rays), seeded_bytes)));
        }
        // Most sweeps only reach a subset of the binned rays. Keep the
        // original archived intervals until a ray actually loses material.
        let single = sparse_predecessor.is_some()
            && sources.len() == 1
            && !sweeps[sources[0] as usize].sweep.is_tilting();
        let mut changed_rays = Vec::new();
        let mut shared = (!track_intervals)
            .then(|| HashSet::with_hasher(ahash::RandomState::with_seeds(0, 1, 2, 3)));
        let mut intern = |mut ray: Ray| {
            if let Some(shared) = &mut shared {
                if let Some(existing) = shared.get(&ray) {
                    ray = Ray::clone(existing);
                } else {
                    shared.insert(ray.clone());
                }
            }
            ray
        };
        let count = if single { 0 } else { width * (b1 - b0) };
        let mut changed = Vec::with_capacity(count);
        changed.resize_with(count, || None::<RaySweep>);
        // Once the row budget runs out we must keep solving against live
        // limits. Clipping a precomputed section can round differently.
        // Remember just the last direct solve per transverse position in
        // this tile. Its source fixes the sweep, including its orientation.
        let mut direct = spent.then_some([None; TILE]);
        let mut axial_rows = BTreeMap::<[u64; 2], [u32; TILE]>::new();
        let mut tile_intervals = 0;
        let mut start = 0;
        if let Some(resume) = resume
            && let Some(hit) = &resume.hit
        {
            start = resume.split;
            tile_intervals = hit.restore(&sources[..start], &mut changed, &mut axial_rows);
        }
        let mut tilted_runs = Vec::new();
        for (i, &source) in sources.iter().enumerate().skip(start) {
            if let (Some(run), Some(resume)) = (replay, resume)
                && i == resume.split
                && resume.hit.is_none()
            {
                run.save(resume, &sources[..i], &changed, &axial_rows, tile_intervals);
            }
            if i % 32 == 0 {
                check_canceled(canceled)?;
            }
            let swept = &sweeps[source as usize].sweep;
            let tilting = swept.is_tilting();
            let (_, _, spindle) = footprints[source as usize];
            let [columns, rows] = &ray_ranges[source as usize];
            let columns = a0.max(columns.start)..a1.min(columns.end);
            let rows = b0.max(rows.start)..b1.min(rows.end);
            if columns.is_empty() || rows.is_empty() {
                continue;
            }
            let caps = Range::new(swept.min[axis], swept.max[axis]);
            let mut axial = if spindle == Some(axis) {
                // An axial ray loses the complete band interval on the
                // first hit. Preserve the first sweep and skip proven
                // empty intervals on future sweeps at those exact heights.
                let key = [caps.low.to_bits(), caps.high.to_bits()];
                if axial_rows.len() >= 64 && !axial_rows.contains_key(&key) {
                    axial_rows.clear();
                }
                Some(axial_rows.entry(key).or_insert([0; TILE]))
            } else {
                None
            };
            let transverse = &transverse_rows[source as usize];
            let low_bit = columns.start - a0;
            let high_bit = columns.end - a0;
            let mut pending_columns = (1_u32 << high_bit) - (1_u32 << low_bit);
            // A missing transverse section excludes the whole row or column.
            if let Some(section) = transverse.as_ref().filter(|section| section.across == u) {
                for a in columns {
                    if section.sections[a - section.first].is_none() {
                        pending_columns &= !(1 << (a - a0));
                    }
                }
            }
            let transverse_in_rows = transverse.as_ref().filter(|section| section.across == v);
            let mut intersection = None;
            for b in rows {
                let row_section =
                    transverse_in_rows.map(|section| section.sections[b - section.first]);
                if matches!(row_section, Some(None)) {
                    continue;
                }
                let mut point = [0.0; 3];
                point[v] = coordinates[1][b];
                let mut completed = axial.as_ref().map_or(0, |rows| rows[b - b0]);
                let mut pending = pending_columns & !completed;
                while pending != 0 {
                    let bit = pending.trailing_zeros();
                    let a = a0 + bit as usize;
                    pending &= pending - 1;
                    let index = (a - a0) + (b - b0) * width;
                    // A changed ray already owns its live intervals. Keep the
                    // archived predecessor lookup lazy across later sweeps.
                    let original = || match sparse_predecessor {
                        Some(previous) => &previous[a + b * grid.dims[u]],
                        None => &rays[index],
                    };
                    let mut ray = changed.get_mut(index);
                    let material = ray
                        .as_deref()
                        .and_then(Option::as_ref)
                        .map_or_else(|| original().material, |ray| ray.material);
                    let Some(limits) = material.and_then(|range| range.intersect(caps)) else {
                        completed |= 1 << bit;
                        continue;
                    };
                    let removed = match transverse {
                        Some(section) => row_section
                            .unwrap_or_else(|| section.sections[a - section.first])
                            .and_then(|range| range.intersect(limits)),
                        None => {
                            point[u] = coordinates[0][a];
                            let intersection =
                                intersection.get_or_insert_with(|| swept.along(axis));
                            if tilting {
                                check_canceled(canceled)?;
                                intersection.ranges(point, limits, &mut tilted_runs, |range| {
                                    ray.as_deref().and_then(Option::as_ref).map_or_else(
                                        || original().has_material(range),
                                        |ray| ray.has_material(range),
                                    )
                                });
                                None
                            } else if let Some(slots) = &mut direct
                                && let Some(spindle) = spindle
                                && spindle != axis
                                && swept.inside_transverse_band(point, spindle)
                            {
                                let slot = &mut slots[if spindle == u { b - b0 } else { a - a0 }];
                                let key = (source, limits.low.to_bits(), limits.high.to_bits());
                                if let Some((prior, hit)) = *slot
                                    && prior == key
                                {
                                    hit
                                } else {
                                    let hit = intersection.at(point, limits);
                                    *slot = Some((key, hit));
                                    hit
                                }
                            } else {
                                intersection.at(point, limits)
                            }
                        }
                    };
                    let removed = if tilting {
                        tilted_runs.as_slice()
                    } else {
                        removed.as_slice()
                    };
                    for &removed in removed {
                        if !ray.as_deref().and_then(Option::as_ref).map_or_else(
                            || original().has_material(removed),
                            |ray| ray.has_material(removed),
                        ) {
                            continue;
                        }
                        let source = source + source_offset;
                        if single {
                            let ray =
                                intern(original().after_single_removal(removed, source, compact));
                            changed_rays.push((a + b * grid.dims[u], ray));
                            break;
                        }
                        let updated = ray
                            .as_deref_mut()
                            .expect("general sweep ray")
                            .get_or_insert_with(|| {
                                // Keep the archived allocation charged while a
                                // changed ray is being rebuilt.
                                if track_intervals {
                                    tile_intervals += original().intervals.len();
                                }
                                RaySweep::from_ray(original())
                            });
                        if track_intervals {
                            let before = updated.removed.len() + updated.live.len();
                            updated.remove(removed, source);
                            tile_intervals += updated.removed.len() + updated.live.len() - before;
                            if tile_intervals > MAX_TILE_INTERVALS {
                                return Ok(None);
                            }
                        } else {
                            updated.remove(removed, source);
                        }
                    }
                    if !removed.is_empty() {
                        completed |= 1 << bit;
                    }
                }
                if let Some(rows) = &mut axial {
                    rows[b - b0] = completed;
                }
            }
        }
        check_canceled(canceled)?;
        let mut bytes = 0;
        let mut changed = changed.into_iter().enumerate().peekable();
        while let Some((index, updated)) = changed.next() {
            if let Some(updated) = updated {
                let mut end = index + 1;
                // A run of identical pending rays gives the same interned
                // archive. Keep every index in order for volume and contact
                // accounting, even when the run crosses a tile row.
                if sparse_predecessor.is_some() && !track_intervals {
                    while changed
                        .next_if(|(_, next)| {
                            next.as_ref().is_some_and(|next| updated.same_history(next))
                        })
                        .is_some()
                    {
                        end += 1;
                    }
                }
                let ray = intern(updated.finish(compact));
                if track_intervals {
                    bytes += ray.intervals.bytes();
                }
                if sparse_predecessor.is_some() {
                    let ray_index = |i: usize| (b0 + i / width) * grid.dims[u] + a0 + i % width;
                    for i in index..end - 1 {
                        changed_rays.push((ray_index(i), ray.clone()));
                    }
                    changed_rays.push((ray_index(end - 1), ray));
                } else {
                    rays[index] = ray;
                }
            }
        }
        charge_archive(interval_budget, seeded_bytes + bytes)?;
        let rays = if sparse_predecessor.is_some() {
            TileRays::Changed(changed_rays)
        } else {
            TileRays::Dense(rays)
        };
        Ok::<_, String>(Some((rays, seeded_bytes + bytes)))
    };
    let ray_area = grid.pitch[u] * grid.pitch[v] / 3.0;
    // A replay summarizes each tile it sweeps, and keeps the named ones.
    let summarize = |tile: &mut Tile, charged: usize| {
        let Some(run) = replay else { return };
        let TileRays::Dense(rays) = &tile.rays else {
            unreachable!("a replay sweeps dense tiles")
        };
        let keep = tile.name.is_some() && run.keeps();
        let kept = Arc::new(ReplayTile::new(
            &tile.sweeps,
            rays,
            charged,
            sweeps,
            ray_area,
            keep,
        ));
        if let Some(name) = tile.name.filter(|_| keep) {
            run.swept(name.key, Arc::clone(&kept));
        }
        tile.kept = Some(kept);
    };
    let sweep_one_tile = |tile: &mut Tile| {
        if interval_budget.is_none()
            && matches!(initial, InitialStock::Continued(_))
            && tile.sweeps.is_empty()
        {
            check_canceled(canceled)?;
            // The caller retains untouched planning rays.
            return Ok(());
        }
        if let Some(kept) = &tile.kept {
            check_canceled(canceled)?;
            charge_archive(interval_budget, kept.charged())?;
            tile.rays = TileRays::Dense(kept.rays_for(&tile.sweeps));
            return Ok(());
        }
        let [[a0, b0], [a1, b1]] = [tile.begin, tile.end];
        if let Some((rays, charged)) =
            sweep_tile(tile.begin, tile.end, &tile.sweeps, tile.resume.as_ref())?
        {
            tile.rays = rays;
            summarize(tile, charged);
            return Ok(());
        }
        // A dense cut history can overflow the working tile even when its
        // final archive fits. Split only those tiles, preserving the sweep
        // bins and visiting the same rays in row order.
        let mut pending = Vec::new();
        let split = |low: usize, high: usize, pending: &mut Vec<_>| {
            if high - low <= 1 {
                return Err(format!(
                    "Stock needs more than {MAX_TILE_INTERVALS} working intervals in a {}-ray strip",
                    a1 - a0
                ));
            }
            let mid = low.midpoint(high);
            pending.push((mid, high));
            pending.push((low, mid));
            Ok(())
        };
        split(b0, b1, &mut pending)?;
        let mut charged = 0;
        while let Some((low, high)) = pending.pop() {
            if let Some((rays, bytes)) = sweep_tile([a0, low], [a1, high], &tile.sweeps, None)? {
                let (TileRays::Dense(tile_rays), TileRays::Dense(rays)) = (&mut tile.rays, rays)
                else {
                    unreachable!("a sparse tile has no archive budget")
                };
                tile_rays.extend(rays);
                charged += bytes;
            } else {
                split(low, high, &mut pending)?;
            }
        }
        summarize(tile, charged);
        Ok::<(), String>(())
    };
    // A short continuation touches only a few tiles. Spawning costs more
    // than sweeping them in place.
    if sparse_bins && tiles.len() < SPARSE_PARALLEL_TILES {
        tiles.iter_mut().try_for_each(sweep_one_tile)?;
    } else {
        tiles.par_iter_mut().try_for_each(sweep_one_tile)?;
    }
    Ok(tiles)
}

fn mesh_stock_ray(mesh: &PartMesh, axis: usize, origin: [f64; 2], pitch: [f64; 2]) -> Option<Ray> {
    let mut crossings = mesh.crossings_along(axis, origin);
    // Trim-edge cracks can leave an odd total. Try nearby rays on both
    // sides of the seam, never flipping the parity of an entire column.
    for offset in [[0.01, -0.01], [-0.01, 0.01]] {
        if crossings.len().is_multiple_of(2) {
            break;
        }
        crossings = mesh.crossings_along(
            axis,
            std::array::from_fn(|i| origin[i] + offset[i] * pitch[i]),
        );
    }
    if crossings.is_empty() || !crossings.len().is_multiple_of(2) {
        return None;
    }
    Some(Ray::from_intervals(
        crossings
            .chunks_exact(2)
            .map(|pair| Interval {
                range: Range::new(pair[0], pair[1]),
                source: UNCUT,
            })
            .collect(),
    ))
}

fn contact_time(sweep: &RecordedSweep, movement: &RecordedMove, point: Point) -> f64 {
    let fraction = sweep.sweep.first_contact(point).unwrap_or(0.5);
    movement.time_at(sweep.f0 + fraction * (sweep.f1 - sweep.f0))
}

/// What a cell holds, by the vote of the three rays through it.
#[derive(Clone, Copy)]
pub enum Material {
    Air,
    Stock,
    Removed { source: u32, point: Point },
}

impl SweptStock {
    /// What the cell `indices` holds at `point`.
    pub fn material(&self, point: Point, indices: [usize; 3]) -> Material {
        let mut removed = [(0u32, 0usize); 3];
        let mut cut_count = 0;
        let mut stock_count = 0;
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let index = indices[u] + self.grid.dims[u] * indices[v];
            match self.rays[axis][index].at(point[axis]) {
                Some(UNCUT) => {
                    stock_count += 1;
                    if stock_count == 2 {
                        return Material::Stock;
                    }
                }
                Some(source) => {
                    removed[cut_count] = (source, axis);
                    cut_count += 1;
                }
                None if axis == 1 && stock_count + cut_count == 0 => return Material::Air,
                None => {}
            }
        }
        // Air votes define the original shell. Among initially occupied rays,
        // require a majority to agree before the cell is shown as removed.
        if cut_count + stock_count < 2 {
            return Material::Air;
        }
        let threshold = 2;
        if cut_count < threshold {
            return Material::Stock;
        }
        removed[..cut_count].sort_unstable_by_key(|&(source, _)| source);
        let (source, axis) = removed[threshold - 1];
        let (u, v) = axes(axis);
        let mut witness = ray_point(self.grid, axis, indices[u], indices[v]);
        witness[axis] = point[axis];
        Material::Removed {
            source,
            point: witness,
        }
    }

    /// Material at the playhead, including the removal witness only after
    /// contact. Air inherited from a previous setup has no local owner.
    pub fn material_at(&self, point: Point, time: f64) -> Material {
        if (0..3).any(|axis| {
            !point[axis].is_finite()
                || point[axis] < self.grid.min[axis]
                || point[axis] >= self.grid.max[axis]
        }) {
            return Material::Air;
        }
        let sample = self.material(point, self.grid.coord_index(point));
        if let Material::Removed {
            source,
            point: witness,
        } = sample
        {
            let record = &self.sweeps[source as usize];
            if time < contact_time(record, &self.moves[record.motion], witness) {
                return Material::Stock;
            }
        }
        sample
    }

    /// Playback occupancy using the projected dexel witness. For a probe
    /// on a moving cutting surface use [Self::engagement_index] instead.
    pub fn contains(&self, point: Point, time: f64) -> bool {
        matches!(self.material_at(point, time), Material::Stock)
    }

    /// Whether the two horizontal dexel slices through a native voxel
    /// centre support its full X and Y widths. An occupied point without
    /// this support is insufficient evidence for a full-width voxel.
    pub fn supports_axial_voxel_footprint(&self, point: Point) -> bool {
        let grid = self.grid;
        if (0..3).any(|axis| {
            !point[axis].is_finite()
                || point[axis] < grid.min[axis]
                || point[axis] >= grid.max[axis]
        }) {
            return false;
        }
        let indices = grid.coord_index(point);
        (0..2).all(|axis| {
            let (u, v) = axes(axis);
            let ray = &self.rays[axis][indices[u] + grid.dims[u] * indices[v]];
            let half_pitch = grid.pitch[axis] * 0.5;
            ray.interval_at(point[axis]).is_some_and(|interval| {
                interval.source == UNCUT
                    && interval.range.low <= point[axis] - half_pitch + 1e-9
                    && interval.range.high >= point[axis] + half_pitch - 1e-9
            })
        })
    }

    /// The coarsest cell pitch of the stock grid: material thinner than
    /// this is below what the replay resolves.
    pub fn resolution_mm(&self) -> f64 {
        self.grid.pitch.into_iter().fold(0.0, f64::max)
    }

    /// Topmost remaining material on the nearest vertical dexel.
    pub fn top_z(&self, [x, y]: [f64; 2]) -> Option<f64> {
        if x < self.grid.min[0]
            || x >= self.grid.max[0]
            || y < self.grid.min[1]
            || y >= self.grid.max[1]
        {
            return None;
        }
        let [a, b, _] = self.grid.coord_index([x, y, 0.0]);
        self.rays[2][a + b * self.grid.dims[0]]
            .material
            .map(|range| range.high)
    }

    /// Stock volume left, from the surviving runs of all three ray grids.
    pub fn remaining_mm3(&self) -> f64 {
        self.remaining_mm3
    }

    /// How many tool-layer sweeps cut the stock: the replay's size.
    pub fn sweep_count(&self) -> usize {
        self.sweeps.len()
    }
}

/// The read-only interface the verdict is built on: the grid, the runs along
/// each ray, and the removal behind each cut run.
impl SweptStock {
    /// The cell grid the rays are laid on.
    #[inline]
    pub fn grid(&self) -> Grid {
        self.grid
    }

    /// A name for the content of tile `[a, b]` of the rays along `axis`, the
    /// rays `a * REPLAY_TILE..` across the first of [axes] and
    /// `b * REPLAY_TILE..` across the second, when a replay named it. Two
    /// replays with the same name for a tile hold the same runs there, with
    /// removals by sweeps of the same operations in the same order relative to
    /// every other named tile's.
    pub fn tile_order(&self, axis: usize, [a, b]: [usize; 2]) -> Option<[u8; 32]> {
        let (u, _) = axes(axis);
        let ntu = self.grid.dims[u].div_ceil(TILE);
        self.replay_geometry.as_ref()?.order(axis, a + b * ntu)
    }

    /// What removed the run whose source this is.
    #[inline]
    pub fn removal(&self, source: u32) -> Removal<'_> {
        let sweep = &self.sweeps[source as usize];
        Removal {
            sweep,
            motion: &self.moves[sweep.motion],
        }
    }

    /// The runs along one ray, in order.
    #[inline]
    pub fn runs(&self, axis: usize, slot: usize) -> impl Iterator<Item = Interval> + '_ {
        self.rays[axis][slot].intervals.iter()
    }

    /// The runs along one ray that end above `low`, in order.
    pub fn runs_above(
        &self,
        axis: usize,
        slot: usize,
        low: f64,
    ) -> impl Iterator<Item = Interval> + '_ {
        let intervals = &self.rays[axis][slot].intervals;
        intervals.from(intervals.partition_upper(|high| high <= low))
    }

    /// The run that holds `coordinate` on one ray.
    #[inline]
    pub fn run_at(&self, axis: usize, slot: usize, coordinate: f64) -> Option<Interval> {
        self.rays[axis][slot].interval_at(coordinate)
    }

    #[inline]
    pub fn move_count(&self) -> usize {
        self.moves.len()
    }

    /// The operation of move `index`.
    #[inline]
    pub fn move_op(&self, index: usize) -> Option<usize> {
        self.moves[index].op
    }

    /// When the last move ends. Zero without moves.
    #[inline]
    pub fn end_time(&self) -> f64 {
        self.moves.last().map_or(0.0, RecordedMove::end_time)
    }
}

/// The sweep that removed a run, and the move it belongs to.
#[derive(Clone, Copy)]
pub struct Removal<'a> {
    sweep: &'a RecordedSweep,
    motion: &'a RecordedMove,
}

impl Removal<'_> {
    /// Whether this was a contact: stock met by a part of the tool that may
    /// not cut, or on a rapid.
    #[inline]
    pub fn is_contact(self) -> bool {
        self.sweep.collision
    }

    /// Whether the tool axis turned during the move.
    #[inline]
    pub fn is_rotary(self) -> bool {
        self.sweep.rotary
    }

    /// Index of the move among the stock's moves.
    #[inline]
    pub fn move_index(self) -> usize {
        self.sweep.motion
    }

    #[inline]
    pub fn op(self) -> Option<usize> {
        self.motion.op
    }

    #[inline]
    pub fn line(self) -> usize {
        self.motion.line
    }

    #[inline]
    pub fn source(self) -> Option<MoveSource> {
        self.motion.source
    }

    /// When this sweep first reached `point`.
    #[inline]
    pub fn time_at(self, point: Point) -> f64 {
        contact_time(self.sweep, self.motion, point)
    }
}

pub type StockMesh = (Vec<[f32; 3]>, Vec<[u32; 3]>, Vec<u8>);

mod archive;
mod tiles;
use tiles::TileName;
pub use tiles::{Checkpoint, CheckpointStore, LiveSweep, ReplayNames, ReplayTile, ReplayTileStore};
mod engagement;
pub mod inspect;
mod machine;
pub mod mesh;
pub mod planning;
mod pose;
pub mod proof;
mod query;
mod replay_vec;
pub mod seed;
pub use engagement::EngagementIndex;
pub use machine::{
    CompiledPath, CompiledStore, MachineMoves, MoveClock, MoveRecord, MoveSource, SweepCompiler,
    SweepSpan,
};
pub use query::{CylinderGrid, PlaneGrid, SamplingGrid};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_window_refuses_to_seed_beyond_the_blank_or_resample_a_remount() {
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [1.; 3],
        };
        assert!(StockWindow::new(shape, [-0.01; 3], [0.5; 3], 0.1).is_err());
        assert!(StockWindow::new(shape, [0.5; 3], [1.01; 3], 0.1).is_err());
        let window = StockWindow::new(shape, [0.; 3], [0.5; 3], 0.1).unwrap();
        let stock = window
            .sweep(ReplayInput::Poses(&[], &BTreeMap::new()), &NEVER_CANCELED)
            .unwrap();
        // Below the ordinary replay's tolerance for aligned transfers.
        let tilt = [
            1., -1e-10, 0., 0., 1e-10, 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        let transfer = StockTransfer::new(&stock, tilt).unwrap();
        assert!(StockWindow::remount(transfer).is_err());
    }

    #[test]
    fn equal_live_runs_alone_do_not_certify_a_shared_archive() {
        let mut a = RaySweep::from_ray(&Ray::uncut(Some(Range::new(-2.0, 2.0))));
        a.remove(Range::new(-1.0, 0.0), 7);
        a.remove(Range::new(0.25, 1.0), 8);
        assert!(a.same_history(&a.clone()));

        let mut b = a.clone();
        b.removed[0].source = 9;
        assert!(!a.same_history(&b));
        let mut b = a.clone();
        b.removed.swap(0, 1);
        assert!(!a.same_history(&b));
        let mut b = a.clone();
        b.removed[0].range.high = -0.0;
        assert!(!a.same_history(&b));
        let mut b = a.clone();
        b.live[1].low = -0.0;
        assert!(!a.same_history(&b));
        let mut b = a.clone();
        b.material.as_mut().unwrap().high = 2.0_f64.next_up();
        assert!(!a.same_history(&b));
    }

    #[test]
    fn short_archive_tails_preserve_stable_order_and_endpoint_bits() {
        let key = |i: &Interval| (i.range.low.to_bits(), i.range.high.to_bits(), i.source);
        for prefix in [20, 31, 32, 128] {
            for tail in 0..=10 {
                let mut entries: Vec<_> = (0..prefix)
                    .map(|i| Interval {
                        range: Range::new(f64::from(i), f64::from(i + 1)),
                        source: i,
                    })
                    .collect();
                // Transferred placeholders tie on both endpoints. Include
                // insertions at the start, at the end and within the run.
                for i in 0..tail {
                    let endpoint = [-0.0, 0.0, 7.0, 150.0][i % 4];
                    entries.push(Interval {
                        range: Range::new(endpoint, endpoint),
                        source: 200 + i as u32,
                    });
                }
                let mut reference = entries.clone();
                reference.sort_by(compare_intervals);
                order_intervals(&mut entries);
                assert!(entries.iter().map(key).eq(reference.iter().map(key)));
            }
        }
    }

    #[test]
    fn continued_long_history_matches_single_splits_at_snapped_edges() {
        let mut ray = Ray::uncut(Some(Range::new(0.0, 100.0)));
        for source in 0..80 {
            // Each fresh cut belongs before the entire removed history.
            let edge = 99.0 - f64::from(source);
            let cut = Range::new(edge, edge + 1.0 - RAY_SNAP_MM / 2.0);
            let reference = ray.general_single_removal(cut, source, true);
            let mut continued = RaySweep::from_ray(&ray);
            continued.remove(cut, source);
            ray = continued.finish(true);
            assert_eq!(ray, reference);
            assert_eq!(ray.bytes(), reference.bytes());
            assert_eq!(ray.at(edge + 1.0), Some(source));
        }
    }

    #[test]
    fn segmented_ray_keeps_first_removal_sources_and_left_boundary_ownership() {
        let mut first = RaySweep::from_ray(&Ray::uncut(Some(Range::new(-2.0, 2.0))));
        first.remove(Range::new(-0.5, 0.5), 7);
        let mut continued = RaySweep::from_ray(&first.finish(false));
        continued.remove(Range::new(-1.0, 1.0), 11);
        let ray = continued.finish(true);
        let intervals: Vec<_> = ray
            .intervals
            .iter()
            .map(|interval| (interval.range.low, interval.range.high, interval.source))
            .collect();
        assert_eq!(
            intervals,
            [
                (-2.0, -1.0, UNCUT),
                (-1.0, -0.5, 11),
                (-0.5, 0.5, 7),
                (0.5, 1.0, 11),
                (1.0, 2.0, UNCUT),
            ]
        );
        assert_eq!(ray.at(-0.5), Some(11));
        assert_eq!(ray.at(0.5), Some(7));
        assert_eq!(ray.at(0.5_f64.next_up()), Some(11));
        assert_eq!(ray.at(2.0_f64.next_up()), None);
    }

    #[test]
    fn snapped_ray_edges_keep_the_original_clipping_cache() {
        let mut sweep = RaySweep::from_ray(&Ray::uncut(Some(Range::new(0.0, 1.0))));
        sweep.remove(Range::new(5e-10, 0.5), 7);
        let ray = sweep.finish(false);
        assert_eq!(ray.material.unwrap().low, 0.0);
        assert_eq!(ray.at(0.0), Some(7));
        assert_eq!(ray.at(0.5), Some(7));

        let mut continued = RaySweep::from_ray(&ray);
        continued.remove(Range::new(-0.1, 0.75), 11);
        continued.remove(Range::new(0.8, 1.0 - 5e-10), 13);
        let ray = continued.finish(false);
        let material = ray.material.unwrap();
        assert_eq!((material.low, material.high), (0.75, 1.0));
        assert_eq!(ray.at(0.75), Some(11));
        assert_eq!(ray.at(0.8), Some(UNCUT));
        assert_eq!(ray.at(1.0), Some(13));
    }

    #[test]
    fn contiguous_single_removal_matches_the_general_path() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut fast = 0;
        for trial in 0..200 {
            // One to three live segments, some with adjacent cut history.
            let segments = 1 + trial % 3;
            let mut intervals = Vec::new();
            let mut at = 0.0;
            for segment in 0..segments {
                if segment > 0 || trial % 2 == 0 {
                    let high = at + 1.0 + next() * 4.0;
                    intervals.push(Interval {
                        range: Range::new(at, high),
                        source: 7,
                    });
                    at = high;
                }
                let high = at + 5.0 + next() * 20.0;
                intervals.push(Interval {
                    range: Range::new(at, high),
                    source: UNCUT,
                });
                at = high;
            }
            let live = intervals.iter().filter(|i| i.source == UNCUT).count();
            let material = Some(Range::new(0.0, at));
            let mut ray = Ray::new(
                Archive::new(intervals.clone(), true),
                material,
                LiveCheck::new(&intervals, live, false),
            );
            for step in 0..60_u32 {
                let ends: Vec<f64> = ray.intervals.iter().map(|i| i.range.high).collect();
                let mut pick = || match (next() * 4.0) as u32 {
                    // Land exactly on, or within snapping distance of, a boundary.
                    0 => ends[(next() * ends.len() as f64) as usize],
                    1 => ends[(next() * ends.len() as f64) as usize] + (next() - 0.5) * 4e-9,
                    _ => next() * at,
                };
                let (a, b) = (pick(), pick());
                let range = Range::new(a.min(b), a.max(b) + next() * 3.0);
                if !ray.has_material(range) {
                    continue;
                }
                let general = ray.general_single_removal(range, step, true);
                if let Some(candidate) = ray.contiguous_single_removal(range, step) {
                    fast += 1;
                    assert_eq!(candidate, general, "trial {trial} step {step}");
                    assert_eq!(candidate.live_check, general.live_check);
                    assert_eq!(
                        candidate
                            .material
                            .map(|m| (m.low.to_bits(), m.high.to_bits())),
                        general
                            .material
                            .map(|m| (m.low.to_bits(), m.high.to_bits())),
                    );
                }
                ray = general;
            }
        }
        assert!(fast > 1000, "{fast} fast removals");
    }

    #[test]
    fn sparse_live_slots_match_archive_search_at_cuts_and_gaps() {
        for compact in [false, true] {
            for live_count in [1, 2, 3, 4] {
                let intervals: Vec<_> = (0..8)
                    .map(|index| Interval {
                        range: Range::new(f64::from(index), f64::from(index + 1)),
                        source: if index % 2 == 0 && index / 2 < live_count {
                            UNCUT
                        } else {
                            index
                        },
                    })
                    .collect();
                let bounds = Some(Range::new(0.0, 8.0));
                let live_check = LiveCheck::new(&intervals, live_count as usize, false);
                let cached = Ray::new(Archive::new(intervals.clone(), compact), bounds, live_check);
                let reference =
                    Ray::new(Archive::new(intervals, compact), bounds, LiveCheck::Search);
                for low in 0..16 {
                    for high in low + 1..=16 {
                        let query = Range::new(f64::from(low) * 0.5, f64::from(high) * 0.5);
                        assert_eq!(cached.has_material(query), reference.has_material(query));
                    }
                }
            }
        }
    }
}
