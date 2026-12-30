//! A swept stock judged against a part: cells classed as stock, leftover or
//! gouge, regions of each, deviation metrics and playback volumes.
//!
//! Everything here reads the stock through [SweptStock]'s read-only
//! interface: the grid, the material at a cell, the runs along a ray and the
//! removal behind each cut run. The results are sampled. An empty collision
//! list cannot establish clearance against continuous stock. Verification
//! checks the original seed and ordered command stream separately.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use chipwise_geom::array::Point;
use rayon::prelude::*;
use serde::Serialize;

use chipwise_dexel::{
    part::{PartMesh, SurfaceHit},
    stock::{
        AIR, COLLISION, COLLISION_GOUGE, Collision, DENSE_CLASS_LIMIT, GOUGE, Grid, LEFTOVER,
        MachineMoves, Material, MoveSource, NEVER_CANCELED, PoseMove, REPLAY_TILE, Removal,
        ReplayInput, STOCK, Settings, StockMesh, StockShape, StockSource, StockTransfer,
        SweepError, SweptStock, THIN, UNCUT, axes, check_canceled, mesh, profile_phase, ray_point,
        sweep_input,
    },
    sweep::Range,
    tool::Tool,
};
use classes::Classes;
use metrics::Samples;

mod classes;
mod distances;
mod metrics;
mod surface_gouge;

pub use crate::joint::{
    InspectionBudget, simulate, simulate_from, simulate_from_until,
    simulate_from_with_removal_until, simulate_with_tiles, simulate_with_transfer,
    simulate_with_transfer_and_removal_until, simulate_with_transfer_until,
    sweep_from_with_removal_until, sweep_inspection_until, sweep_inspection_with_budget_until,
    sweep_with_tiles, sweep_with_transfer_and_removal_until,
};
pub use metrics::{DeviationMeasurement, DeviationMetrics, DeviationQuery, DeviationScope};

const MAX_PART_CROSSINGS: usize = 32_000_000;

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
pub struct RemovalAuthorization(
    Arc<dyn Fn(usize, Point) -> f64 + Send + Sync>,
    Option<[u8; 32]>,
);

impl RemovalAuthorization {
    /// Supply zero for a permitted point, its distance to permitted removal
    /// if known, or positive infinity if there is no local permission.
    pub fn distance(query: impl Fn(usize, Point) -> f64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(query), None)
    }

    /// Name the query by its content: two queries with the same key give the
    /// same answer for every operation index and point. A judge reuses the
    /// verdicts kept for a named query only.
    pub fn keyed(self, key: [u8; 32]) -> Self {
        Self(self.0, Some(key))
    }

    /// Stable name supplied for this query, if any.
    pub fn key(&self) -> Option<[u8; 32]> {
        self.1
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

/// A swept stock judged against a part: cells classed as stock, leftover or
/// gouge, grouped into regions, with deviation samples. The stock's own
/// queries are reached through [Deref].
pub struct Simulation {
    pub summary: Summary,
    pub collisions: Vec<Collision>,
    pub regions: Vec<Region>,
    stock: SweptStock,
    classes: Classes,
    part_columns: Vec<Vec<f64>>,
    final_deviation: Samples,
    /// Gouges measured along the dexel rays, independently of cell centres.
    surface_gouges: Vec<surface_gouge::SurfaceGouge>,
    part: Option<PartMesh>,
    finish_tolerance: f64,
    removal: Option<RemovalAuthorization>,
}

impl Deref for Simulation {
    type Target = SweptStock;

    fn deref(&self) -> &SweptStock {
        &self.stock
    }
}

impl AsRef<SweptStock> for Simulation {
    fn as_ref(&self) -> &SweptStock {
        &self.stock
    }
}

/// A swept stock and the part it is cut towards, not judged against it: what
/// a view plays.
///
/// It encodes playback volumes, classing each voxel at its own centre, and is
/// a [SweptStock] for everything else. Whether stock is left, where the part
/// was cut into and how far the result deviates are a [Simulation]'s to
/// answer; this type has no such queries, so none can be read from a stock
/// that was never judged.
pub struct Unjudged(Simulation);

impl Deref for Unjudged {
    type Target = SweptStock;

    fn deref(&self) -> &SweptStock {
        &self.0.stock
    }
}

impl AsRef<SweptStock> for Unjudged {
    fn as_ref(&self) -> &SweptStock {
        &self.0.stock
    }
}

impl Unjudged {
    pub(crate) fn new(
        swept: (SweptStock, Vec<Collision>),
        part: Option<&PartMesh>,
        tolerance: f64,
        removal: Option<RemovalAuthorization>,
    ) -> Self {
        Self(Simulation::unjudged(swept, part, tolerance, removal))
    }

    /// The playback target in the same work frame as the swept stock.
    pub fn target(&self) -> Option<&PartMesh> {
        self.0.part.as_ref()
    }

    /// As [Simulation::volume_spec].
    pub fn volume_spec(&self, resolution: usize, total: f64) -> VolumeSpec {
        self.0.volume_spec(resolution, total)
    }

    /// As [Simulation::volume_until]. The voxels are classed against the
    /// part at any resolution, there being no judged cells to read.
    pub fn volume_until(
        &self,
        resolution: usize,
        total: f64,
        canceled: &AtomicBool,
    ) -> Option<Volume> {
        self.0.volume_until(resolution, total, canceled)
    }
}

/// Sweep moves as [simulate_machine] does and stop there, for a view: the
/// stock is not classed against `part`, no regions are found and no
/// deviation is sampled. `part` and `removal` only colour the volume.
pub fn sweep_machine(
    moves: &dyn MachineMoves,
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Unjudged, SweepError> {
    Ok(Unjudged::new(
        sweep_input(
            ReplayInput::Machine(moves, tools),
            stock,
            settings,
            canceled,
        )?,
        part,
        settings.finish_tolerance,
        removal,
    ))
}

/// Sweep moves whose paths and times come from a machine model. Each move's
/// tool index addresses `tools`.
pub fn simulate_machine(
    moves: &dyn MachineMoves,
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Simulation, SweepError> {
    Simulation::judge(
        sweep_input(
            ReplayInput::Machine(moves, tools),
            stock,
            settings,
            canceled,
        )?,
        part,
        settings.finish_tolerance,
        removal,
        canceled,
    )
    .map_err(Into::into)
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
    Simulation::judge(
        sweep_input(
            ReplayInput::Poses(moves, tools),
            stock,
            settings,
            &NEVER_CANCELED,
        )
        .map_err(|error| error.describe(|i| (moves[i].op, moves[i].line)))?,
        part,
        settings.finish_tolerance,
        removal,
        &NEVER_CANCELED,
    )
}

impl Simulation {
    /// Judge a swept stock against `part`. Without a part there is nothing
    /// to classify and the result holds the stock and its contacts alone.
    pub(crate) fn judge(
        swept: (SweptStock, Vec<Collision>),
        part: Option<&PartMesh>,
        finish_tolerance: f64,
        removal: Option<RemovalAuthorization>,
        canceled: &AtomicBool,
    ) -> Result<Self, String> {
        Self::judge_keeping(swept, part, finish_tolerance, removal, canceled, None)
    }

    /// As [Self::judge], reusing the verdicts on blocks of cells a store kept
    /// from earlier judgements of the same content.
    pub(crate) fn judge_keeping(
        swept: (SweptStock, Vec<Collision>),
        part: Option<&PartMesh>,
        finish_tolerance: f64,
        removal: Option<RemovalAuthorization>,
        canceled: &AtomicBool,
        verdicts: Option<&dyn VerdictStore>,
    ) -> Result<Self, String> {
        let mut result = Self::unjudged(swept, part, finish_tolerance, removal);
        let mut judged = result.classify(part, finish_tolerance, canceled, verdicts)?;
        if let Some(part) = part {
            result.find_surface_gouges_keeping(
                part,
                finish_tolerance,
                canceled,
                verdicts,
                &mut judged,
            )?;
        }
        // A judgement that stops keeps nothing.
        if let Some(store) = verdicts {
            check_canceled(canceled)?;
            for (key, block) in judged {
                store.insert(key, block);
            }
        }
        Ok(result)
    }

    /// A swept stock with its part, before anything is judged.
    fn unjudged(
        (stock, collisions): (SweptStock, Vec<Collision>),
        part: Option<&PartMesh>,
        finish_tolerance: f64,
        removal: Option<RemovalAuthorization>,
    ) -> Self {
        Self {
            summary: Summary {
                remaining_mm3: stock.remaining_mm3(),
                collisions: collisions.len(),
                ..Summary::default()
            },
            collisions,
            regions: Vec::new(),
            stock,
            classes: Classes::Unclassified,
            part_columns: Vec::new(),
            final_deviation: Samples::default(),
            surface_gouges: Vec::new(),
            part: part.cloned(),
            finish_tolerance,
            removal,
        }
    }

    /// What every block name of this judgement starts with: the part, the
    /// tolerance and the removal authorization. `None` when the stock's
    /// tiles are not named or the authorization has no key.
    fn verdict_prefix(&self, part: Option<[u8; 32]>, tolerance: f64) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        self.tile_order(0, [0, 0])?;
        let mut hash = Sha256::new();
        hash.update(b"chipwise verdict block 1");
        match part {
            Some(part) => {
                hash.update([1]);
                hash.update(part);
            }
            None => hash.update([0]),
        }
        hash.update(tolerance.to_bits().to_le_bytes());
        match &self.removal {
            Some(removal) => {
                hash.update([1]);
                hash.update(removal.1?);
            }
            None => hash.update([0]),
        }
        Some(hash.finalize().into())
    }

    /// The name of the block of cells `REPLAY_TILE * at..`: what the
    /// judgement's prefix, and the three tiles of rays through it, hold.
    fn block_key(&self, prefix: [u8; 32], [x, y, z]: [usize; 3]) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(prefix);
        for at in [x, y, z] {
            hash.update((at as u64).to_le_bytes());
        }
        // The rays along X cross Y then Z, along Y cross Z then X, and along
        // Z cross X then Y.
        for (axis, tile) in [[y, z], [z, x], [x, y]].into_iter().enumerate() {
            hash.update(self.tile_order(axis, tile)?);
        }
        Some(hash.finalize().into())
    }

    fn authorized_distance(&self, removal: Removal<'_>, point: Point) -> f64 {
        if removal.is_contact() {
            return f64::INFINITY;
        }
        self.removal
            .as_ref()
            .zip(removal.op())
            .map_or(f64::INFINITY, |(authorization, op)| {
                authorization.at(op, point)
            })
    }

    /// Test whether any excess-stock voxel overlaps a setup-frame region.
    pub fn has_leftover(&self, min: Point, max: Point) -> bool {
        if self.part.is_none() {
            return false;
        }
        let grid = self.grid();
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
        let index = self.grid().coord_index(point);
        if point == self.grid().point(index)
            && self.classes.at(self.grid().index(index)) == LEFTOVER
        {
            let [x, y, _] = index;
            let column = &self.part_columns[x + self.grid().dims[0] * y];
            if !column.len().is_multiple_of(2) {
                return None;
            }
            let lowest = column.first().copied().unwrap_or(f64::INFINITY);
            let highest = column.last().copied().unwrap_or(f64::NEG_INFINITY);
            return Some([point[2] >= highest, point[2] < lowest]);
        }
        part.vertical_exposure(point)
    }

    /// Regroup final excess voxels selected by their part-frame positions and
    /// nearest part faces. Excluded cells cannot connect separate regions.
    /// For a predicate that may exceed the fine-grid run budget, use
    /// [`Self::leftover_review_where`] and handle its error.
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
        let grid = self.grid();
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
        let final_time = self.end_time();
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
        Ok(witness.map(|(_, index)| self.grid().point(self.grid().xyz(index))))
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
        // At native centres all three dexel rays meet. A resampled display
        // centre usually lies on none of them. Use the same point for CAD
        // comparison and cutter contact, including its source and clock.
        let samples = (grid.dims != self.grid().dims).then(|| self.engagement_index());
        // Native classes came from these exact points when the grids coincide.
        // Otherwise, and for a stock that was never judged, use the requested
        // voxel centers and a BVH tolerance query.
        let judged = !matches!(self.classes, Classes::Unclassified);
        let exact = self
            .part
            .as_ref()
            .filter(|_| !judged || grid.dims != self.grid().dims);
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
                let row = samples.as_ref().map(|index| index.sample_row(grid, y, z));
                for x in 0..grid.dims[0] {
                    let voxel = [grid.coordinate(0, x), y_coord, z_coord];
                    let indices = self.grid().coord_index(voxel);
                    let beyond = |inside: bool, fallback: u8| {
                        if let Some((part, crossings)) = exact.zip(crossings.as_ref()) {
                            part.contains_with_vertical(voxel, &crossings[x + y * grid.dims[0]])
                                == Some(inside)
                                && part.beyond_tolerance(voxel, self.finish_tolerance)
                        } else {
                            self.classes.at(self.grid().index(indices)) == fallback
                        }
                    };
                    let material = match &row {
                        Some(row) => row[x],
                        None => self.material(voxel, indices),
                    };
                    let (time, op, class) = match material {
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
                            let removal = self.removal(source);
                            let elapsed = removal.time_at(contact);
                            let time =
                                (elapsed / spec.time_scale).ceil().clamp(1.0, 65534.0) as u16;
                            let op = removal
                                .op()
                                .filter(|&op| op < 255)
                                .map_or(255, |op| op as u8);
                            let class = if removal.is_contact() {
                                COLLISION
                            } else if (exact.is_none()
                                || self.authorized_distance(removal, voxel) > self.finish_tolerance)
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
                (0..self.grid().dims[u] * self.grid().dims[v])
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
        let grid = self.grid();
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
                    // Where the part, with its tolerance, fills the voxel
                    // along this ray, nothing on the ray can lie outside it.
                    if inside.chunks_exact(2).any(|solid| {
                        solid[0] - tolerance <= along.low && along.high <= solid[1] + tolerance
                    }) {
                        continue;
                    }
                    for interval in self.runs_above(axis, slot, along.low) {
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
                                let removal = self.removal(interval.source);
                                let elapsed = removal.time_at(point);
                                let op = removal
                                    .op()
                                    .filter(|&op| op < 255)
                                    .map_or(255, |op| op as u8);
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
            .map(|i| self.grid().max[i] - self.grid().min[i])
            .reduce(f64::max)
            .unwrap();
        let pitch = longest / resolution.clamp(32, 384) as f64;
        Grid::new(self.grid().min, self.grid().max, pitch)
            .expect("API resolution stays within grid budget")
    }

    fn classify(
        &mut self,
        part: Option<&PartMesh>,
        tolerance: f64,
        canceled: &AtomicBool,
        verdicts: Option<&dyn VerdictStore>,
    ) -> Result<Vec<Judged>, String> {
        let grid = self.grid();
        let started = std::time::Instant::now();
        let crossings = part
            .map(|part| part_crossings(grid, part, canceled))
            .transpose()?
            .unwrap_or_default();
        profile_phase("part crossings", started);
        let surface = verdicts.and_then(|_| part.map(PartMesh::surface_fingerprint));
        let prefix = verdicts.and_then(|_| self.verdict_prefix(surface, tolerance));
        let target = prefix
            .and(surface)
            .map(|surface| distances::Target::new(grid, surface));
        let large = grid.count() > DENSE_CLASS_LIMIT;
        if large && (prefix.is_none() || part.is_none()) {
            if let Some(part) = part {
                self.classify_runs(part, &crossings, tolerance, canceled)?;
            }
            self.part_columns = crossings;
            return Ok(Vec::new());
        }
        // Use the dense classifier and original voxel BFS directly for
        // uncached small grids. This also gives cached replay an independent
        // reference for tie order, fingerprints and region attribution.
        if prefix.is_none() {
            let started = std::time::Instant::now();
            let mut cells = vec![Cell::default(); grid.count()];
            let samples = cells
                .par_chunks_mut(1024)
                .enumerate()
                .map(|(chunk, cells)| {
                    check_canceled(canceled)?;
                    let mut samples = Samples::default();
                    for (offset, cell) in cells.iter_mut().enumerate() {
                        let indices = grid.xyz(chunk * 1024 + offset);
                        let column = indices[0] + grid.dims[0] * indices[1];
                        *cell = self.classify_cell(
                            indices,
                            grid.point(indices),
                            part.map(|part| (part, crossings[column].as_slice())),
                            tolerance,
                            &mut samples,
                        );
                    }
                    Ok::<_, String>(samples)
                })
                .collect::<Result<Vec<_>, _>>()?;
            self.final_deviation = Samples::default();
            for sample in samples {
                self.final_deviation.merge(sample);
            }
            self.classes = Classes::Dense(cells.iter().map(|cell| cell.class).collect());
            profile_phase("part classification", started);
            let started = std::time::Instant::now();
            self.regions = self.group_cells(&cells, self.end_time(), canceled)?;
            profile_phase("region grouping", started);
            self.part_columns = crossings;
            self.summarize_regions();
            return Ok(Vec::new());
        }
        let run_count = AtomicUsize::new(0);
        let started = std::time::Instant::now();
        // Each block of cells is judged on its own: a cell's verdict reads
        // only its three rays, its column of part crossings and the part.
        let counts = grid.dims.map(|n| n.div_ceil(REPLAY_TILE));
        // A block's place, and its first and last cells plus one.
        let place = |block: usize| {
            let at = [
                block % counts[0],
                block / counts[0] % counts[1],
                block / (counts[0] * counts[1]),
            ];
            let begin: [usize; 3] = std::array::from_fn(|i| at[i] * REPLAY_TILE);
            let end: [usize; 3] =
                std::array::from_fn(|i| (begin[i] + REPLAY_TILE).min(grid.dims[i]));
            (at, begin, end)
        };
        let blocks = (0..counts.iter().product())
            .into_par_iter()
            .map(|block| {
                let (at, begin, end) = place(block);
                let key = prefix.and_then(|prefix| self.block_key(prefix, at));
                check_canceled(canceled)?;
                let (judged, publish) = if let Some(kept) = key
                    .as_ref()
                    .and_then(|key| verdicts.and_then(|store| store.lookup(key)))
                {
                    (kept, None)
                } else {
                    let mut samples = Samples::default();
                    let interior = part.is_some() && self.stock_interior(begin, end, &crossings);
                    let mut reader = distances::Reader::default();
                    let runs =
                        classes::RunGrid::block(begin, end, canceled, interior, |indices| {
                            let column = indices[0] + grid.dims[0] * indices[1];
                            let point = grid.point(indices);
                            self.classify_cell_with(
                                indices,
                                point,
                                part.map(|part| (part, crossings[column].as_slice())),
                                tolerance,
                                &mut samples,
                                |part| match (&target, verdicts) {
                                    (Some(target), Some(store)) => {
                                        reader.distance(target, store, begin, indices, part, point)
                                    }
                                    _ => part.distance(point),
                                },
                            )
                        })?;
                    if let Some(target) = &target {
                        reader.stage(target, begin);
                    }
                    (Arc::new(VerdictBlock(Block::Cells { runs, samples })), key)
                };
                let Block::Cells { runs, .. } = &judged.0 else {
                    unreachable!("cell block")
                };
                // At most one extra run per row at each X seam. If a
                // pathological volume exhausts the scratch budget, retry
                // with the streaming classifier and its original run cap.
                if large
                    && run_count.fetch_add(runs.len(), Ordering::Relaxed) + runs.len()
                        > classes::MAX_RUNS
                {
                    return Ok(None);
                }
                Ok::<_, String>(Some((judged, publish)))
            })
            .collect::<Result<Option<Vec<_>>, String>>()?;
        let Some(blocks) = blocks else {
            self.classify_runs(
                part.expect("large grid with part"),
                &crossings,
                tolerance,
                canceled,
            )?;
            self.part_columns = crossings;
            return Ok(Vec::new());
        };
        let mut samples = Samples::default();
        for (judged, _) in &blocks {
            let Block::Cells { samples: other, .. } = &judged.0 else {
                unreachable!("cell block")
            };
            samples.merge(*other);
        }
        self.final_deviation = samples;
        let runs = classes::RunGrid::join(grid, &blocks, canceled)?;
        profile_phase("part classification", started);
        let started = std::time::Instant::now();
        if let Some(part) = part {
            self.regions = runs.regions(self, part, canceled)?;
        }
        self.classes = if large {
            Classes::Runs(runs)
        } else {
            Classes::Dense(runs.labels())
        };
        profile_phase("region grouping", started);
        self.part_columns = crossings;
        self.summarize_regions();
        // Publish cheaper partial results first so a tight store favours
        // the complete verdicts. The caller waits for surface checks too.
        let mut pending = target.map(distances::Target::finish).unwrap_or_default();
        pending.extend(
            blocks
                .into_iter()
                .filter_map(|(judged, key)| Some((key?, judged))),
        );
        Ok(pending)
    }

    // When both transverse votes are stock at every centre, material()
    // returns Stock regardless of Z. If the target also contains every
    // centre, classify_cell returns STOCK without recording any samples.
    // Use run_at for ownership of the first centre. Its interval must
    // reach the last centre (the interval to the left owns a shared end).
    fn stock_interior(&self, begin: [usize; 3], end: [usize; 3], crossings: &[Vec<f64>]) -> bool {
        let grid = self.grid();
        let lo = grid.point(begin);
        let hi = grid.point(end.map(|i| i - 1));
        for axis in 0..2 {
            let (u, v) = axes(axis);
            for j in begin[v]..end[v] {
                for i in begin[u]..end[u] {
                    let slot = i + j * grid.dims[u];
                    if !self
                        .run_at(axis, slot, lo[axis])
                        .is_some_and(|run| run.source == UNCUT && run.range.high >= hi[axis])
                    {
                        return false;
                    }
                }
            }
        }
        // Match PartMesh::contains_with_vertical on closed lines only.
        // An odd number of crossings through the first centre leaves
        // odd parity above it. Require the next crossing strictly beyond
        // the last centre, so even a cavity between centres falls back.
        for y in begin[1]..end[1] {
            for x in begin[0]..end[0] {
                let line = &crossings[x + y * grid.dims[0]];
                let below = line.partition_point(|height| *height <= lo[2]);
                if !line.len().is_multiple_of(2)
                    || below.is_multiple_of(2)
                    || line.partition_point(|height| *height <= hi[2]) != below
                {
                    return false;
                }
            }
        }
        true
    }

    fn classify_cell(
        &self,
        indices: [usize; 3],
        point: Point,
        target: Option<(&PartMesh, &[f64])>,
        tolerance: f64,
        samples: &mut Samples,
    ) -> Cell {
        self.classify_cell_with(indices, point, target, tolerance, samples, |part| {
            part.distance(point)
        })
    }

    fn classify_cell_with(
        &self,
        indices: [usize; 3],
        point: Point,
        target: Option<(&PartMesh, &[f64])>,
        tolerance: f64,
        samples: &mut Samples,
        distance_at: impl FnOnce(&PartMesh) -> f64,
    ) -> Cell {
        let (inside, ordinary, beyond, removal) = match self.material(point, indices) {
            Material::Air => return Cell::default(),
            Material::Stock => (false, STOCK, LEFTOVER, None),
            Material::Removed { source, .. } => {
                let removal = self.removal(source);
                if removal.is_contact() {
                    (true, COLLISION, COLLISION_GOUGE, Some(removal))
                } else {
                    (true, AIR, GOUGE, Some(removal))
                }
            }
        };
        if let Some((part, crossings)) = target
            && part.contains_with_vertical(point, crossings) == Some(inside)
        {
            let allowed = removal.map_or(f64::INFINITY, |removal| {
                self.authorized_distance(removal, point)
            });
            let distance = distance_at(part);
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
        let grid = self.grid();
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
        let grid = self.grid();
        let RegionCells {
            min,
            max,
            deepest,
            distance,
            count,
        } = cells;
        let fingerprint = fingerprint(kind, min, max, members, &self.stock, canceled)?;
        let indices = grid.xyz(deepest);
        let (t, line, op, source) = match kind {
            RegionKind::Leftover => (leftover_time, 0, None, None),
            RegionKind::Gouge => {
                if let Material::Removed { source, point } =
                    self.material(grid.point(indices), indices)
                {
                    let removal = self.removal(source);
                    (
                        removal.time_at(point),
                        removal.line(),
                        removal.op(),
                        removal.source(),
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
            self.grid(),
            |index| {
                if matches!(self.classes, Classes::Unclassified) {
                    let indices = self.grid().xyz(index);
                    self.classify_cell(
                        indices,
                        self.grid().point(indices),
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

/// A cached cell verdict, surface probe tile or sparse block of exact
/// target distances. A distance alone carries no stock or release decision.
pub struct VerdictBlock(Block);

enum Block {
    Distances(distances::Distances),
    Cells {
        runs: classes::RunGrid,
        samples: Samples,
    },
    Surface(Box<[(usize, surface_gouge::SurfaceGouge)]>),
}

impl VerdictBlock {
    /// Optional hint for bounded stores. Keep these entries in spare
    /// space and evict them before complete judgements. Ignoring this
    /// hint affects reuse only. Every lookup still requires the exact key.
    pub fn is_opportunistic(&self) -> bool {
        matches!(self.0, Block::Distances(_))
    }

    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            + match &self.0 {
                Block::Distances(samples) => samples.bytes(),
                Block::Cells { runs, .. } => runs.bytes(),
                Block::Surface(points) => size_of_val(points.as_ref()),
            }
    }
}

/// A block judged by this judgement, under its name.
type Judged = ([u8; 32], Arc<VerdictBlock>);

/// A process-local, bounded store of verdicts and exact target samples.
/// Each kind has its own key space and shares the same byte budget.
/// A lookup must return only a block previously inserted under that key.
pub trait VerdictStore: Sync {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<VerdictBlock>>;
    fn insert(&self, key: [u8; 32], block: Arc<VerdictBlock>);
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
    stock: &SweptStock,
    canceled: &AtomicBool,
) -> Result<String, String> {
    let grid = stock.grid();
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
                let slot = indices[u] + grid.dims[u] * indices[v];
                if let Some(interval) =
                    stock.run_at(axis, slot, grid.coordinate(axis, indices[axis]))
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

impl Simulation {
    /// Closest point on the target mesh and its caller-supplied face ID.
    pub fn nearest_part_surface(&self, point: Point) -> Option<SurfaceHit> {
        self.part.as_ref()?.nearest_surface(point)
    }

    /// Test for a face-connected path of actual excess voxels within one
    /// native Z slice. Every sample must face +Z and share the caller's target
    /// face ID. The callback returns None outside the review scope, or Some
    /// with whether the point reaches existing evidence.
    pub fn leftover_slice_reaches(
        &self,
        start: Point,
        face: usize,
        radius: f64,
        evidence: impl Fn(Point, &SurfaceHit) -> Option<bool>,
        canceled: &AtomicBool,
    ) -> Result<bool, String> {
        if !radius.is_finite()
            || radius <= 0.0
            || (0..3).any(|axis| {
                !start[axis].is_finite()
                    || start[axis] < self.grid().min[axis]
                    || start[axis] >= self.grid().max[axis]
            })
        {
            return Ok(false);
        }
        let grid = self.grid();
        let [nx, ny, _] = grid.dims;
        let [x, y, z] = grid.coord_index(start);
        let mut seen = vec![false; nx * ny];
        let mut queue = VecDeque::from([[x, y]]);
        seen[x + nx * y] = true;
        while let Some([x, y]) = queue.pop_front() {
            check_canceled(canceled)?;
            let indices = [x, y, z];
            let point = grid.point(indices);
            if self.classes.at(grid.index(indices)) != LEFTOVER
                || (point[0] - start[0]).hypot(point[1] - start[1]) > radius
                || !self
                    .vertical_exposure(point)
                    .is_some_and(|[above, _]| above)
            {
                continue;
            }
            let Some(hit) = self
                .nearest_part_surface(point)
                .filter(|hit| hit.face == face)
            else {
                continue;
            };
            let Some(reaches) = evidence(point, &hit) else {
                continue;
            };
            if reaches {
                return Ok(true);
            }
            let neighbors = [
                x.checked_sub(1).map(|x| [x, y]),
                (x + 1 < nx).then_some([x + 1, y]),
                y.checked_sub(1).map(|y| [x, y]),
                (y + 1 < ny).then_some([x, y + 1]),
            ];
            for [x, y] in neighbors.into_iter().flatten() {
                if !std::mem::replace(&mut seen[x + nx * y], true) {
                    queue.push_back([x, y]);
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod library_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_reclassifies_deviation_at_its_own_voxel_centres() {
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
        let simulation =
            simulate_poses(&[], shape, &BTreeMap::new(), Some(&part), settings).unwrap();
        let volume = simulation.volume(64, 0.0);
        let n = volume.spec.dims.iter().product::<usize>();
        let class = &volume.bytes[3 * n..];
        assert_eq!(class[63], LEFTOVER);
        assert_eq!(class[62], STOCK);
    }
}
