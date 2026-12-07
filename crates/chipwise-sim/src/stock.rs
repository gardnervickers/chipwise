//! Material in the stationary part frame, represented by three Cartesian
//! dexel grids. Each ray keeps its entire original interval partitioned by
//! removal sweep so the final result and playback share the same stock.

use crate::{
    motion::{JointMove, MoveSource},
    part::{PartMesh, SurfaceHit},
    sweep::{Range, Sweep},
    tool::{Component, Layer, Radius, Tool},
};
use archive::Archive;
use chipwise_kinematics::{Kinematics, Point, Pose, Transform, add, dot, norm, scale, sub};
use classes::Classes;
use metrics::Samples;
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
/// Sparse continuations with at least this many active tiles sweep them in parallel.
const SPARSE_PARALLEL_TILES: usize = 4;
static NEVER_CANCELED: AtomicBool = AtomicBool::new(false);

fn profile_phase(label: &str, started: std::time::Instant) {
    if std::env::var_os("CHIPWISE_PREVIEW_PROFILE").is_some_and(|value| value == "1") {
        eprintln!(
            "preview {label}: {:.3} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn check_canceled(canceled: &AtomicBool) -> Result<(), String> {
    if canceled.load(Ordering::Relaxed) {
        Err("Stock simulation canceled".into())
    } else {
        Ok(())
    }
}
const MAX_VOXELS: usize = 64_000_000;
const DENSE_CLASS_LIMIT: usize = 8_000_000;
const MAX_ARCHIVE_BYTES: u64 = 12 * 1024 * 1024 * 1024;
const MAX_TILE_INTERVALS: usize = 4_000_000;
const MAX_PART_CROSSINGS: usize = 32_000_000;
const MAX_SWEEPS: usize = 2_000_000;
const UNCUT: u32 = u32::MAX;
const AIR: u8 = 0;
const LEFTOVER: u8 = 1;
const STOCK: u8 = 2;
const GOUGE: u8 = 3;
const COLLISION: u8 = 4;
const COLLISION_GOUGE: u8 = 5;
/// Playback volumes only: a voxel whose centre misses stock it holds.
const THIN: u8 = 6;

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
    fn from_shape_and_transfer(shape: StockShape, transfer: Option<StockTransfer<'a>>) -> Self {
        transfer.map_or(Self::Shape(shape), Self::Transferred)
    }
}

impl StockShape {
    fn bounds(self) -> Result<(Point, Point), String> {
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

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub remaining_mm3: f64,
    pub leftover_max_mm: f64,
    pub gouge_max_mm: f64,
    /// Part penetration at samples suppressed by operation authorization.
    pub authorized_gouge_max_mm: f64,
    pub collisions: usize,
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
    pub component: Component,
    pub location: Point,
    pub volume_mm3: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionKind {
    Leftover,
    Gouge,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    pub kind: RegionKind,
    pub min: Point,
    pub max: Point,
    pub location: Point,
    pub max_mm: f64,
    pub volume_mm3: f64,
    pub t: f64,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<MoveSource>,
    pub op: Option<usize>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSpec {
    pub dims: [usize; 3],
    pub min: Point,
    pub max: Point,
    pub time_scale: f64,
}

pub struct Volume {
    pub spec: VolumeSpec,
    pub bytes: Vec<u8>,
}

/// Distance to the closed removal volumes authorized for one operation.
///
/// The first argument is the operation index on the replay move. The second
/// is a point in the replay's stock frame. This query affects gouge
/// classification for cutting sweeps only and must be deterministic.
#[derive(Clone)]
pub struct RemovalAuthorization(Arc<dyn Fn(usize, Point) -> f64 + Send + Sync>);

impl RemovalAuthorization {
    /// Supply zero for a permitted point, its distance to permitted removal
    /// if known, or positive infinity if there is no local permission.
    pub fn distance(query: impl Fn(usize, Point) -> f64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(query))
    }

    /// Use an exact membership predicate when a distance query is unavailable.
    pub fn membership(query: impl Fn(usize, Point) -> bool + Send + Sync + 'static) -> Self {
        Self::distance(move |op, point| if query(op, point) { 0.0 } else { f64::INFINITY })
    }

    /// Query the distance at a replay point for the specified operation.
    pub fn at(&self, operation: usize, point: Point) -> f64 {
        let distance = (self.0)(operation, point);
        if distance.is_nan() {
            f64::INFINITY
        } else {
            distance.max(0.0)
        }
    }
}

impl<F> From<Arc<F>> for RemovalAuthorization
where
    F: Fn(usize, Point) -> bool + Send + Sync + 'static + ?Sized,
{
    fn from(predicate: Arc<F>) -> Self {
        Self::membership(move |op, point| predicate(op, point))
    }
}

pub struct Simulation {
    pub summary: Summary,
    pub collisions: Vec<Collision>,
    pub regions: Vec<Region>,
    grid: Grid,
    rays: [ReplayVec<Ray>; 3],
    sweeps: ReplayVec<RecordedSweep>,
    moves: ReplayVec<RecordedMove>,
    classes: Classes,
    part_columns: Vec<Vec<f64>>,
    final_deviation: Samples,
    /// Gouges measured along the dexel rays, independently of cell centres.
    surface_gouges: Vec<surface_gouge::SurfaceGouge>,
    part: Option<PartMesh>,
    finish_tolerance: f64,
    removal: Option<RemovalAuthorization>,
}

#[derive(Clone, Copy)]
struct RecordedMove {
    op: Option<usize>,
    line: usize,
    source: Option<MoveSource>,
    timing: RecordedTiming,
}

#[derive(Clone, Copy)]
enum RecordedTiming {
    Joint(JointMove),
    Linear { start: f64, end: f64 },
}

impl RecordedMove {
    fn time_at(&self, fraction: f64) -> f64 {
        match self.timing {
            RecordedTiming::Joint(movement) => movement.time_at(fraction),
            RecordedTiming::Linear { start, end } => start + (end - start) * fraction,
        }
    }

    fn end_time(&self) -> f64 {
        self.time_at(1.0)
    }
}

enum ReplayInput<'a> {
    Joints(&'a dyn Kinematics, &'a [JointMove], &'a [Tool]),
    Poses(&'a [PoseMove], &'a BTreeMap<u32, Tool>),
}

/// A move between two part-frame tool poses, without any controller state.
/// Tip interpolation is linear and the tool axis follows the shortest arc.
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

/// Final stock from a previous setup, remounted by a rigid axis permutation.
pub struct StockTransfer<'a> {
    previous: &'a Simulation,
    /// For each new axis, the corresponding previous axis and its sign.
    axes: [(usize, f64); 3],
    shift: Point,
}

impl<'a> StockTransfer<'a> {
    pub fn new(previous: &'a Simulation, new_to_previous: Transform) -> Option<Self> {
        if new_to_previous.iter().any(|value| !value.is_finite())
            || new_to_previous[12..] != [0.0, 0.0, 0.0, 1.0]
        {
            return None;
        }
        let mut axes = [(0, 0.0); 3];
        let mut used = [false; 3];
        for (new, axis) in axes.iter_mut().enumerate() {
            let mut selected = None;
            for old in 0..3 {
                let value = new_to_previous[old * 4 + new];
                if (value.abs() - 1.0).abs() < 1e-9 && selected.is_none() && !used[old] {
                    selected = Some((old, value.signum()));
                } else if value.abs() > 1e-9 {
                    return None;
                }
            }
            *axis = selected?;
            used[axis.0] = true;
        }
        Some(Self {
            previous,
            axes,
            shift: [new_to_previous[3], new_to_previous[7], new_to_previous[11]],
        })
    }

    fn bounds(&self) -> (Point, Point) {
        let old = self.previous.grid;
        self.remount_bounds(old.min, old.max)
    }

    /// Bounds of the surviving material expressed in the new setup's frame.
    /// The envelope comes from the live intervals of the three dexel grids.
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
        let map = |new: usize| {
            let (axis, sign) = self.axes[new];
            let a = (min[axis] - self.shift[axis]) * sign;
            let b = (max[axis] - self.shift[axis]) * sign;
            [a.min(b), a.max(b)]
        };
        (
            std::array::from_fn(|i| map(i)[0]),
            std::array::from_fn(|i| map(i)[1]),
        )
    }

    fn ray(&self, direction: usize, origin: Point) -> Ray {
        let old = self.previous.grid;
        let (old_axis, sign) = self.axes[direction];
        let (u, v) = axes(old_axis);
        let mut position = self.shift;
        for (new, (axis, sign)) in self.axes.into_iter().enumerate() {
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
struct Grid {
    min: Point,
    max: Point,
    dims: [usize; 3],
    pitch: Point,
}

impl Grid {
    fn new(min: Point, max: Point, pitch: f64) -> Result<Self, String> {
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
        let dims =
            std::array::from_fn(|i| (((max[i] - min[i]) / pitch - 1e-9).ceil() as usize).max(1));
        if dims.iter().any(|&n| n > 2048) {
            return Err(format!(
                "Stock needs a {}×{}×{} grid at {pitch:.6} mm, exceeding the 2048 cells per axis budget",
                dims[0], dims[1], dims[2]
            ));
        }
        Self::with_dims(min, max, dims)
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

    fn count(&self) -> usize {
        self.dims.iter().product()
    }

    fn point(&self, index: [usize; 3]) -> Point {
        std::array::from_fn(|i| self.coordinate(i, index[i]))
    }

    fn coordinate(&self, axis: usize, index: usize) -> f64 {
        self.min[axis] + (index as f64 + 0.5) * self.pitch[axis]
    }

    fn coord_index(&self, point: Point) -> [usize; 3] {
        std::array::from_fn(|i| {
            (((point[i] - self.min[i]) / self.pitch[i]) as usize).min(self.dims[i] - 1)
        })
    }

    fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        x + self.dims[0] * (y + self.dims[1] * z)
    }

    fn xyz(&self, index: usize) -> [usize; 3] {
        let [nx, ny, _] = self.dims;
        [index % nx, (index / nx) % ny, index / (nx * ny)]
    }
}

#[derive(Clone, Copy, Debug)]
struct Interval {
    range: Range,
    source: u32,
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
struct RaySweep {
    live: Vec<Range>,
    removed: Vec<Interval>,
    material: Option<Range>,
}

impl RaySweep {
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
        self.removed.sort_by(compare_intervals);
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

#[derive(Debug)]
struct Tile {
    begin: [usize; 2],
    end: [usize; 2],
    rays: TileRays,
    sweeps: Vec<u32>,
}

#[derive(Debug)]
enum TileRays {
    Dense(Vec<Ray>),
    Changed(Vec<(usize, Ray)>),
}

fn axes(axis: usize) -> (usize, usize) {
    ((axis + 1) % 3, (axis + 2) % 3)
}

fn ray_point(grid: Grid, axis: usize, a: usize, b: usize) -> Point {
    let (u, v) = axes(axis);
    let mut point = [0.0; 3];
    point[u] = grid.coordinate(u, a);
    point[v] = grid.coordinate(v, b);
    point
}

/// Sweep timed joint moves. Each move's tool index addresses `tools`.
pub fn simulate(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
) -> Result<Simulation, String> {
    simulate_with_transfer(machine, moves, shape, tools, part, settings, None)
}

/// Simulate with optional material inherited from the previous setup. The
/// new stock bounds follow the remount so outer excess can survive a flip.
pub fn simulate_with_transfer(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
) -> Result<Simulation, String> {
    simulate_with_transfer_until(
        machine,
        moves,
        shape,
        tools,
        part,
        settings,
        transfer,
        &NEVER_CANCELED,
    )
}

/// As [simulate_with_transfer], stopping cooperatively when `canceled` is set.
#[allow(clippy::too_many_arguments)]
pub fn simulate_with_transfer_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    canceled: &AtomicBool,
) -> Result<Simulation, String> {
    simulate_with_transfer_and_removal_until(
        machine, moves, shape, tools, part, settings, transfer, None, canceled,
    )
}

/// Sweep timed joints, with optional setup transfer and authorized removal.
#[allow(clippy::too_many_arguments)]
pub fn simulate_with_transfer_and_removal_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Simulation, String> {
    simulate_from_with_removal_until(
        machine,
        moves,
        StockSource::from_shape_and_transfer(shape, transfer),
        tools,
        part,
        settings,
        removal,
        canceled,
    )
}

/// Sweep joint moves from an analytic blank, closed mesh, or snapshot.
pub fn simulate_from(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
) -> Result<Simulation, String> {
    simulate_from_until(
        machine,
        moves,
        stock,
        tools,
        part,
        settings,
        &NEVER_CANCELED,
    )
}

/// As [simulate_from], stopping cooperatively when `canceled` is set.
pub fn simulate_from_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    canceled: &AtomicBool,
) -> Result<Simulation, String> {
    simulate_from_with_removal_until(machine, moves, stock, tools, part, settings, None, canceled)
}

/// As [simulate_from_until], with optional operation-scoped removal authorization.
#[allow(clippy::too_many_arguments)]
pub fn simulate_from_with_removal_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Simulation, String> {
    simulate_input(
        ReplayInput::Joints(machine, moves, tools),
        stock,
        part,
        settings,
        removal,
        canceled,
    )
}

/// Sweep explicitly timed part-frame tool poses into an initial stock shape.
/// A move may have a time gap from its predecessor to represent a dwell or
/// tool change. Supply intermediate poses for rotation beyond a half turn.
pub fn simulate_poses(
    moves: &[PoseMove],
    shape: StockShape,
    tools: &BTreeMap<u32, Tool>,
    part: Option<&PartMesh>,
    settings: Settings,
) -> Result<Simulation, String> {
    simulate_poses_with_transfer(moves, shape, tools, part, settings, None)
}

/// Sweep poses into final stock from a previous simulation, when supplied.
pub fn simulate_poses_with_transfer(
    moves: &[PoseMove],
    shape: StockShape,
    tools: &BTreeMap<u32, Tool>,
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
) -> Result<Simulation, String> {
    simulate_poses_with_transfer_and_removal(moves, shape, tools, part, settings, transfer, None)
}

/// Sweep timed part-frame poses and classify gouge using the source operation's
/// authorized removal volumes.
pub fn simulate_poses_with_transfer_and_removal(
    moves: &[PoseMove],
    shape: StockShape,
    tools: &BTreeMap<u32, Tool>,
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
) -> Result<Simulation, String> {
    simulate_poses_from_with_removal(
        moves,
        StockSource::from_shape_and_transfer(shape, transfer),
        tools,
        part,
        settings,
        removal,
    )
}

/// Sweep part-frame poses from an analytic blank, closed mesh, or snapshot.
pub fn simulate_poses_from(
    moves: &[PoseMove],
    stock: StockSource<'_>,
    tools: &BTreeMap<u32, Tool>,
    part: Option<&PartMesh>,
    settings: Settings,
) -> Result<Simulation, String> {
    simulate_poses_from_with_removal(moves, stock, tools, part, settings, None)
}

/// As [simulate_poses_from], with optional operation-scoped removal authorization.
pub fn simulate_poses_from_with_removal(
    moves: &[PoseMove],
    stock: StockSource<'_>,
    tools: &BTreeMap<u32, Tool>,
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
) -> Result<Simulation, String> {
    simulate_input(
        ReplayInput::Poses(moves, tools),
        stock,
        part,
        settings,
        removal,
        &NEVER_CANCELED,
    )
}

fn simulate_input(
    input: ReplayInput<'_>,
    stock: StockSource<'_>,
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Simulation, String> {
    check_canceled(canceled)?;
    let (min, max) = match &stock {
        StockSource::Shape(shape) => shape.bounds()?,
        StockSource::Mesh(mesh) => mesh.bounds(),
        StockSource::Transferred(transfer) => transfer.bounds(),
    };
    let longest = (0..3).map(|i| max[i] - min[i]).reduce(f64::max).unwrap();
    let spacing = settings
        .spacing
        .unwrap_or_else(|| 0.2f64.max(longest / 256.0));
    if !settings.finish_tolerance.is_finite() || settings.finish_tolerance < 0.0 {
        return Err("Finish tolerance must be finite and nonnegative".into());
    }
    let grid = match (&stock, settings.spacing) {
        (StockSource::Transferred(transfer), None) => {
            let dims = transfer
                .axes
                .map(|(axis, _)| transfer.previous.grid.dims[axis]);
            Grid::with_dims(min, max, dims)?
        }
        _ => Grid::with_pitch(min, max, spacing)?,
    };
    let (sweeps, moves) = match input {
        ReplayInput::Joints(machine, moves, tools) => {
            let layers = tools
                .iter()
                .map(Tool::layers)
                .collect::<Result<Vec<_>, _>>()?;
            let sweeps = compile_sweeps(machine, moves, &layers, grid, canceled)?;
            let moves = moves
                .iter()
                .map(|&movement| RecordedMove {
                    op: movement.op,
                    line: movement.line,
                    source: movement.source,
                    timing: RecordedTiming::Joint(movement),
                })
                .collect::<Vec<_>>();
            (sweeps, moves)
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
                    timing: RecordedTiming::Linear {
                        start: movement.t0,
                        end: movement.t1,
                    },
                })
                .collect::<Vec<_>>();
            (sweeps, moves)
        }
    };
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
    let intervals = AtomicUsize::new(0);
    let sweep_started = std::time::Instant::now();
    for axis in 0..3 {
        let (u, v) = axes(axis);
        let limits = Range::new(min[axis], max[axis]);
        let grid_rays = sweep_grid(
            grid,
            axis,
            limits,
            initial,
            &sweeps,
            0,
            Some(&intervals),
            canceled,
        )?;
        let ray_area = grid.pitch[u] * grid.pitch[v] / 3.0;
        for (index, ray) in grid_rays.iter().enumerate() {
            if index % 1024 == 0 {
                check_canceled(canceled)?;
            }
            for interval in ray.intervals.iter() {
                let volume = (interval.range.high - interval.range.low) * ray_area;
                if interval.source == UNCUT {
                    remaining_mm3 += volume;
                    continue;
                }
                let record = &sweeps[interval.source as usize];
                if !record.collision {
                    continue;
                }
                let m = &moves[record.motion];
                let mut origin = ray_point(grid, axis, index % grid.dims[u], index / grid.dims[u]);
                origin[axis] = (interval.range.low + interval.range.high) * 0.5;
                let time = contact_time(record, m, origin);
                let collision = collisions
                    .entry((record.motion, record.component))
                    .or_insert(Collision {
                        t: time,
                        line: m.line,
                        source: m.source,
                        op: m.op,
                        rotary: record.rotary,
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
        }
        rays[axis] = grid_rays;
    }
    profile_phase("replay sweep grids", sweep_started);
    let collisions: Vec<_> = collisions.into_values().collect();
    let mut result = Simulation {
        summary: Summary {
            remaining_mm3,
            collisions: collisions.len(),
            ..Summary::default()
        },
        collisions,
        regions: Vec::new(),
        grid,
        rays: rays.map(ReplayVec::from),
        sweeps: sweeps.into(),
        moves: moves.into(),
        classes: Classes::Unclassified,
        part_columns: Vec::new(),
        final_deviation: Samples::default(),
        surface_gouges: Vec::new(),
        part: part.cloned(),
        finish_tolerance: settings.finish_tolerance,
        removal,
    };
    result.classify(part, settings.finish_tolerance, canceled)?;
    if let Some(part) = part {
        result.find_surface_gouges(part, settings.finish_tolerance, canceled)?;
    }
    Ok(result)
}

fn compile_sweeps(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Vec<Layer>],
    grid: Grid,
    canceled: &AtomicBool,
) -> Result<Vec<RecordedSweep>, String> {
    let mut sweeps = Vec::new();
    let spacing = grid.pitch.into_iter().reduce(f64::min).unwrap();
    for (index, movement) in moves.iter().enumerate() {
        check_canceled(canceled)?;
        let rapid = movement.is_non_cutting();
        let Some(tool) = movement.tool else {
            if rapid {
                continue;
            }
            return Err(format!(
                "Feed move has no active tool on line {}",
                movement.line
            ));
        };
        let Some(layers) = tools.get(tool) else {
            return Err(format!(
                "No simulation geometry at tool index {tool} on line {}",
                movement.line
            ));
        };
        let meta = SweepMeta {
            motion: index,
            rapid,
            rotary: movement.has_rotary_motion(),
            line: movement.line,
        };
        let mut append =
            |f0, f1, from, to| append_span(&mut sweeps, layers, grid, meta, [f0, f1], from, to);
        if movement.is_constant_axis_linear() {
            append(
                0.0,
                1.0,
                movement.pose(machine, 0.0),
                movement.pose(machine, 1.0),
            )?;
        } else {
            let reach = layers
                .iter()
                .map(|layer| layer.high + layer.max_radius)
                .reduce(f64::max)
                .unwrap_or(0.0);
            let samples = movement
                .samples_with_extent_until(machine, spacing, reach, canceled)
                .map_err(|error| error.to_string())?;
            for pair in samples.windows(2) {
                check_canceled(canceled)?;
                append(pair[0].f, pair[1].f, pair[0].pose, pair[1].pose)?;
            }
        }
    }
    Ok(sweeps)
}

#[derive(Clone, Copy)]
struct SweepMeta {
    motion: usize,
    line: usize,
    rapid: bool,
    rotary: bool,
}

fn append_span(
    sweeps: &mut Vec<RecordedSweep>,
    layers: &[Layer],
    grid: Grid,
    meta: SweepMeta,
    [f0, f1]: [f64; 2],
    from: Pose,
    to: Pose,
) -> Result<(), String> {
    let orientation = add(from.axis, to.axis);
    let length = norm(orientation);
    let translation = sub(to.tip, from.tip);
    if !length.is_finite()
        || length <= 0.0
        || !from.tip.into_iter().chain(to.tip).all(f64::is_finite)
        || !translation.into_iter().all(f64::is_finite)
    {
        return Err(format!("Invalid tool pose on line {}", meta.line));
    }
    let axis = scale(orientation, length.recip());
    // A point crosses disjoint axial slabs in translation order. On an upward
    // move the holder can reach stock before the cutter reaches the same point.
    let upward = dot(translation, axis) > 0.0;
    for i in 0..layers.len() {
        let layer = layers[if upward { layers.len() - 1 - i } else { i }];
        let sweep = Sweep::new(from, to, axis, layer);
        if (0..3).any(|i| sweep.min[i] > grid.max[i] || sweep.max[i] < grid.min[i]) {
            continue;
        }
        if sweeps.len() == MAX_SWEEPS {
            return Err("Program exceeds the simulator sweep budget".into());
        }
        sweeps.push(RecordedSweep {
            sweep,
            motion: meta.motion,
            f0,
            f1,
            component: layer.component,
            rotary: meta.rotary,
            collision: meta.rapid || layer.component != Component::Cutter,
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
        false,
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
    sparse_bins: bool,
) -> Result<Vec<Tile>, String> {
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
        }
    };
    let mut tiles: Vec<_> = if sparse_bins {
        Vec::new()
    } else {
        (0..ntu * ntv).map(tile_at).collect()
    };
    let mut active_tiles = BTreeMap::new();
    let footprints: Vec<_> = sweeps
        .iter()
        .map(|record| {
            let swept = record.sweep;
            (
                grid.coord_index(swept.min),
                grid.coord_index(swept.max),
                swept.planar_axis(),
            )
        })
        .collect();
    // The transverse ray intersection is identical for every spindle
    // coordinate within a horizontal cylindrical band. Cache each radial
    // row once across all tiles, using the original intersection solver.
    const MAX_CACHED_ROWS: usize = 4_000_000;
    let mut row_budget = MAX_CACHED_ROWS;
    let mut rows_to_prepare = Vec::with_capacity(sweeps.len());
    for &(min, max, spindle) in &footprints {
        let rows = spindle
            .filter(|&spindle| spindle != axis)
            .and_then(|spindle| {
                let across = if spindle == v { u } else { v };
                let count = max[across] - min[across] + 1;
                // The cache is only useful when a band spans multiple axial tiles.
                if count > row_budget || max[spindle] - min[spindle] < TILE {
                    return None;
                }
                row_budget -= count;
                Some((spindle, across, min[across]..=max[across]))
            });
        rows_to_prepare.push(rows);
    }
    let transverse_rows: Vec<_> = sweeps
        .par_iter()
        .zip(rows_to_prepare)
        .map(|(record, rows)| {
            let Some((spindle, across, rows)) = rows else {
                return Ok(None);
            };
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
        let broad = [u, v].map(|axis| min[axis] / TILE..max[axis] / TILE + 1);
        references += broad[0].len() * broad[1].len();
        if references > 64_000_000 {
            return Err(
                "Program needs more than 64000000 sweep references in one dexel axis".into(),
            );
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
    let empty = Ray::default();
    let track_intervals = interval_budget.is_some();
    // Planning retains many snapshots and their interval history. Use the
    // same lossless archive representation as dense independent replays.
    let compact = !track_intervals || grid.count() > DENSE_CLASS_LIMIT;
    let sweep_tile = |[a0, b0]: [usize; 2], [a1, b1]: [usize; 2], sources: &[u32]| {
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
            return Ok(Some(TileRays::Dense(rays)));
        }
        // Most sweeps only reach a subset of the binned rays. Keep the
        // original archived intervals until a ray actually loses material.
        let single = sparse_predecessor.is_some() && sources.len() == 1;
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
        let mut axial_rows = BTreeMap::<[u64; 2], [u32; TILE]>::new();
        let mut tile_intervals = 0;
        for (i, &source) in sources.iter().enumerate() {
            if i % 32 == 0 {
                check_canceled(canceled)?;
            }
            let swept = &sweeps[source as usize].sweep;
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
                    let original = match sparse_predecessor {
                        Some(previous) => &previous[a + b * grid.dims[u]],
                        None => &rays[index],
                    };
                    let ray = changed.get_mut(index);
                    let material = ray
                        .as_deref()
                        .and_then(Option::as_ref)
                        .map_or(original.material, |ray| ray.material);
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
                            intersection
                                .get_or_insert_with(|| swept.along(axis))
                                .at(point, limits)
                        }
                    };
                    if let Some(removed) = removed
                        && ray.as_deref().and_then(Option::as_ref).map_or_else(
                            || original.has_material(removed),
                            |ray| ray.has_material(removed),
                        )
                    {
                        let source = source + source_offset;
                        if single {
                            let ray =
                                intern(original.after_single_removal(removed, source, compact));
                            changed_rays.push((a + b * grid.dims[u], ray));
                            completed |= 1 << bit;
                            continue;
                        }
                        let updated = ray.expect("general sweep ray").get_or_insert_with(|| {
                            // Keep the archived allocation charged while a
                            // changed ray is being rebuilt.
                            if track_intervals {
                                tile_intervals += original.intervals.len();
                            }
                            RaySweep::from_ray(original)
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
                    if removed.is_some() {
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
        for (index, updated) in changed.into_iter().enumerate() {
            if let Some(updated) = updated {
                let ray = intern(updated.finish(compact));
                if track_intervals {
                    bytes += ray.intervals.bytes();
                }
                if sparse_predecessor.is_some() {
                    let ray_index = (b0 + index / width) * grid.dims[u] + a0 + index % width;
                    changed_rays.push((ray_index, ray));
                } else {
                    rays[index] = ray;
                }
            }
        }
        charge_archive(interval_budget, seeded_bytes + bytes)?;
        Ok::<_, String>(Some(if sparse_predecessor.is_some() {
            TileRays::Changed(changed_rays)
        } else {
            TileRays::Dense(rays)
        }))
    };
    if sparse_bins {
        tiles.extend(active_tiles.into_values());
    }
    let sweep_one_tile = |tile: &mut Tile| {
        if interval_budget.is_none()
            && matches!(initial, InitialStock::Continued(_))
            && tile.sweeps.is_empty()
        {
            check_canceled(canceled)?;
            // The caller retains untouched planning rays.
            return Ok(());
        }
        let [[a0, b0], [a1, b1]] = [tile.begin, tile.end];
        if let Some(rays) = sweep_tile(tile.begin, tile.end, &tile.sweeps)? {
            tile.rays = rays;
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
        while let Some((low, high)) = pending.pop() {
            if let Some(rays) = sweep_tile([a0, low], [a1, high], &tile.sweeps)? {
                let (TileRays::Dense(tile_rays), TileRays::Dense(rays)) = (&mut tile.rays, rays)
                else {
                    unreachable!("a sparse tile has no archive budget")
                };
                tile_rays.extend(rays);
            } else {
                split(low, high, &mut pending)?;
            }
        }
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

#[derive(Clone, Copy)]
enum Material {
    Air,
    Stock,
    Removed { source: u32, point: Point },
}

impl Simulation {
    fn authorized_distance(&self, sweep: &RecordedSweep, point: Point) -> f64 {
        if sweep.collision {
            return f64::INFINITY;
        }
        self.removal
            .as_ref()
            .zip(self.moves[sweep.motion].op)
            .map_or(f64::INFINITY, |(authorization, op)| {
                authorization.at(op, point)
            })
    }

    fn material(&self, point: Point, indices: [usize; 3]) -> Material {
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

    pub fn contains(&self, point: Point, time: f64) -> bool {
        if (0..3).any(|axis| {
            !point[axis].is_finite()
                || point[axis] < self.grid.min[axis]
                || point[axis] >= self.grid.max[axis]
        }) {
            return false;
        }
        match self.material(point, self.grid.coord_index(point)) {
            Material::Air => false,
            Material::Stock => true,
            Material::Removed { source, point } => {
                let record = &self.sweeps[source as usize];
                time < contact_time(record, &self.moves[record.motion], point)
            }
        }
    }

    /// Test whether any excess-stock voxel overlaps a setup-frame region.
    pub fn has_leftover(&self, min: Point, max: Point) -> bool {
        if self.part.is_none() {
            return false;
        }
        let grid = self.grid;
        if (0..3).any(|axis| {
            !min[axis].is_finite()
                || !max[axis].is_finite()
                || min[axis] > max[axis]
                || max[axis] < grid.min[axis]
                || min[axis] > grid.max[axis]
        }) {
            return false;
        }
        let lo = grid.coord_index(min);
        let hi = grid.coord_index(max);
        (lo[2]..=hi[2]).any(|z| {
            (lo[1]..=hi[1]).any(|y| {
                let start = grid.index([lo[0], y, z]);
                let end = grid.index([hi[0], y, z]);
                self.classes.has_leftover(start, end)
            })
        })
    }

    /// Exterior visibility along positive and negative setup Z. Returns
    /// None when there is no signed target or the vertical line is open.
    pub fn vertical_exposure(&self, point: Point) -> Option<[bool; 2]> {
        let part = self.part.as_ref()?;
        let index = self.grid.coord_index(point);
        if point == self.grid.point(index) && self.classes.at(self.grid.index(index)) == LEFTOVER {
            let [x, y, _] = index;
            let column = &self.part_columns[x + self.grid.dims[0] * y];
            if !column.len().is_multiple_of(2) {
                return None;
            }
            let lowest = column.first().copied().unwrap_or(f64::INFINITY);
            let highest = column.last().copied().unwrap_or(f64::NEG_INFINITY);
            return Some([point[2] >= highest, point[2] < lowest]);
        }
        part.vertical_exposure(point)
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

    /// Regroup final excess voxels selected by their part-frame positions and
    /// nearest part faces. Excluded cells cannot connect separate regions.
    /// For a predicate that may exceed the fine-grid run budget, use
    /// [`Self::leftover_review_where`] and handle its error.
    /// The coarsest cell pitch of the stock grid: material thinner than
    /// this is below what the replay resolves.
    pub fn resolution_mm(&self) -> f64 {
        self.grid.pitch.into_iter().fold(0.0, f64::max)
    }

    pub fn leftover_where(&self, keep: impl Fn(Point, &SurfaceHit) -> bool + Sync) -> Vec<Region> {
        self.leftover_review_where(keep, |_, _| false, &NEVER_CANCELED)
            .expect("uncancelled leftover review")
            .regions
    }

    /// Measure all excess in scope and group the portion not yet represented
    /// by another verifier. The represented mask applies per native voxel.
    pub fn leftover_review_where(
        &self,
        in_scope: impl Fn(Point, &SurfaceHit) -> bool + Sync,
        represented: impl Fn(Point, &SurfaceHit) -> bool + Sync,
        canceled: &AtomicBool,
    ) -> Result<LeftoverReview, String> {
        check_canceled(canceled)?;
        let Some(part) = &self.part else {
            return Ok(LeftoverReview::default());
        };
        let Classes::Dense(classes) = &self.classes else {
            return self.review_runs(part, in_scope, represented, canceled);
        };
        let grid = self.grid;
        let started = std::time::Instant::now();
        let mut cells = vec![Cell::default(); grid.count()];
        let xy = grid.dims[0] * grid.dims[1];
        let max_mm = cells
            .par_chunks_mut(xy)
            .zip(classes.par_chunks(xy))
            .enumerate()
            .map(|(z, (cells, classes))| {
                let mut maximum = 0.0f64;
                for (index, (&class, cell)) in classes.iter().zip(cells).enumerate() {
                    if index % 1024 == 0 {
                        check_canceled(canceled)?;
                    }
                    if class != LEFTOVER {
                        continue;
                    }
                    let point = grid.point([index % grid.dims[0], index / grid.dims[0], z]);
                    let Some(hit) = part
                        .nearest_surface(point)
                        .filter(|hit| in_scope(point, hit))
                    else {
                        continue;
                    };
                    maximum = maximum.max(hit.distance);
                    if !represented(point, &hit) {
                        *cell = Cell {
                            class: LEFTOVER,
                            distance: hit.distance as f32,
                        };
                    }
                }
                Ok::<f64, String>(maximum)
            })
            .try_reduce(|| 0.0, |a, b| Ok(f64::max(a, b)))?;
        profile_phase("leftover review classification", started);
        let started = std::time::Instant::now();
        let final_time = self.moves.last().map_or(0.0, RecordedMove::end_time);
        let regions = self.group_cells(&cells, final_time, canceled)?;
        profile_phase("leftover review grouping", started);
        Ok(LeftoverReview { max_mm, regions })
    }

    /// Locate the maximum scoped final-stock excess at region precision.
    /// The callback takes an X-fast native-grid index and returns the
    /// distance of an included leftover cell, or `None` to exclude it. It
    /// must return the same answer for each index throughout the review.
    /// Equal maxima use the same component and voxel order as a full review.
    fn scoped_leftover_witness(
        &self,
        distance_at: impl Fn(usize) -> Option<f32> + Sync,
        canceled: &AtomicBool,
    ) -> Result<Option<Point>, String> {
        check_canceled(canceled)?;
        let Classes::Dense(classes) = &self.classes else {
            return self.scoped_leftover_witness_runs(distance_at, canceled);
        };
        let started = std::time::Instant::now();
        let mut cells = vec![Cell::default(); classes.len()];
        cells
            .par_chunks_mut(1024)
            .zip(classes.par_chunks(1024))
            .enumerate()
            .try_for_each(|(chunk, (cells, classes))| {
                check_canceled(canceled)?;
                for (index, (cell, &class)) in cells.iter_mut().zip(classes).enumerate() {
                    if class == LEFTOVER
                        && let Some(distance) = distance_at(chunk * 1024 + index)
                    {
                        *cell = Cell { class, distance };
                    }
                }
                Ok::<_, String>(())
            })?;
        profile_phase("leftover review classification", started);
        let started = std::time::Instant::now();
        let mut witness = None;
        self.visit_cell_groups(&cells, canceled, |_, component, _| {
            if witness.is_none_or(|(distance, _): (f32, usize)| {
                !component.distance.total_cmp(&distance).is_lt()
            }) {
                witness = Some((component.distance, component.deepest));
            }
            Ok(())
        })?;
        profile_phase("leftover review grouping", started);
        Ok(witness.map(|(_, index)| self.grid.point(self.grid.xyz(index))))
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

    pub fn volume_spec(&self, resolution: usize, total: f64) -> VolumeSpec {
        let grid = self.volume_grid(resolution);
        VolumeSpec {
            dims: grid.dims,
            min: grid.min,
            max: grid.max,
            time_scale: total.max(1e-9) / 65534.0,
        }
    }

    pub fn volume(&self, resolution: usize, total: f64) -> Volume {
        self.volume_until(resolution, total, &NEVER_CANCELED)
            .expect("uncancelled volume")
    }

    /// Encode a playback volume, returning `None` if canceled.
    pub fn volume_until(
        &self,
        resolution: usize,
        total: f64,
        canceled: &AtomicBool,
    ) -> Option<Volume> {
        check_canceled(canceled).ok()?;
        let grid = self.volume_grid(resolution);
        let spec = self.volume_spec(resolution, total);
        let count = grid.count();
        // Native classes came from these exact points when the grids coincide.
        // Otherwise use the requested voxel centers and a BVH tolerance query.
        let exact = self.part.as_ref().filter(|_| grid.dims != self.grid.dims);
        let crossings = exact
            .map(|part| part_crossings(grid, part, canceled))
            .transpose()
            .ok()?;
        let mut bytes = vec![0; count * 4];
        let (times, tail) = bytes.split_at_mut(count * 2);
        let (ops, classes) = tail.split_at_mut(count);
        times
            .par_chunks_mut(grid.dims[0] * 2)
            .zip(ops.par_chunks_mut(grid.dims[0]))
            .zip(classes.par_chunks_mut(grid.dims[0]))
            .enumerate()
            .try_for_each(|(row, ((times, ops), classes))| {
                check_canceled(canceled).ok()?;
                let y = row % grid.dims[1];
                let z = row / grid.dims[1];
                let y_coord = grid.coordinate(1, y);
                let z_coord = grid.coordinate(2, z);
                for x in 0..grid.dims[0] {
                    let voxel = [grid.coordinate(0, x), y_coord, z_coord];
                    let indices = self.grid.coord_index(voxel);
                    let beyond = |inside: bool, fallback: u8| {
                        if let Some((part, crossings)) = exact.zip(crossings.as_ref()) {
                            part.contains_with_vertical(voxel, &crossings[x + y * grid.dims[0]])
                                == Some(inside)
                                && part.beyond_tolerance(voxel, self.finish_tolerance)
                        } else {
                            self.classes.at(self.grid.index(indices)) == fallback
                        }
                    };
                    let (time, op, class) = match self.material(voxel, indices) {
                        Material::Air => (0u16, 255, AIR),
                        Material::Stock => (
                            65535,
                            255,
                            if beyond(false, LEFTOVER) {
                                LEFTOVER
                            } else {
                                STOCK
                            },
                        ),
                        Material::Removed {
                            source,
                            point: contact,
                        } => {
                            let sweep = &self.sweeps[source as usize];
                            let motion = &self.moves[sweep.motion];
                            let elapsed = contact_time(sweep, motion, contact);
                            let time =
                                (elapsed / spec.time_scale).ceil().clamp(1.0, 65534.0) as u16;
                            let op = motion.op.filter(|&op| op < 255).map_or(255, |op| op as u8);
                            let class = if sweep.collision {
                                COLLISION
                            } else if (exact.is_none()
                                || self.authorized_distance(sweep, voxel) > self.finish_tolerance)
                                && beyond(true, GOUGE)
                            {
                                GOUGE
                            } else {
                                AIR
                            };
                            (time, op, class)
                        }
                    };
                    times[x * 2..x * 2 + 2].copy_from_slice(&time.to_le_bytes());
                    ops[x] = op;
                    classes[x] = class;
                }
                Some(())
            })?;
        if let Some(part) = self.part.as_ref() {
            self.keep_thin_stock(grid, &spec, part, &mut bytes, canceled)?;
        }
        Some(Volume { spec, bytes })
    }

    /// Centre samples miss stock thinner than a voxel, such as a roughing
    /// allowance on a floor or wall. Next to the part, take each voxel's time
    /// from the last removal of any material it holds outside the finish
    /// tolerance, read from the exact native dexels that cross it.
    fn keep_thin_stock(
        &self,
        grid: Grid,
        spec: &VolumeSpec,
        part: &PartMesh,
        bytes: &mut [u8],
        canceled: &AtomicBool,
    ) -> Option<()> {
        let count = grid.count();
        let [nx, ny, nz] = grid.dims;
        let (times, tail) = bytes.split_at_mut(count * 2);
        let (ops, classes) = tail.split_at_mut(count);
        let shell = |index: usize| {
            let class = classes[index];
            if class == STOCK {
                return true;
            }
            if class != AIR {
                return false;
            }
            let [x, y, z] = grid.xyz(index);
            [
                (x > 0).then(|| index - 1),
                (x + 1 < nx).then(|| index + 1),
                (y > 0).then(|| index - nx),
                (y + 1 < ny).then(|| index + nx),
                (z > 0).then(|| index - nx * ny),
                (z + 1 < nz).then(|| index + nx * ny),
            ]
            .into_iter()
            .flatten()
            .any(|neighbor| classes[neighbor] == STOCK)
        };
        let candidates: Vec<_> = (0..count)
            .filter(|&index| {
                // Uncut and never-stock voxels need nothing.
                let time = u16::from_le_bytes([times[2 * index], times[2 * index + 1]]);
                (time != 0 || classes[index] == STOCK) && shell(index)
            })
            .collect();
        let crossings: [Vec<std::sync::OnceLock<Option<Vec<f64>>>>; 3] =
            std::array::from_fn(|axis| {
                let (u, v) = axes(axis);
                (0..self.grid.dims[u] * self.grid.dims[v])
                    .map(|_| std::sync::OnceLock::new())
                    .collect()
            });
        let updates: Vec<_> = candidates
            .par_iter()
            .map(|&index| {
                check_canceled(canceled).ok()?;
                let center = grid.point(grid.xyz(index));
                let half = grid.pitch.map(|pitch| pitch / 2.0);
                let found = self.thin_stock(center, half, part, &crossings, spec);
                Some(found.map(|found| (index, found)))
            })
            .collect::<Option<Vec<_>>>()?;
        for (index, (time, op)) in updates.into_iter().flatten() {
            let current = u16::from_le_bytes([times[2 * index], times[2 * index + 1]]);
            if classes[index] != STOCK && time <= current {
                continue;
            }
            times[2 * index..2 * index + 2].copy_from_slice(&time.to_le_bytes());
            ops[index] = op;
            classes[index] = THIN;
        }
        Some(())
    }

    /// Latest removal code, and its operation, of material in the box
    /// `center ± half` that lies beyond the finish tolerance outside `part`.
    fn thin_stock(
        &self,
        center: Point,
        half: Point,
        part: &PartMesh,
        crossings: &[Vec<std::sync::OnceLock<Option<Vec<f64>>>>; 3],
        spec: &VolumeSpec,
    ) -> Option<(u16, u8)> {
        let tolerance = self.finish_tolerance;
        let grid = self.grid;
        // Native rays whose centres fall inside the voxel, or the nearest one.
        let rays = |axis: usize| {
            let lo = ((center[axis] - half[axis] - grid.min[axis]) / grid.pitch[axis] - 0.5).ceil();
            let hi = ((center[axis] + half[axis] - grid.min[axis]) / grid.pitch[axis] - 0.5).ceil();
            let nearest = grid.coord_index(center)[axis];
            let (lo, hi) = (
                lo.max(0.0) as usize,
                (hi.max(0.0) as usize).min(grid.dims[axis]),
            );
            if lo < hi {
                lo..hi
            } else {
                nearest..nearest + 1
            }
        };
        let mut best: Option<(u16, u8)> = None;
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let along = Range::new(center[axis] - half[axis], center[axis] + half[axis]);
            for a in rays(u) {
                for b in rays(v) {
                    let slot = a + b * grid.dims[u];
                    let Some(inside) = crossings[axis][slot]
                        .get_or_init(|| {
                            let point = ray_point(grid, axis, a, b);
                            let hits = part.crossings_along(axis, [point[u], point[v]]);
                            (hits.len() % 2 == 0).then_some(hits)
                        })
                        .as_ref()
                    else {
                        continue;
                    };
                    let ray = &self.rays[axis][slot];
                    let first = ray.intervals.partition_upper(|high| high <= along.low);
                    for interval in ray.intervals.from(first) {
                        if interval.range.low >= along.high {
                            break;
                        }
                        let Some(mut pieces) = interval.range.intersect(along).map(|r| vec![r])
                        else {
                            continue;
                        };
                        for solid in inside.chunks_exact(2) {
                            let keep = Range::new(solid[0] - tolerance, solid[1] + tolerance);
                            pieces = pieces
                                .into_iter()
                                .flat_map(|piece| {
                                    [
                                        Range::new(piece.low, piece.high.min(keep.low)),
                                        Range::new(piece.low.max(keep.high), piece.high),
                                    ]
                                })
                                .filter(|piece| piece.high - piece.low > 1e-6)
                                .collect();
                        }
                        for piece in pieces {
                            let mut point = ray_point(grid, axis, a, b);
                            point[axis] = 0.5 * (piece.low + piece.high);
                            if !part.beyond_tolerance(point, tolerance) {
                                continue;
                            }
                            let found = if interval.source == UNCUT {
                                (65535, 255)
                            } else {
                                let sweep = &self.sweeps[interval.source as usize];
                                let motion = &self.moves[sweep.motion];
                                let elapsed = contact_time(sweep, motion, point);
                                let op =
                                    motion.op.filter(|&op| op < 255).map_or(255, |op| op as u8);
                                (
                                    (elapsed / spec.time_scale).ceil().clamp(1.0, 65534.0) as u16,
                                    op,
                                )
                            };
                            if best.is_none_or(|(time, _)| found.0 > time) {
                                best = Some(found);
                            }
                            if found.0 == 65535 {
                                return best;
                            }
                        }
                    }
                }
            }
        }
        best
    }

    fn volume_grid(&self, resolution: usize) -> Grid {
        let longest = (0..3)
            .map(|i| self.grid.max[i] - self.grid.min[i])
            .reduce(f64::max)
            .unwrap();
        let pitch = longest / resolution.clamp(32, 384) as f64;
        Grid::new(self.grid.min, self.grid.max, pitch)
            .expect("API resolution stays within grid budget")
    }

    fn classify(
        &mut self,
        part: Option<&PartMesh>,
        tolerance: f64,
        canceled: &AtomicBool,
    ) -> Result<(), String> {
        let grid = self.grid;
        let xy = grid.dims[0] * grid.dims[1];
        let started = std::time::Instant::now();
        let crossings = part
            .map(|part| part_crossings(grid, part, canceled))
            .transpose()?
            .unwrap_or_default();
        profile_phase("part crossings", started);
        if grid.count() > DENSE_CLASS_LIMIT {
            if let Some(part) = part {
                self.classify_runs(part, &crossings, tolerance, canceled)?;
            }
            self.part_columns = crossings;
            return Ok(());
        }
        let started = std::time::Instant::now();
        let mut cells = vec![Cell::default(); grid.count()];
        self.final_deviation = cells
            .par_chunks_mut(xy)
            .enumerate()
            .map(|(z, layer)| {
                let mut samples = Samples::default();
                for (index, cell) in layer.iter_mut().enumerate() {
                    if index % 1024 == 0 {
                        check_canceled(canceled)?;
                    }
                    let indices = [index % grid.dims[0], index / grid.dims[0], z];
                    let point = grid.point(indices);
                    *cell = self.classify_cell(
                        indices,
                        point,
                        part.map(|part| (part, crossings[index].as_slice())),
                        tolerance,
                        &mut samples,
                    );
                }
                Ok::<_, String>(samples)
            })
            .try_reduce(Samples::default, |mut a, b| {
                a.merge(b);
                Ok(a)
            })?;
        self.classes = Classes::Dense(cells.iter().map(|cell| cell.class).collect());
        profile_phase("part classification", started);
        let started = std::time::Instant::now();
        self.regions = self.group_cells(
            &cells,
            self.moves.last().map_or(0.0, RecordedMove::end_time),
            canceled,
        )?;
        profile_phase("region grouping", started);
        self.part_columns = crossings;
        self.summarize_regions();
        Ok(())
    }

    fn classify_cell(
        &self,
        indices: [usize; 3],
        point: Point,
        target: Option<(&PartMesh, &[f64])>,
        tolerance: f64,
        samples: &mut Samples,
    ) -> Cell {
        let (inside, ordinary, beyond, sweep) = match self.material(point, indices) {
            Material::Air => return Cell::default(),
            Material::Stock => (false, STOCK, LEFTOVER, None),
            Material::Removed { source, .. } => {
                let sweep = &self.sweeps[source as usize];
                if sweep.collision {
                    (true, COLLISION, COLLISION_GOUGE, Some(sweep))
                } else {
                    (true, AIR, GOUGE, Some(sweep))
                }
            }
        };
        if let Some((part, crossings)) = target
            && part.contains_with_vertical(point, crossings) == Some(inside)
        {
            let allowed = sweep.map_or(f64::INFINITY, |sweep| {
                self.authorized_distance(sweep, point)
            });
            let distance = part.distance(point);
            if allowed <= tolerance {
                if distance > tolerance {
                    samples.observe_authorized_gouge(distance);
                }
            } else if distance.min(allowed) > tolerance {
                let distance = distance.min(allowed);
                samples.observe(inside, distance);
                return Cell {
                    class: beyond,
                    distance: distance as f32,
                };
            }
        }
        Cell {
            class: ordinary,
            distance: 0.0,
        }
    }

    fn summarize_regions(&mut self) {
        self.summary.authorized_gouge_max_mm = self.final_deviation.authorized_gouge_max_mm;
        for region in &self.regions {
            let maximum = match region.kind {
                RegionKind::Leftover => &mut self.summary.leftover_max_mm,
                RegionKind::Gouge => &mut self.summary.gouge_max_mm,
            };
            *maximum = maximum.max(region.max_mm);
        }
    }

    fn group_cells(
        &self,
        cells: &[Cell],
        leftover_time: f64,
        canceled: &AtomicBool,
    ) -> Result<Vec<Region>, String> {
        let mut regions = Vec::new();
        self.visit_cell_groups(cells, canceled, |kind, component, queue| {
            queue.sort_unstable();
            regions.push(self.region(
                kind,
                component,
                queue.iter().copied(),
                leftover_time,
                canceled,
            )?);
            Ok(())
        })?;
        Ok(regions)
    }

    fn visit_cell_groups(
        &self,
        cells: &[Cell],
        canceled: &AtomicBool,
        mut visit: impl FnMut(RegionKind, RegionCells, &mut [usize]) -> Result<(), String>,
    ) -> Result<(), String> {
        let grid = self.grid;
        let mut visited = vec![false; cells.len()];
        let mut queue = Vec::new();
        for index in 0..cells.len() {
            if index % 2048 == 0 {
                check_canceled(canceled)?;
            }
            let Some(kind) = cells[index].region() else {
                continue;
            };
            if visited[index] {
                continue;
            }
            queue.clear();
            queue.push(index);
            visited[index] = true;
            let mut next = 0;
            let mut min = [f64::INFINITY; 3];
            let mut max = [f64::NEG_INFINITY; 3];
            let mut deepest = index;
            while let Some(&current) = queue.get(next) {
                if next % 2048 == 0 {
                    check_canceled(canceled)?;
                }
                next += 1;
                let indices = grid.xyz(current);
                let point = grid.point(indices);
                for axis in 0..3 {
                    min[axis] = min[axis].min(point[axis] - grid.pitch[axis] / 2.0);
                    max[axis] = max[axis].max(point[axis] + grid.pitch[axis] / 2.0);
                }
                if cells[current].distance > cells[deepest].distance {
                    deepest = current;
                }
                for axis in 0..3 {
                    for step in [-1, 1] {
                        let value = indices[axis] as isize + step;
                        if value < 0 || value >= grid.dims[axis] as isize {
                            continue;
                        }
                        let mut neighbor = indices;
                        neighbor[axis] = value as usize;
                        let neighbor = grid.index(neighbor);
                        if !visited[neighbor] && cells[neighbor].region() == Some(kind) {
                            visited[neighbor] = true;
                            queue.push(neighbor);
                        }
                    }
                }
            }
            visit(
                kind,
                RegionCells {
                    min,
                    max,
                    deepest,
                    distance: cells[deepest].distance,
                    count: queue.len(),
                },
                &mut queue,
            )?;
        }
        Ok(())
    }

    fn region(
        &self,
        kind: RegionKind,
        cells: RegionCells,
        members: impl Iterator<Item = usize>,
        leftover_time: f64,
        canceled: &AtomicBool,
    ) -> Result<Region, String> {
        let grid = self.grid;
        let RegionCells {
            min,
            max,
            deepest,
            distance,
            count,
        } = cells;
        let fingerprint = fingerprint(kind, min, max, members, grid, &self.rays, canceled)?;
        let indices = grid.xyz(deepest);
        let (t, line, op, source) = match kind {
            RegionKind::Leftover => (leftover_time, 0, None, None),
            RegionKind::Gouge => {
                if let Material::Removed { source, point } =
                    self.material(grid.point(indices), indices)
                {
                    let record = &self.sweeps[source as usize];
                    let motion = &self.moves[record.motion];
                    (
                        contact_time(record, motion, point),
                        motion.line,
                        motion.op,
                        motion.source,
                    )
                } else {
                    (0.0, 0, None, None)
                }
            }
        };
        Ok(Region {
            kind,
            min,
            max,
            location: grid.point(indices),
            max_mm: f64::from(distance),
            volume_mm3: count as f64 * grid.pitch.into_iter().product::<f64>(),
            t,
            line,
            source,
            op,
            fingerprint,
        })
    }

    pub fn mesh(&self) -> StockMesh {
        self.mesh_until(&NEVER_CANCELED)
            .expect("uncancelled stock mesh")
    }

    /// Contour final stock, returning `None` if canceled.
    pub fn mesh_until(&self, canceled: &AtomicBool) -> Option<StockMesh> {
        self.mesh_bounded_until(canceled, usize::MAX)
    }

    /// Contour final stock, returning `None` on cancellation or if the
    /// contour would exceed `max_triangles`.
    pub fn mesh_bounded_until(
        &self,
        canceled: &AtomicBool,
        max_triangles: usize,
    ) -> Option<StockMesh> {
        mesh::contour_with(
            self.grid,
            |index| {
                if matches!(self.classes, Classes::Unclassified) {
                    let indices = self.grid.xyz(index);
                    self.classify_cell(
                        indices,
                        self.grid.point(indices),
                        None,
                        0.0,
                        &mut Samples::default(),
                    )
                    .class
                } else {
                    match self.classes.at(index) {
                        COLLISION_GOUGE => COLLISION,
                        class => class,
                    }
                }
            },
            canceled,
            max_triangles,
        )
    }
}

pub type StockMesh = (Vec<[f32; 3]>, Vec<[u32; 3]>, Vec<u8>);

#[derive(Debug, Default)]
pub struct LeftoverReview {
    pub max_mm: f64,
    pub regions: Vec<Region>,
}

fn part_crossings(
    grid: Grid,
    part: &PartMesh,
    canceled: &AtomicBool,
) -> Result<Vec<Vec<f64>>, String> {
    let count = AtomicUsize::new(0);
    (0..grid.dims[0] * grid.dims[1])
        .into_par_iter()
        .map(|index| {
            check_canceled(canceled)?;
            let [x, y, _] = grid.xyz(index);
            let crossings = part.crossings([grid.coordinate(0, x), grid.coordinate(1, y)]);
            let size = crossings.capacity();
            if size != 0 && count.fetch_add(size, Ordering::Relaxed) + size > MAX_PART_CROSSINGS {
                return Err(format!(
                    "Target tessellation needs more than {MAX_PART_CROSSINGS} cached ray crossings"
                ));
            }
            Ok(crossings)
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Cell {
    class: u8,
    distance: f32,
}

struct RegionCells {
    min: Point,
    max: Point,
    deepest: usize,
    distance: f32,
    count: usize,
}

impl Cell {
    fn region(self) -> Option<RegionKind> {
        match self.class {
            LEFTOVER => Some(RegionKind::Leftover),
            GOUGE => Some(RegionKind::Gouge),
            COLLISION_GOUGE if self.distance > 0.0 => Some(RegionKind::Gouge),
            _ => None,
        }
    }
}

fn fingerprint(
    kind: RegionKind,
    min: Point,
    max: Point,
    indices: impl Iterator<Item = usize>,
    grid: Grid,
    rays: &[ReplayVec<Ray>; 3],
    canceled: &AtomicBool,
) -> Result<String, String> {
    let mut hash = 0xcbf29ce484222325u64;
    let mut add = |value: u64| {
        for byte in value.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    add(match kind {
        RegionKind::Leftover => 1,
        RegionKind::Gouge => 2,
    });
    for boundary in min.into_iter().chain(max) {
        add((boundary * 10_000.0).round() as i64 as u64);
    }
    for (i, index) in indices.enumerate() {
        if i % 4096 == 0 {
            check_canceled(canceled)?;
        }
        add(index as u64);
        if kind == RegionKind::Leftover {
            let indices = grid.xyz(index);
            // A surfacing edit can move a material boundary without changing
            // any of these classified voxel centres. Include the underlying
            // physical dexel bounds, while ignoring removal source and time.
            for axis in 0..3 {
                let (u, v) = axes(axis);
                let ray = &rays[axis][indices[u] + grid.dims[u] * indices[v]];
                if let Some(interval) = ray.interval_at(grid.coordinate(axis, indices[axis]))
                    && interval.source == UNCUT
                {
                    add((interval.range.low * 10_000.0).round() as i64 as u64);
                    add((interval.range.high * 10_000.0).round() as i64 as u64);
                } else {
                    add(u64::MAX);
                }
            }
        }
    }
    Ok(format!("{hash:016x}"))
}

mod archive;
mod classes;
mod mesh;
mod metrics;
pub mod planning;
mod pose;
mod query;
mod replay_vec;
mod surface_gouge;
pub use metrics::{
    DeviationMeasurement, DeviationMetrics, DeviationQuery, DeviationScope, FlipCleanupScope,
};
pub use query::{CylinderGrid, PlaneGrid, SamplingGrid};

#[cfg(test)]
mod library_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{motion::decode, tool::ToolKind};
    use chipwise_gcode::contract::MachineConfig;
    use chipwise_kinematics::{IDENTITY, Xyz};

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

    #[test]
    fn analytic_slot_is_continuous_and_inherits_across_a_flip() {
        let machine = Xyz::new(IDENTITY).unwrap();
        let config = MachineConfig {
            initial_machine_xyz: [1.0, 4.0, 4.0],
            initial_tool: Some(1),
            ..MachineConfig::default()
        };
        let motion = decode(
            "G90 G94\nG1 Z3 F120\nG1 X7\nM2\n",
            &config,
            &machine,
            &[],
            None,
        );
        let tools = [Tool {
            id: "T1".to_owned(),
            number: 1,
            kind: ToolKind::Flat,
            diameter: 2.0,
            corner_radius: 0.0,
            flute_length: 3.0,
            stickout: 4.0,
            gauge_length: None,
            shank_diameter: 2.0,
            holder: vec![],
            tip_angle: 118.,
            tip_diameter: 0.0,
            neck_diameter: None,
            neck_length: None,
            revolved: None,
        }];
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [8.0, 8.0, 4.0],
        };
        let settings = Settings {
            spacing: Some(0.1),
            ..Settings::default()
        };
        let first = simulate(&machine, &motion.moves, shape, &tools, None, settings).unwrap();
        let analytical = (8.0 * 8.0 * 4.0) - 12.0 - std::f64::consts::PI;
        assert!((first.summary.remaining_mm3 - analytical).abs() < 0.04);
        let removed = first.removed_volume_by_line();
        assert_eq!(removed.keys().copied().collect::<Vec<_>>(), [2, 3]);
        assert!((removed[&2] - std::f64::consts::PI).abs() < 0.04);
        assert!((removed[&3] - 12.0).abs() < 0.04);
        let witness = [4.0, 4.0, 3.5];
        assert!(first.contains(witness, 0.0));
        assert!(!first.contains(witness, motion.total));
        let mut flip = IDENTITY;
        flip[5] = -1.0;
        flip[7] = 8.0;
        flip[10] = -1.0;
        flip[11] = 4.0;
        let transfer = StockTransfer::new(&first, flip).unwrap();
        let second =
            simulate_with_transfer(&machine, &[], shape, &[], None, settings, Some(transfer))
                .unwrap();
        assert!((first.summary.remaining_mm3 - second.summary.remaining_mm3).abs() < 1e-9);
        assert!(!second.contains([4.0, 4.0, 0.5], 0.0));
        assert!(second.contains([4.0, 4.0, 3.5], 0.0));
    }

    #[test]
    fn an_upward_feed_cannot_hide_earlier_holder_contact() {
        let machine = Xyz::new(IDENTITY).unwrap();
        let config = MachineConfig {
            initial_machine_xyz: [2.0, 2.0, -3.0],
            initial_tool: Some(1),
            ..MachineConfig::default()
        };
        let motion = decode("G90 G94\nG1 Z3 F120\nM2\n", &config, &machine, &[], None);
        let tools = [Tool {
            id: "T1".to_owned(),
            number: 1,
            kind: ToolKind::Flat,
            diameter: 2.0,
            corner_radius: 0.0,
            flute_length: 1.0,
            stickout: 3.0,
            gauge_length: None,
            shank_diameter: 2.0,
            holder: vec![crate::tool::HolderSegment {
                diameter: 2.0,
                length: 1.0,
            }],
            tip_angle: 118.0,
            tip_diameter: 0.0,
            neck_diameter: None,
            neck_length: None,
            revolved: None,
        }];
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [4.0, 4.0, 1.0],
        };
        let simulation = simulate(
            &machine,
            &motion.moves,
            shape,
            &tools,
            None,
            Settings::default(),
        )
        .unwrap();
        assert_eq!(simulation.collisions.len(), 1);
        let collision = &simulation.collisions[0];
        assert_eq!(collision.component, Component::Holder);
        assert_eq!(collision.line, 2);
        assert!(collision.t < 1e-10);
        assert!((collision.volume_mm3 - std::f64::consts::PI).abs() < 0.06);
    }

    #[test]
    fn volume_reclassifies_deviation_at_its_own_voxel_centres() {
        let machine = Xyz::new(IDENTITY).unwrap();
        let shape = StockShape::Box {
            min: [0.0; 3],
            max: [4.0, 0.4, 0.4],
        };
        let positions = (0..8)
            .map(|i| {
                [
                    (i & 1) as f64 * 3.95,
                    ((i >> 1) & 1) as f64 * 0.4,
                    ((i >> 2) & 1) as f64 * 0.4,
                ]
            })
            .collect();
        let faces = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ];
        let part = PartMesh::new(positions, faces).unwrap();
        let settings = Settings {
            finish_tolerance: 0.01,
            ..Settings::default()
        };
        let simulation = simulate(&machine, &[], shape, &[], Some(&part), settings).unwrap();
        let volume = simulation.volume(64, 0.0);
        let n = volume.spec.dims.iter().product::<usize>();
        let class = &volume.bytes[3 * n..];
        assert_eq!(class[63], LEFTOVER);
        assert_eq!(class[62], STOCK);
    }
}
