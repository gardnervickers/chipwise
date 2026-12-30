//! Part-frame sweeps for planning, with exact continuation on the same lattice.
use super::*;
use crate::tool::{CircularRadius, Component};
use chipwise_geom::BoundaryBudget;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

// Planning has no dense part-classification lattice. Bound its three ray
// grids instead, including a thin blank that would pass a voxel-only limit.
const MAX_PLANNING_RAYS: usize = 2_000_000;

fn planning_rays([nx, ny, nz]: [usize; 3]) -> usize {
    nx * ny + ny * nz + nz * nx
}

/// The finest spacing, no finer than `requested`, at which a planning stock
/// of this shape fits the kernel's grid and ray budgets. It is `requested`
/// itself whenever that fits.
pub fn fitted_spacing(shape: StockShape, requested: f64) -> Result<f64, String> {
    if !requested.is_finite() || requested <= 0.0 {
        return Err("Stock spacing must be finite and positive".into());
    }
    let (min, max) = shape.bounds()?;
    let fits = |spacing: f64| {
        let cells = Grid::cells(min, max, spacing);
        cells.iter().all(|&n| n <= MAX_AXIS_CELLS) && planning_rays(cells) <= MAX_PLANNING_RAYS
    };
    if fits(requested) {
        return Ok(requested);
    }
    // Both budgets fall as the spacing grows. Start from their continuous
    // bounds and step up past the rounding of whole cells.
    let side: [f64; 3] = std::array::from_fn(|i| max[i] - min[i]);
    let longest = side.into_iter().fold(0.0, f64::max);
    let faces = side[0] * side[1] + side[1] * side[2] + side[2] * side[0];
    let mut spacing = requested
        .max(longest / MAX_AXIS_CELLS as f64)
        .max((faces / MAX_PLANNING_RAYS as f64).sqrt());
    for _ in 0..4096 {
        if fits(spacing) {
            return Ok(spacing);
        }
        spacing *= 1.0 + 1.0 / 1024.0;
    }
    Err("Stock bounds are not representable on the planning grid".into())
}

#[inline]
fn current_vote(ray: &Ray, coordinate: f64) -> Option<bool> {
    let source = match &ray.intervals {
        Archive::Plain(intervals) => match intervals.as_slice() {
            [] => None,
            [interval] => (coordinate >= interval.range.low
                && coordinate.partial_cmp(&interval.range.high)
                    != Some(std::cmp::Ordering::Greater))
            .then_some(interval.source),
            _ => ray.at(coordinate),
        },
        Archive::Contiguous { .. } => ray.at(coordinate),
    };
    source.map(|source| source == UNCUT)
}

mod boundary;
mod clearance;
mod read_tiles;
pub use read_tiles::RayTileReads;
mod cut_tiles;
pub use cut_tiles::{CutTileStats, CutTiles};
mod cutter_contact;
pub use cutter_contact::{CutterColumnAudit, CutterColumnVerdict, FlatCutterSweep};
mod columns;
mod engagement;
mod oriented;
mod reach;
mod sparse;
mod tiles;
pub use engagement::{CuttingReplay, EngagementReplay};
pub use oriented::OrientedBox;
pub use tiles::{RayChanges, TileStore};

/// Radial law of one axial slab. All dimensions are in millimetres.
#[derive(Clone, Copy, Debug)]
pub enum SlabRadius {
    /// Linear radius, including a cylinder when both endpoints are equal.
    Linear { low: f64, high: f64 },
    /// Positive radial branch of a circle centered on the tool axis.
    Sphere { radius: f64, center_z: f64 },
    /// Positive radial branch of an off-axis circle.
    Circular {
        /// Axial height of the meridian circle center.
        center_z: f64,
        /// Meridian circle radius.
        radius: f64,
        /// Actual cross-section radius at the lower cap.
        radius_at_low: f64,
    },
}

/// A filled axial slab in tip coordinates.
#[derive(Clone, Copy, Debug)]
pub struct ProfileSlab {
    pub z: [f64; 2],
    pub radius: SlabRadius,
    pub component: Component,
}

impl ProfileSlab {
    pub(crate) fn layer(self) -> Result<Layer, String> {
        let [low, high] = self.z;
        if !low.is_finite() || !high.is_finite() || low >= high || !(high - low).is_finite() {
            return Err("Invalid simulator slab height".into());
        }
        let (radius, max_radius) = match self.radius {
            SlabRadius::Linear { low: a, high: b }
                if a.is_finite() && b.is_finite() && a >= 0.0 && b >= 0.0 =>
            {
                let slope = (b - a) / (high - low);
                if !slope.is_finite() {
                    return Err("Invalid simulator slab slope".into());
                }
                (Radius::Linear { at_low: a, slope }, a.max(b))
            }
            SlabRadius::Sphere { radius, center_z }
                if radius.is_finite()
                    && radius > 0.0
                    && center_z.is_finite()
                    && (low - center_z).abs().max((high - center_z).abs())
                        <= radius + radius * 1e-12 =>
            {
                (
                    Radius::Sphere {
                        radius,
                        center: center_z,
                    },
                    radius,
                )
            }
            SlabRadius::Circular {
                center_z,
                radius,
                radius_at_low,
            } if center_z.is_finite()
                && radius.is_finite()
                && radius > 0.0
                && radius_at_low.is_finite()
                && radius_at_low >= 0.0
                && (low - center_z).abs().max((high - center_z).abs())
                    <= radius + radius * 1e-12 =>
            {
                let arc = CircularRadius::new(center_z, radius, low, radius_at_low);
                let max_radius = arc.at(center_z.clamp(low, high));
                if !max_radius.is_finite() || arc.at(high) < -1e-9 {
                    return Err("Invalid simulator circular slab radius".into());
                }
                (Radius::Circular(arc), max_radius)
            }
            _ => return Err("Invalid simulator slab radius".into()),
        };
        Ok(Layer {
            low,
            high,
            radius,
            max_radius,
            component: self.component,
        })
    }
}

/// A continued positional sweep and its incremental material removal.
pub struct PlanningSweep {
    /// Populated for consumers that registered sampled views on the predecessor.
    pub changed_tiles: Option<RayChanges>,
    pub stock: PlanningStock,
    pub collisions: Vec<Collision>,
    pub removed_mm3: f64,
    /// How many of the sweeps' rays were taken from an audited stock
    /// instead of swept (see [sweep_prepared_from]).
    pub adopted: usize,
}

/// Sweep profile slabs with the native pose interpolation and ray kernel.
/// With a previous state, retain its exact grid, initial votes and removal
/// timestamps. Collision reports describe only the appended moves.
/// No part classification is performed. Use [PlanningStock::mesh] for the boundary.
pub fn sweep(
    moves: &[PoseMove],
    shape: StockShape,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: Option<&PlanningStock>,
) -> Result<PlanningSweep, String> {
    sweep_with_cutting_inset(moves, shape, slabs, settings, previous, Some(0.0))
}

/// Continue a sweep with an inward margin for proving material removal from
/// lowered cutting motion. The margin accounts for any error between this
/// replay's profiles and moves and the committed cutting geometry. Use
/// `None` when the replay cannot certify an interior of its cutting sweep.
pub fn sweep_with_cutting_inset(
    moves: &[PoseMove],
    shape: StockShape,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: Option<&PlanningStock>,
    cutting_inset_mm: Option<f64>,
) -> Result<PlanningSweep, String> {
    sweep_continuation(
        moves,
        shape,
        None,
        slabs,
        settings,
        previous,
        cutting_inset_mm,
        None,
        None,
        None,
    )
}

/// Continue a private prepared audit snapshot using sparse ray updates.
/// The dense and sparse paths use the same exact ray solver and archive.
pub fn sweep_prepared_with_cutting_inset(
    moves: &[PoseMove],
    shape: StockShape,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: &PlanningStock,
    cutting_inset_mm: Option<f64>,
) -> Result<PlanningSweep, String> {
    sweep_continuation(
        moves,
        shape,
        None,
        slabs,
        settings,
        Some(previous),
        cutting_inset_mm,
        Some(None),
        None,
        None,
    )
}

/// [sweep_prepared_with_cutting_inset], taking from `tiles` each tile that
/// an earlier commit already cut from the same live material with the same
/// sweeps, and keeping there the tiles it sweeps.
pub fn sweep_prepared_reusing(
    moves: &[PoseMove],
    shape: StockShape,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: &PlanningStock,
    cutting_inset_mm: Option<f64>,
    tiles: &CutTiles,
) -> Result<PlanningSweep, String> {
    sweep_continuation(
        moves,
        shape,
        None,
        slabs,
        settings,
        Some(previous),
        cutting_inset_mm,
        Some(Some(tiles)),
        None,
        None,
    )
}

/// [sweep_prepared_reusing], or [sweep_prepared_with_cutting_inset]
/// without `tiles`, taking rays from `audited` instead of sweeping them
/// when the audit proves the same ordered prefix of removals from the
/// same predecessor. Extra audit sweeps may be omitted only if they own
/// no removal on any ray. The budgets of both streams must solve each
/// sweep as this one commit would. Only the sweeps after
/// those are solved, on `audited`'s rays. A ray's history then holds the
/// same removals, numbered by the same sweeps, as the sweep would leave.
/// Everything else, the recorded moves and their timing, the motion block,
/// the totals and the collisions, is this continuation's own. Otherwise all
/// the rays are swept.
#[allow(clippy::too_many_arguments)]
pub fn sweep_prepared_from(
    moves: &[PoseMove],
    shape: StockShape,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: &PlanningStock,
    cutting_inset_mm: Option<f64>,
    tiles: Option<&CutTiles>,
    audited: &PlanningStock,
) -> Result<PlanningSweep, String> {
    sweep_continuation(
        moves,
        shape,
        None,
        slabs,
        settings,
        Some(previous),
        cutting_inset_mm,
        Some(tiles),
        Some(audited),
        None,
    )
}

/// Continue a single-assembly path. The ray solver uses its ordinary
/// approximated layers, while continuous evidence keeps the original
/// meridian and roles. All moves use T1, including noncutting retraces
/// whose duplicate ray solve the caller omitted with a missing tool.
///
/// `motion_error_mm` gives the [chord, post] displacement bounds in mm,
/// independent of the meridian approximation. An unbounded error prevents
/// continuous evidence from being published for this successor.
#[allow(clippy::too_many_arguments)]
pub fn sweep_assembly(
    moves: &[PoseMove],
    shape: StockShape,
    assembly: &chipwise_cutter::Assembly,
    settings: Settings,
    previous: &PlanningStock,
    motion_error_mm: Option<[f64; 2]>,
    prepared: bool,
    tiles: Option<&CutTiles>,
    audited: Option<&PlanningStock>,
) -> Result<PlanningSweep, String> {
    if motion_error_mm
        .into_iter()
        .flatten()
        .any(|error| !error.is_finite() || error < 0.)
    {
        return Err("Planning motion error must be finite and nonnegative".into());
    }
    let tool = crate::tool::RevolvedTool::from(assembly);
    let (slabs, bound) = tool.slabs_with_bound().map_err(|e| e.to_string())?;
    sweep_continuation(
        moves,
        shape,
        None,
        &BTreeMap::from([(1, slabs)]),
        settings,
        Some(previous),
        motion_error_mm.map(|[chord, post]| chord + bound + post),
        (prepared || tiles.is_some() || audited.is_some()).then_some(tiles),
        audited,
        motion_error_mm.map(|[chord, post]| (&tool, chord + post)),
    )
}

/// Seed all three planning ray grids from a closed mesh in the part
/// frame. Later continuations inherit those rays on the same lattice.
pub fn mesh_blank(mesh: &PartMesh, settings: Settings) -> Result<PlanningStock, String> {
    let (min, max) = mesh.bounds();
    let blank = StockShape::Box { min, max };
    Ok(sweep_continuation(
        &[],
        blank,
        Some(mesh),
        &BTreeMap::new(),
        settings,
        None,
        None,
        None,
        None,
        None,
    )?
    .stock)
}

#[allow(clippy::too_many_arguments)]
fn sweep_continuation(
    moves: &[PoseMove],
    shape: StockShape,
    mesh: Option<&PartMesh>,
    slabs: &BTreeMap<u32, Vec<ProfileSlab>>,
    settings: Settings,
    previous: Option<&PlanningStock>,
    cutting_inset_mm: Option<f64>,
    // Present for a sparse continuation, with any tiles it may reuse.
    prepared: Option<Option<&CutTiles>>,
    // A stock a sparse continuation may take its rays from.
    audited: Option<&PlanningStock>,
    exact: Option<(&crate::tool::RevolvedTool, f64)>,
) -> Result<PlanningSweep, String> {
    if cutting_inset_mm.is_some_and(|inset| !inset.is_finite() || inset < 0.0) {
        return Err("Planning cutting inset must be finite and nonnegative".into());
    }
    let starts_as_uncut_box = previous.map_or(
        mesh.is_none() && matches!(shape, StockShape::Box { .. }),
        |stock| stock.uncut_box,
    );
    let prior_geometry = previous.and_then(|stock| stock.geometry.clone());
    let box_blank = previous.map_or(
        mesh.is_none() && matches!(shape, StockShape::Box { .. }),
        |stock| stock.box_blank,
    );
    let planning_predecessor = previous;
    let previous = previous.map(|stock| &stock.stock);
    let (min, max) = shape.bounds()?;
    let longest = (0..3).map(|i| max[i] - min[i]).fold(0.0, f64::max);
    let spacing = settings
        .spacing
        .unwrap_or_else(|| super::default_spacing(longest));
    let grid = Grid::with_pitch(min, max, spacing)?;
    if planning_rays(grid.dims) > MAX_PLANNING_RAYS {
        return Err(format!(
            "Stock at {spacing:.6} mm pitch exceeds the planning budget of {MAX_PLANNING_RAYS} dexel rays"
        ));
    }
    if !settings.finish_tolerance.is_finite() || settings.finish_tolerance < 0.0 {
        return Err("Finish tolerance must be finite and nonnegative".into());
    }
    let previous_sweeps = previous.map(|stock| &stock.sweeps);
    let previous_moves = previous.map(|stock| &stock.moves);
    if let Some(previous) = previous {
        if previous.grid.pitch != grid.pitch
            || previous.grid.dims != grid.dims
            || previous.grid.min != min
            || previous.grid.max != max
        {
            return Err("Planning continuation requires the same stock grid".into());
        }
        if let Some((first, last)) = moves.first().zip(previous.moves.last())
            && first.t0 < last.end_time()
        {
            return Err("Planning continuation precedes the previous sweep".into());
        }
    }
    let layers = slabs
        .iter()
        .map(|(&id, slabs)| {
            let layers = slabs
                .iter()
                .copied()
                .map(ProfileSlab::layer)
                .collect::<Result<Vec<_>, _>>()?;
            if layers.is_empty() || layers.windows(2).any(|pair| pair[0].high > pair[1].low) {
                return Err("Planning slabs must be nonempty and ordered without overlap".into());
            }
            Ok((id, layers))
        })
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    // Prepared replay times compilation as part of the stock view's sweep total.
    let profiling = prepared.is_none() && std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
    let start = profiling.then(std::time::Instant::now);
    let sweeps = pose::compile(moves, &layers, grid, &NEVER_CANCELED)
        .map_err(|error| error.describe(|index| (moves[index].op, moves[index].line)))?;
    if let Some(start) = start {
        eprintln!(
            "planning stock: {} moves compiled to {} slabs in {:.3} ms",
            moves.len(),
            sweeps.len(),
            start.elapsed().as_secs_f64() * 1000.0,
        );
    }
    let uncut_box = starts_as_uncut_box && sweeps.is_empty();
    let previous_sweep_count = previous_sweeps.map_or(0, ReplayVec::len);
    let previous_move_count = previous_moves.map_or(0, ReplayVec::len);
    if previous_sweep_count + sweeps.len() >= UNCUT as usize {
        return Err("Planning history exceeds the sweep index budget".into());
    }
    let offset = previous_sweep_count as u32;
    let mut totals = ReplayTotals {
        moves,
        sweeps: &sweeps,
        offset,
        grid,
        remaining_mm3: 0.0,
        removed_mm3: 0.0,
        collisions: BTreeMap::new(),
        reach: BTreeMap::new(),
    };
    let mut adopted = 0;
    let (rays, sparse_remaining) = if let Some(tiles) = prepared {
        let predecessor =
            planning_predecessor.ok_or("Prepared replay requires predecessor stock")?;
        let taken = audited.and_then(|a| a.cut_from(predecessor, moves.len(), &sweeps));
        let (rays, summary) = match taken {
            Some(prefix) => {
                adopted = prefix.covered;
                sparse::adopt_rays(predecessor, prefix, &mut totals)?
            }
            None => sparse::continue_rays(predecessor, &mut totals, tiles)?,
        };
        (rays, Some(summary))
    } else {
        // The axes read the same immutable input but own disjoint ray grids.
        // Leave aggregation in axis and ray order to preserve the exact sum,
        // collision tie-breaking, and the first error when several axes fail.
        let mut swept_rays = [Ok(Vec::new()), Ok(Vec::new()), Ok(Vec::new())];
        swept_rays
            .par_iter_mut()
            .enumerate()
            .for_each(|(axis, output)| {
                let initial = previous.map_or_else(
                    || {
                        mesh.map_or_else(
                            || {
                                shape
                                    .cylinder()
                                    .map_or(InitialStock::Box, InitialStock::Cylinder)
                            },
                            InitialStock::Mesh,
                        )
                    },
                    |stock| InitialStock::Continued(&stock.rays[axis]),
                );
                let start = std::time::Instant::now();
                *output = sweep_grid(
                    grid,
                    axis,
                    Range::new(min[axis], max[axis]),
                    initial,
                    &sweeps,
                    offset,
                    None,
                    &NEVER_CANCELED,
                    None,
                );
                if profiling && let Ok(output) = output {
                    eprintln!(
                        "planning stock: axis {axis}, {} rays swept in {:.3} ms",
                        output.len(),
                        start.elapsed().as_secs_f64() * 1000.0,
                    );
                }
            });
        let [x, y, z] = swept_rays;
        let dense = [x?, y?, z?];
        for (axis, rays) in dense.iter().enumerate() {
            for (index, ray) in rays.iter().enumerate() {
                totals.add_ray(axis, index, ray, true);
            }
        }
        let mut dense = dense.into_iter();
        let shared = std::array::from_fn(|axis| {
            ReplayVec::share(
                dense.next().expect("three ray grids"),
                previous.map(|stock| &stock.rays[axis]),
                |a, b| Arc::ptr_eq(&a.0, &b.0),
            )
        });
        (shared, None)
    };
    let ReplayTotals {
        remaining_mm3,
        removed_mm3,
        mut collisions,
        reach,
        ..
    } = totals;
    // The contact rule the full replay applies (see [super::CONTACT_NOISE_MM]).
    collisions.retain(|key, _| reach[key] >= super::CONTACT_NOISE_MM);
    let collisions: Vec<_> = collisions.into_values().collect();
    // Capture which parent views already exist exactly once. Another reader
    // can initialize a previously cold view at any time during this commit.
    // A cold child may rebuild independently without retaining its parent.
    // Continuation accepts numerically equal grids. Share derived bytes only
    // for identical grid bits, including the signs of zero at the origin.
    let view_parent = planning_predecessor.filter(|p| {
        let old = p.stock.grid;
        old.min.map(f64::to_bits) == grid.min.map(f64::to_bits)
            && old.max.map(f64::to_bits) == grid.max.map(f64::to_bits)
            && old.pitch.map(f64::to_bits) == grid.pitch.map(f64::to_bits)
    });
    let prior_hash = view_parent.and_then(|p| p.material_chunks.get());
    let prior_columns = std::array::from_fn(|axis| view_parent.and_then(|p| p.columns[axis].get()));
    let prior_mesh = view_parent.and_then(|p| {
        p.native_patches
            .get()
            .filter(|view| view.has_retained(p.stock.grid))
    });
    let track_planes =
        view_parent.is_some_and(|p| p.track_planes.load(std::sync::atomic::Ordering::Relaxed));
    let mut changed_tiles = None;
    let mut material_chunks = OnceLock::new();
    let mut columns = Default::default();
    let mut native_patches = OnceLock::new();
    if let Some(previous) = previous
        && (track_planes
            || prior_hash.is_some()
            || prior_columns.iter().any(Option::is_some)
            || prior_mesh.is_some())
    {
        let changes = tiles::RayChanges::between(
            previous,
            &rays,
            prior_hash.is_some(),
            prior_columns.map(|c| track_planes || c.is_some()),
            prior_mesh.is_some(),
        );
        if let Some(parent) = prior_hash {
            material_chunks = OnceLock::from(parent.successor(&changes));
        }
        columns = prior_columns
            .map(|p| p.map_or_else(OnceLock::new, |c| OnceLock::from(c.successor(&changes))));
        if let Some(parent) = prior_mesh {
            native_patches = OnceLock::from(parent.successor(&changes.mesh_layers));
        }
        if track_planes {
            changed_tiles = Some(changes);
        }
    }
    let stock = SweptStock {
        // Audit adoption changes only rays. Always bind evidence to this
        // commit's own predecessor, active tools, moves and error bound.
        proof: super::seed::planning(previous, shape, mesh, moves, slabs, cutting_inset_mm, exact),
        initial_shape: previous
            .map_or_else(|| mesh.is_none().then_some(shape), |old| old.initial_shape),
        replay_geometry: None,
        grid,
        rays,
        sweeps: ReplayVec::append(
            previous_sweeps,
            sweeps.into_iter().map(|mut sweep| {
                sweep.motion += previous_move_count;
                sweep
            }),
        ),
        moves: ReplayVec::append(previous_moves, moves.iter().map(recorded)),
        remaining_mm3,
    };
    let geometry = if moves.is_empty() {
        prior_geometry
    } else {
        Some(Arc::new(MotionBlock {
            previous: prior_geometry,
            moves: moves.to_vec(),
            layers,
            cutting_inset_mm: cutting_inset_mm.filter(|_| collisions.is_empty()),
            cutting_fingerprint: OnceLock::new(),
        }))
    };
    Ok(PlanningSweep {
        changed_tiles,
        stock: PlanningStock {
            stock,
            geometry,
            root: planning_predecessor.map_or_else(Arc::default, |p| p.root.clone()),
            box_blank,
            uncut_box,
            sparse_remaining,
            track_planes: Default::default(),
            material_chunks,
            columns,
            native_patches,
            native_triangles: OnceLock::new(),
            // Removing material cannot enlarge the envelope of uncut votes.
            radial_bound: view_parent.map_or_else(OnceLock::new, |p| p.radial_bound.clone()),
            native_patch_budget: planning_predecessor
                .map_or_else(Arc::default, |p| p.native_patch_budget.clone()),
            uncompressible: std::sync::atomic::AtomicBool::new(planning_predecessor.is_some_and(
                |stock| {
                    stock
                        .uncompressible
                        .load(std::sync::atomic::Ordering::Relaxed)
                },
            )),
        },
        removed_mm3,
        collisions,
        adopted,
    })
}

struct ReplayTotals<'a> {
    moves: &'a [PoseMove],
    sweeps: &'a [RecordedSweep],
    offset: u32,
    grid: Grid,
    remaining_mm3: f64,
    removed_mm3: f64,
    collisions: BTreeMap<(usize, Component), Collision>,
    /// The longest run of stock each contact removes along one ray.
    reach: BTreeMap<(usize, Component), f64>,
}

fn ray_area(grid: Grid, axis: usize) -> f64 {
    let (u, v) = axes(axis);
    grid.pitch[u] * grid.pitch[v] / 3.0
}

impl ReplayTotals<'_> {
    fn add_ray(&mut self, axis: usize, index: usize, ray: &Ray, sum_remaining: bool) {
        let counted: Vec<_> = self.counted(ray, sum_remaining).collect();
        self.add_intervals(axis, index, counted, sum_remaining);
    }

    /// The intervals of `ray` that [`ReplayTotals::add_intervals`] counts, in order.
    fn counted<'r>(
        &self,
        ray: &'r Ray,
        sum_remaining: bool,
    ) -> impl Iterator<Item = Interval> + use<'r> {
        let offset = self.offset;
        ray.intervals.filtered(move |source| {
            if source == UNCUT {
                sum_remaining
            } else {
                source >= offset
            }
        })
    }

    fn add_intervals(
        &mut self,
        axis: usize,
        index: usize,
        counted: impl IntoIterator<Item = Interval>,
        sum_remaining: bool,
    ) {
        let area = ray_area(self.grid, axis);
        let (u, _) = axes(axis);
        for interval in counted {
            if interval.source == UNCUT {
                if sum_remaining {
                    self.remaining_mm3 += (interval.range.high - interval.range.low) * area;
                }
                continue;
            }
            if interval.source < self.offset {
                continue;
            }
            let volume = (interval.range.high - interval.range.low) * area;
            self.removed_mm3 += volume;
            let record = &self.sweeps[(interval.source - self.offset) as usize];
            if !record.collision {
                continue;
            }
            let m = &self.moves[record.motion];
            let key = (record.motion, record.component);
            let longest = self.reach.entry(key).or_default();
            *longest = longest.max(interval.range.high - interval.range.low);
            let mut location = ray_point(
                self.grid,
                axis,
                index % self.grid.dims[u],
                index / self.grid.dims[u],
            );
            location[axis] = interval.range.low.midpoint(interval.range.high);
            let time = contact_time(record, &recorded(m), location);
            let collision = self.collisions.entry(key).or_insert(Collision {
                t: time,
                line: m.line,
                source: None,
                op: m.op,
                rotary: record.rotary,
                noncutting_feed: false,
                component: record.component,
                location,
                volume_mm3: 0.0,
            });
            collision.volume_mm3 += volume;
            if time < collision.t {
                collision.t = time;
                collision.location = location;
            }
        }
    }
}

fn recorded(movement: &PoseMove) -> RecordedMove {
    RecordedMove {
        op: movement.op,
        line: movement.line,
        source: None,
        noncutting_feed: false,
        timing: RecordedTiming::Linear {
            start: movement.t0,
            end: movement.t1,
        },
    }
}

/// Native rays plus removal history. This stock has no part deviation labels.
pub struct PlanningStock {
    stock: SweptStock,
    geometry: Option<Arc<MotionBlock>>,
    /// Shared by every stock continued from one blank, and by no other.
    /// With the motion blocks it names the stock a continuation started
    /// from (see [Self::cut_from]).
    root: Arc<Root>,
    box_blank: bool,
    uncut_box: bool,
    sparse_remaining: Option<sparse::Remaining>,
    /// Per axis, where along each column uncut material can be.
    columns: [OnceLock<columns::Columns>; 3],
    track_planes: std::sync::atomic::AtomicBool,
    material_chunks: OnceLock<tiles::MaterialChunks>,
    native_patches: OnceLock<boundary::NativePatches>,
    /// See [Self::native_boundary_triangles]. Kept even when the patch
    /// budget declines the slabs, so the count is contoured once.
    native_triangles: OnceLock<Option<usize>>,
    radial_bound: OnceLock<f64>,
    native_patch_budget: Arc<boundary::PatchBudget>,
    /// This stock, or one it was cut from, has too many changed slices for
    /// its boundary to be meshed on them. See [boundary::mesh].
    uncompressible: std::sync::atomic::AtomicBool,
}

struct MotionBlock {
    previous: Option<Arc<Self>>,
    moves: Vec<PoseMove>,
    layers: BTreeMap<u32, Vec<Layer>>,
    cutting_inset_mm: Option<f64>,
    cutting_fingerprint: OnceLock<[u8; 32]>,
}

/// The identity of a blank, by the address of its shared allocation.
#[derive(Default)]
struct Root;

impl Drop for MotionBlock {
    fn drop(&mut self) {
        let mut previous = self.previous.take();
        while let Some(mut block) = previous.and_then(Arc::into_inner) {
            previous = block.previous.take();
        }
    }
}

impl PlanningStock {
    /// A common root and the exact predecessor motion chain establish the
    /// starting rays. Only a prefix ending between moves is eligible, since
    /// a turn's last sweep can be recorded after the next move begins.
    fn cut_from(
        &self,
        previous: &PlanningStock,
        requested_moves: usize,
        sweeps: &[RecordedSweep],
    ) -> Option<sparse::AuditedPrefix> {
        let moves = self
            .stock
            .moves
            .len()
            .checked_sub(previous.stock.moves.len())?;
        if !Arc::ptr_eq(&self.root, &previous.root)
            || self.stock.grid.dims != previous.stock.grid.dims
            || moves > requested_moves
        {
            return None;
        }
        let covered = sweeps
            .iter()
            .position(|s| s.motion >= moves)
            .unwrap_or(sweeps.len());
        if covered == 0 || sweeps[covered..].iter().any(|s| s.motion < moves) {
            return None;
        }
        let mut block = self.geometry.as_ref();
        let mut counted = 0;
        while counted < moves {
            counted += block?.moves.len();
            block = block?.previous.as_ref();
        }
        let same_start = match (block, previous.geometry.as_ref()) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if counted != moves
            || !same_start
            || !super::solved_alike_in_runs(previous.stock.grid, sweeps)
        {
            return None;
        }
        sparse::audited_prefix(previous, self, &sweeps[..covered])
    }

    /// Ask the next continuation for its changed ray projections. A concurrent
    /// continuation that already started may return no delta; rebuild then.
    pub fn track_plane_tiles(&self) {
        self.track_planes
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Fingerprint the native material votes, independent of replay time,
    /// the tool that removed material, and first-removal provenance.
    pub fn material_fingerprint(&self) -> [u8; 32] {
        let sim = &self.stock;
        let grid = sim.grid;
        let mut hash = Sha256::new();
        for coord in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
            hash.update(coord.to_le_bytes());
        }
        for dim in grid.dims {
            hash.update((dim as u64).to_le_bytes());
        }
        hash.update([
            u8::from(self.box_blank),
            u8::from(self.uncut_box),
            u8::from(self.is_empty()),
        ]);
        self.material_chunks
            .get_or_init(|| tiles::MaterialChunks::new(sim))
            .finish(sim, hash)
    }

    /// Continuous evidence for the original material and full committed
    /// path, when supplied. Neither grid motion nor an empty grid proves it.
    pub fn proof(&self) -> Option<&super::proof::Prefix> {
        self.stock.proof()
    }

    /// Use this snapshot's final material to start an independent replay.
    pub fn simulation_transfer(&self, new_to_previous: Transform) -> Option<StockTransfer<'_>> {
        StockTransfer::new(&self.stock, new_to_previous)
    }

    /// Approximate bytes owned by the replay grids and flat motion history.
    pub fn estimated_bytes(&self) -> usize {
        let sim = &self.stock;
        sim.rays
            .iter()
            .map(|grid| grid.len() * size_of::<Ray>() + grid.iter().map(Ray::bytes).sum::<usize>())
            .sum::<usize>()
            + sim.sweeps.len() * size_of::<RecordedSweep>()
            + sim.moves.len() * size_of::<RecordedMove>()
    }

    /// Capacity of buffers owned directly by this state.
    pub fn grid_storage_bytes(&self) -> usize {
        let sim = &self.stock;
        sim.rays.iter().map(ReplayVec::private_bytes).sum::<usize>()
            + sim.sweeps.private_bytes()
            + sim.moves.private_bytes()
    }

    /// Visit shared allocations by address and estimated size. A false
    /// return skips the allocation's children, which are already accounted
    /// for by another owner.
    pub fn visit_shared_allocations(&self, visit: &mut impl FnMut(usize, usize) -> bool) {
        if let Some(proof) = self.proof() {
            proof.visit_shared_allocations(visit);
        }
        self.stock.sweeps.visit_shared(visit, |_, _| {});
        self.stock.moves.visit_shared(visit, |_, _| {});
        for grid in &self.stock.rays {
            grid.visit_shared(visit, |rays, visit| {
                let mut previous = None;
                for ray in rays {
                    let address = Arc::as_ptr(&ray.0) as usize;
                    // Long uncut runs use the same archive.
                    if previous != Some(address) {
                        visit(address, ray.bytes());
                        previous = Some(address);
                    }
                }
            });
        }
        let mut motion = self.geometry.as_ref();
        while let Some(block) = motion {
            let bytes = size_of::<MotionBlock>()
                + 2 * size_of::<usize>()
                + block.moves.capacity() * size_of::<PoseMove>()
                + block
                    .layers
                    .values()
                    .map(|layers| {
                        size_of::<(u32, Vec<Layer>)>() + layers.capacity() * size_of::<Layer>()
                    })
                    .sum::<usize>();
            if !visit(Arc::as_ptr(block) as usize, bytes) {
                break;
            }
            motion = block.previous.as_ref();
        }
    }

    pub fn sampling_grid(&self) -> SamplingGrid {
        self.stock.sampling_grid()
    }

    /// Whether the exported boundary is enclosed by the sampling grid.
    /// Test the contour coordinate arithmetic without constructing the mesh.
    pub fn boundary_within_grid(&self) -> bool {
        boundary::boundary_within_grid(&self.stock, self.box_blank)
    }

    pub fn remaining_mm3(&self) -> f64 {
        self.sparse_remaining
            .as_ref()
            .map_or(self.stock.remaining_mm3, |summary| {
                summary.volume(&self.stock)
            })
    }

    /// No sampled material remains. Sub-cell features can still be present.
    pub fn is_empty(&self) -> bool {
        self.sparse_remaining
            .as_ref()
            .map_or_else(|| self.remaining_mm3() == 0.0, |summary| summary.is_empty())
    }

    /// The least and greatest `direction · p` over sampled material, or
    /// `None` when no rays survive. Use [Self::proof] for continuous stock.
    ///
    /// A point's vote needs an uncut interval on at least one of its rays,
    /// and each ray speaks for its cell's cross-section. So every point of
    /// voted material lies in a box spanned by a cell's cross-section and the
    /// envelope of its ray's uncut intervals. The answer covers all those
    /// boxes. It is never narrower than the voted model. It is wider than the
    /// contoured boundary by up to a cell's cross-section, and wherever one
    /// ray keeps material that the votes of its cell remove.
    pub fn material_extent(&self, direction: Point) -> Option<[f64; 2]> {
        if self.is_empty() {
            return None;
        }
        let grid = self.stock.grid;
        // Along one axis, the least and greatest of `direction · p` over
        // the span from `low` to `high`.
        let span = |axis: usize, low: f64, high: f64| {
            let (a, b) = (direction[axis] * low, direction[axis] * high);
            [a.min(b), a.max(b)]
        };
        let mut extent = [f64::INFINITY, f64::NEG_INFINITY];
        for (axis, rays) in self.stock.rays.iter().enumerate() {
            let (u, v) = axes(axis);
            let cell = |along: usize, index: usize| {
                let low = grid.min[along] + grid.pitch[along] * index as f64;
                span(along, low, low + grid.pitch[along])
            };
            for (index, ray) in rays.iter().enumerate() {
                let Some(material) = ray.material else {
                    continue;
                };
                let along = span(axis, material.low, material.high);
                let (across_u, across_v) =
                    (cell(u, index % grid.dims[u]), cell(v, index / grid.dims[u]));
                extent[0] = extent[0].min(along[0] + across_u[0] + across_v[0]);
                extent[1] = extent[1].max(along[1] + across_u[1] + across_v[1]);
            }
        }
        (extent[0] <= extent[1]).then_some(extent)
    }

    /// Center of volume using the same three ray grids as the volume estimate.
    pub fn center_of_volume(&self) -> Option<Point> {
        let sim = &self.stock;
        let grid = sim.grid;
        let volume = self.remaining_mm3();
        if volume <= 0.0 {
            return None;
        }
        let mut moment = [0.0; 3];
        for (axis, rays) in sim.rays.iter().enumerate() {
            let (u, v) = axes(axis);
            let ray_area = grid.pitch[u] * grid.pitch[v] / 3.0;
            for (index, ray) in rays.iter().enumerate() {
                let mut location =
                    ray_point(grid, axis, index % grid.dims[u], index / grid.dims[u]);
                for interval in ray.intervals.iter().filter(|i| i.source == UNCUT) {
                    let range = interval.range;
                    location[axis] = range.low.midpoint(range.high);
                    let weight = (range.high - range.low) * ray_area;
                    for (moment, coordinate) in moment.iter_mut().zip(location) {
                        *moment += weight * coordinate;
                    }
                }
            }
        }
        Some(moment.map(|value| value / volume))
    }

    /// Bounds estimated from the surviving intervals along each dexel axis.
    /// This queries the replay directly, without rasterizing a stock mesh.
    pub fn material_extents(&self) -> Option<(Point, Point)> {
        self.material_extents_in([f64::NEG_INFINITY; 3], [f64::INFINITY; 3])
    }

    /// [Self::material_extents] of the stock inside a box. A ray counts when
    /// its line passes through the box, and contributes the part of its
    /// surviving intervals that lies inside. `None` when the rays along some
    /// axis find no stock there, as in a box thinner than the ray spacing.
    pub fn material_extents_in(&self, clip_min: Point, clip_max: Point) -> Option<(Point, Point)> {
        let grid = self.stock.grid;
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for (axis, rays) in self.stock.rays.iter().enumerate() {
            let (u, v) = axes(axis);
            for (index, ray) in rays.iter().enumerate() {
                let line = ray_point(grid, axis, index % grid.dims[u], index / grid.dims[u]);
                if [u, v]
                    .into_iter()
                    .any(|side| line[side] < clip_min[side] || line[side] > clip_max[side])
                {
                    continue;
                }
                for interval in ray
                    .intervals
                    .iter()
                    .filter(|interval| interval.source == UNCUT)
                {
                    let low = interval.range.low.max(clip_min[axis]);
                    let high = interval.range.high.min(clip_max[axis]);
                    if low < high {
                        min[axis] = min[axis].min(low);
                        max[axis] = max[axis].max(high);
                    }
                }
            }
            if min[axis] > max[axis] {
                return None;
            }
        }
        Some((min, max))
    }

    /// Sampled material vote. It can miss stock between rays.
    #[inline]
    pub fn contains(&self, point: Point, time: f64) -> bool {
        if time != f64::INFINITY {
            return self.stock.contains(point, time);
        }
        self.contains_current(point)
    }

    /// Fill one material vote per point, in order, for a common query time.
    pub fn contains_batch(&self, points: &[Point], time: f64, occupied: &mut [bool]) {
        assert_eq!(points.len(), occupied.len());
        if time == f64::INFINITY {
            for (&point, present) in points.iter().zip(occupied) {
                *present = self.contains_current(point);
            }
        } else {
            for (&point, present) in points.iter().zip(occupied) {
                *present = self.stock.contains(point, time);
            }
        }
    }

    #[inline]
    fn contains_current(&self, point: Point) -> bool {
        let grid = self.stock.grid;
        if (0..3)
            .any(|i| !point[i].is_finite() || point[i] < grid.min[i] || point[i] >= grid.max[i])
        {
            return false;
        }
        // Every ray of an uncut box spans the full grid interval. Any
        // point inside the half-open grid therefore has three uncut votes.
        if self.uncut_box {
            return true;
        }
        let [x, y, z] = grid.coord_index(point);
        let [nx, ny, nz] = grid.dims;
        let [x_rays, y_rays, z_rays] = &self.stock.rays;
        let first = current_vote(&x_rays[y + ny * z], point[0]);
        let second = current_vote(&y_rays[z + nz * x], point[1]);
        // Equal votes already settle both the presence and removal counts.
        if first == second {
            return first == Some(true);
        }
        let third = current_vote(&z_rays[x + nx * y], point[2]);
        if third == first || third == second {
            third == Some(true)
        } else {
            // One empty, one removed and one uncut ray give two present
            // rays and only one removal, which retains material.
            true
        }
    }

    /// Top along an arbitrary oriented line, in signed millimetres.
    pub fn height(&self, origin: Point, direction: Point) -> Result<Option<f64>, String> {
        if !origin.into_iter().all(f64::is_finite) {
            return Err("Invalid stock query origin".into());
        }
        if let Some(axis) = cartesian_axis(direction) {
            return Ok(self.cartesian_height(origin, axis, direction[axis].signum(), false));
        }
        self.stock.ray_top(origin, direction)
    }

    /// Whether stock stands beyond the origin along this line. Stock that
    /// only touches the origin's plane does not count.
    ///
    /// Along a grid axis this is exact on the ray through the origin's cell:
    /// a plane the stock was cut to has nothing above it, and a skim thinner
    /// than half a cell still does. The cross rays, which speak for a cell
    /// at its centre, decide only the cells wholly beyond the plane.
    pub fn has_material_above(&self, origin: Point, direction: Point) -> Result<bool, String> {
        if !origin.into_iter().all(f64::is_finite) {
            return Err("Invalid stock query origin".into());
        }
        if let Some(axis) = cartesian_axis(direction) {
            return Ok(self.cartesian_above(origin, axis, direction[axis].signum()));
        }
        let end = self.bar_exit(origin, direction).unwrap_or(f64::INFINITY);
        if end <= RAY_SNAP_MM {
            return Ok(false);
        }
        self.stock.ray_above(origin, direction, RAY_SNAP_MM, end)
    }

    fn cartesian_height(
        &self,
        origin: Point,
        axis: usize,
        sign: f64,
        above_plane: bool,
    ) -> Option<f64> {
        self.column_height(origin, axis, sign, above_plane, true)
    }

    /// [Self::cartesian_height]. With `skip_empty`, cells of the column no
    /// uncut interval reaches are not searched: they hold no material
    /// wherever in them the point is, so the answer is the same.
    fn column_height(
        &self,
        origin: Point,
        axis: usize,
        sign: f64,
        above_plane: bool,
        skip_empty: bool,
    ) -> Option<f64> {
        let sim = &self.stock;
        let grid = sim.grid;
        let (u, v) = axes(axis);
        if [u, v]
            .into_iter()
            .any(|i| origin[i] < grid.min[i] || origin[i] >= grid.max[i])
        {
            return None;
        }
        let indices = grid.coord_index(origin);
        let axial = &sim.rays[axis][indices[u] + grid.dims[u] * indices[v]];
        let upward = sign > 0.0;
        let len = grid.dims[axis];
        let increasing = if above_plane { upward } else { !upward };
        let cell_at = |i| if increasing { i } else { len - 1 - i };
        let boundary_at = |i| {
            if i == len {
                grid.max[axis]
            } else {
                grid.min[axis] + grid.pitch[axis] * i as f64
            }
        };
        let signed_height = |boundary| (boundary - origin[axis]) * sign;
        let outer_height = |cell| signed_height(boundary_at(cell + usize::from(upward)));

        // A section query only needs one occupied cell on or beyond its plane.
        // Search outwards from there and retain any cell that touches the plane,
        // comparing the same rounded boundaries as the full height query.
        let mut first = 0;
        if above_plane {
            first = cell_at(indices[axis]);
            while first > 0 && outer_height(cell_at(first - 1)) >= 0.0 {
                first -= 1;
            }
        }
        // The transverse axes of u and v are (v, axis) and (axis, u).
        let first_cross = &sim.rays[u];
        let second_cross = &sim.rays[v];
        let height_in_cell = |cell| {
            let outer = outer_height(cell);
            if above_plane && outer < 0.0 {
                return None;
            }
            let a = current_vote(&first_cross[indices[v] + grid.dims[v] * cell], origin[u]);
            let b = current_vote(&second_cross[cell + len * indices[u]], origin[v]);
            if a == b {
                return (a == Some(true)).then_some(outer);
            }
            let initial = usize::from(a.is_some()) + usize::from(b.is_some());
            let removed = usize::from(a == Some(false)) + usize::from(b == Some(false));
            let material = |source: Option<u32>| {
                initial + usize::from(source.is_some()) >= 2
                    && removed + usize::from(source.is_some_and(|s| s != UNCUT)) < 2
            };
            let low = boundary_at(cell);
            let high = boundary_at(cell + 1);
            let start = axial.intervals.partition_point(|i| i.range.high <= low);
            let end = axial.intervals.partition_point(|i| i.range.low < high);
            let mut boundary = if upward { high } else { low };
            for i in start..end {
                let index = if upward { end - 1 - (i - start) } else { i };
                let hit = axial.intervals.get(index).expect("indexed interval");
                let [near, far] = if upward {
                    [hit.range.high.min(high), hit.range.low.max(low)]
                } else {
                    [hit.range.low.max(low), hit.range.high.min(high)]
                };
                if (near != boundary && material(None))
                    || (near == boundary && material(Some(hit.source)))
                {
                    return Some(signed_height(boundary));
                }
                if material(Some(hit.source)) {
                    return Some(signed_height(near));
                }
                boundary = far;
            }
            (boundary != if upward { low } else { high } && material(None))
                .then(|| signed_height(boundary))
        };
        // The cross rays speak for a cell at its centre. In the cell the
        // plane passes through, that centre can lie on the wrong side of the
        // plane, or beyond a skin thinner than half a cell. There the ray
        // along the query axis is exact: it holds the stock's true extent
        // above the plane on its own line. The cross rays still say where
        // the stock ends sideways, as they do in a point's vote.
        let cross_votes = |cell: usize| {
            (
                current_vote(&first_cross[indices[v] + grid.dims[v] * cell], origin[u]),
                current_vote(&second_cross[cell + len * indices[u]], origin[v]),
            )
        };
        let standing_on_axis = |cell: usize| {
            let (low, high) = (boundary_at(cell), boundary_at(cell + 1));
            let beyond = if upward {
                Range::new(origin[axis] + RAY_SNAP_MM, high)
            } else {
                Range::new(low, origin[axis] - RAY_SNAP_MM)
            };
            if beyond.low >= beyond.high || !axial.has_material(beyond) {
                return false;
            }
            let mut votes = cross_votes(cell);
            // Removed at the centre says nothing of a skin that ends short
            // of it. The cell the skin stands on does.
            let toward_stock = if upward {
                cell.checked_sub(1)
            } else {
                (cell + 1 < len).then_some(cell + 1)
            };
            if votes == (Some(false), Some(false))
                && let Some(support) = toward_stock
            {
                votes = cross_votes(support);
            }
            // With the axial ray uncut, a point is stock unless both cross
            // rays agree that it is not.
            !(votes.0 == votes.1 && votes.0 != Some(true))
        };
        let mut searched = first..len;
        if skip_empty {
            let bounds = self.column_bounds(axis, [indices[u], indices[v]])?;
            let (low, high) = (bounds.low, bounds.high);
            let [low, high] = if increasing {
                [low, high]
            } else {
                [len - 1 - high, len - 1 - low]
            };
            searched = first.max(low)..(high + 1).max(first);
        }
        searched.find_map(|i| {
            let cell = cell_at(i);
            if !above_plane {
                return height_in_cell(cell);
            }
            let outer = outer_height(cell);
            if outer < 0.0 {
                return None;
            }
            let near = signed_height(boundary_at(cell + usize::from(!upward)));
            if near > 0.0 {
                // Wholly beyond the plane: the cell's own vote.
                return height_in_cell(cell).filter(|&height| height >= 0.0);
            }
            if standing_on_axis(cell) {
                return Some(outer);
            }
            let centre = signed_height(boundary_at(cell).midpoint(boundary_at(cell + 1)));
            (centre > 0.0)
                .then(|| height_in_cell(cell))
                .flatten()
                .filter(|&height| height >= 0.0)
        })
    }

    /// Test whether the open box is empty in the ray-vote model. This
    /// cannot certify continuous clearance. For a rectangular blank,
    /// two projections without an uncut interval prove two removed votes
    /// everywhere in the query. For other blanks, where absent votes can
    /// coexist with removed votes, check all three projections.
    pub fn excludes_box(&self, min: Point, max: Point) -> bool {
        let sim = &self.stock;
        let grid = sim.grid;
        if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] >= max[i]) {
            return false;
        }
        if (0..3).any(|i| min[i] >= grid.max[i] || max[i] <= grid.min[i]) {
            return true;
        }
        let first = grid.coord_index(min);
        let last = grid.coord_index(max);
        let mut needed = if self.box_blank { 2 } else { 3 };
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let range = Range::new(min[axis], max[axis]);
            let small_projection = (last[u] - first[u] + 1) * (last[v] - first[v] + 1) <= 4096;
            if small_projection
                && (first[v]..=last[v]).all(|y| {
                    (first[u]..=last[u])
                        .all(|x| !sim.rays[axis][x + y * grid.dims[u]].has_material(range))
                })
            {
                needed -= 1;
                if needed == 0 {
                    return true;
                }
            } else if needed > 2 - axis {
                return false;
            }
        }
        false
    }

    /// Surface of final stock on the native voxel-centre lattice, without
    /// part/deviation labels. Returns an error if the boundary would exceed
    /// the planning mesh budget.
    pub fn mesh(&self) -> Result<StockMesh, BoundaryBudget> {
        self.mesh_with_stop(&|| false).expect("no cancellation")
    }

    /// As [Self::mesh], with cooperative interruption during native contouring.
    /// A stopped build returns no result, distinct from a budget error or empty mesh.
    pub fn mesh_until(
        &self,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> Option<Result<StockMesh, BoundaryBudget>> {
        self.mesh_with_stop(&|| canceled.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn mesh_with_stop(
        &self,
        stopped: &(impl Fn() -> bool + Sync),
    ) -> Option<Result<StockMesh, BoundaryBudget>> {
        if stopped() {
            return None;
        }
        let mesh = if self.is_empty() {
            Ok(StockMesh::default())
        } else {
            boundary::mesh_until(self, stopped)?
        };
        (!stopped()).then_some(mesh)
    }

    /// The triangle count of [Self::mesh] when it is the contour of the
    /// native lattice. Then each of its triangles, with its coordinates and
    /// its place relative to the others, depends only on the rays through
    /// the corners of its cell, so a read of the boundary near a box depends
    /// on the rays a cell beyond it. `None` for an empty stock and for every
    /// other boundary: the faced box, a compressed or coarse contour or one
    /// past its budget. Contours only the slabs this stock has not kept,
    /// and only once.
    pub fn native_boundary_triangles(&self) -> Option<usize> {
        *self
            .native_triangles
            .get_or_init(|| boundary::native_triangles(self))
    }

    /// Build a spatial index over the commanded envelopes retained by this
    /// snapshot. The point query uses actual sweep geometry, without dexel
    /// projection. Rapids and non-cutting layers participate in removal.
    pub fn engagement_replay(&self) -> EngagementReplay {
        EngagementReplay::new(self)
    }

    /// Index prior fixed-axis cylinder cuts for conservative box clearance.
    pub fn cutting_replay(&self) -> CuttingReplay {
        CuttingReplay::new(self)
    }
}

/// One ray's current material for [PlanningStock::material_fingerprint]:
/// its cached envelope, then its live and removed runs.
fn hash_ray(hash: &mut Sha256, ray: &Ray) {
    if let Some(material) = ray.material {
        hash.update([1]);
        hash.update(material.low.to_le_bytes());
        hash.update(material.high.to_le_bytes());
    } else {
        hash.update([0]);
    }
    for (range, live) in material_runs(ray) {
        hash.update([if live { 1 } else { 2 }]);
        hash.update(range.low.to_le_bytes());
        hash.update(range.high.to_le_bytes());
    }
    hash.update([0]);
}

/// A ray's live and removed runs, whichever sweeps removed them: adjacent
/// intervals of one kind joined.
fn material_runs(ray: &Ray) -> impl Iterator<Item = (Range, bool)> + '_ {
    let mut intervals = ray.intervals.iter().peekable();
    std::iter::from_fn(move || {
        let first = intervals.next()?;
        let live = first.source == UNCUT;
        let mut range = first.range;
        while let Some(next) =
            intervals.next_if(|next| (next.source == UNCUT) == live && range.high == next.range.low)
        {
            range.high = next.range.high;
        }
        Some((range, live))
    })
}

/// Whether two rays hold the same material as [hash_ray] names it.
fn same_material(a: &Ray, b: &Ray) -> bool {
    let bits = |(range, live): (Range, bool)| (range.low.to_bits(), range.high.to_bits(), live);
    Arc::ptr_eq(&a.0, &b.0)
        || (a.material_key() == b.material_key()
            && material_runs(a).map(bits).eq(material_runs(b).map(bits)))
}

/// The grid axis a unit direction runs along, when it does to within
/// rounding. A chart turned a quarter turn about a grid axis carries its
/// normal on another grid axis only up to the rounding of the turn, about
/// 1e-16 off; reading along the grid axis there differs by no more than
/// that times the distance read.
fn cartesian_axis(direction: Point) -> Option<usize> {
    const ROUNDING: f64 = 1e-12;
    (0..3).find(|&axis| {
        let (u, v) = axes(axis);
        (direction[axis].abs() - 1.0).abs() <= ROUNDING
            && direction[u].abs() <= ROUNDING
            && direction[v].abs() <= ROUNDING
    })
}

#[cfg(test)]
mod fitted_spacing_tests {
    use super::*;

    fn plate(x: f64, y: f64, z: f64) -> StockShape {
        StockShape::Box {
            min: [0.0; 3],
            max: [x, y, z],
        }
    }

    #[test]
    fn a_spacing_that_fits_is_kept() {
        assert_eq!(fitted_spacing(plate(100.0, 80.0, 20.0), 0.14), Ok(0.14));
    }

    #[test]
    fn a_long_blank_is_limited_by_cells_along_its_length() {
        let shape = plate(400.0, 20.0, 10.0);
        let spacing = fitted_spacing(shape, 0.14).unwrap();
        assert!(spacing >= 400.0 / 2048.0 && spacing < 400.0 / 2048.0 * 1.01);
        assert!(sweep(&[], shape, &BTreeMap::new(), settings(spacing), None).is_ok());
        assert!(sweep(&[], shape, &BTreeMap::new(), settings(spacing * 0.99), None).is_err());
    }

    #[test]
    fn a_wide_blank_is_limited_by_its_ray_count() {
        let shape = plate(300.0, 280.0, 100.0);
        let spacing = fitted_spacing(shape, 0.14).unwrap();
        // Finer than the cell limit alone would allow.
        assert!(spacing > 300.0 / 2048.0 * 1.5, "{spacing}");
        assert!(sweep(&[], shape, &BTreeMap::new(), settings(spacing), None).is_ok());
        assert!(sweep(&[], shape, &BTreeMap::new(), settings(spacing * 0.98), None).is_err());
    }

    fn settings(spacing: f64) -> Settings {
        Settings {
            spacing: Some(spacing),
            ..Settings::default()
        }
    }
}

#[cfg(test)]
mod extent_tests {
    use super::*;

    /// The material fingerprint hashes rays in parallel chunks, and does not
    /// depend on the thread count.
    #[test]
    fn the_material_fingerprint_does_not_depend_on_the_thread_count() {
        let fingerprint = |threads: usize| {
            // Each pool starts with cold leaves, so the second run actually
            // tests construction under its own scheduling.
            let stock = reach::tests::cut_box();
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| stock.material_fingerprint())
        };
        assert_eq!(fingerprint(1), fingerprint(5));
    }

    /// A direction a quarter turn leaves within rounding of a grid axis is
    /// read along that axis: the same heights as the exact axis.
    #[test]
    fn a_direction_within_rounding_of_a_grid_axis_reads_along_it() {
        let stock = reach::tests::cut_box();
        let turned = |axis: usize, sign: f64| {
            let mut direction = [6.123233995736766e-17; 3];
            direction[axis] = sign;
            direction
        };
        let mut seed = 0x0dd_ba11_u64;
        let mut random = |low: f64, high: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            low + (high - low) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        for _ in 0..2000 {
            let origin = [random(-4.5, 4.5), random(-3.5, 3.5), random(-2.5, 2.5)];
            for axis in 0..3 {
                for sign in [1.0, -1.0] {
                    let mut exact = [0.0; 3];
                    exact[axis] = sign;
                    let near = turned(axis, sign);
                    assert_eq!(
                        stock.height(origin, near).unwrap().map(f64::to_bits),
                        stock.height(origin, exact).unwrap().map(f64::to_bits)
                    );
                    assert_eq!(
                        stock.has_material_above(origin, near).unwrap(),
                        stock.has_material_above(origin, exact).unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn the_material_extent_covers_the_material_and_stays_near_its_boundary() {
        let stock = reach::tests::cut_box();
        let pitch = stock.stock.grid.pitch;
        let diagonal = pitch.iter().map(|p| p * p).sum::<f64>().sqrt();
        let (vertices, _, _) = stock.mesh().unwrap();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = |low: f64, high: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            low + (high - low) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let points: Vec<Point> = (0..20_000)
            .map(|_| [random(-4.5, 4.5), random(-3.5, 3.5), random(-2.5, 2.5)])
            .filter(|&point| stock.contains(point, f64::INFINITY))
            .collect();
        assert!(points.len() > 5000, "{} points of material", points.len());
        let mut directions = vec![[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];
        directions.extend((0..20).map(|_| {
            let d = [random(-1.0, 1.0), random(-1.0, 1.0), random(-1.0, 1.0)];
            let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
            d.map(|c| c / length)
        }));
        for direction in directions {
            let [low, high] = stock.material_extent(direction).unwrap();
            let dot = |p: [f64; 3]| (0..3).map(|i| direction[i] * p[i]).sum::<f64>();
            for &point in &points {
                assert!(
                    (low..=high).contains(&dot(point)),
                    "{point:?} along {direction:?}"
                );
            }
            let along = vertices.iter().map(|v| dot(v.map(f64::from)));
            let mesh = along.fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], at| {
                [a.min(at), b.max(at)]
            });
            assert!(
                low <= mesh[0] + 1e-4 && high >= mesh[1] - 1e-4,
                "{direction:?}: {low} {high} round the boundary's {mesh:?}"
            );
            assert!(
                low >= mesh[0] - diagonal && high <= mesh[1] + diagonal,
                "{direction:?}: {low} {high} beyond the boundary's {mesh:?}"
            );
        }
        let empty = cut_box_emptied();
        assert_eq!(empty.material_extent([0.0, 0.0, 1.0]), None);
    }

    fn cut_box_emptied() -> PlanningStock {
        let shape = StockShape::Box {
            min: [-1.0; 3],
            max: [1.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.5),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 5.0],
                radius: SlabRadius::Linear {
                    low: 4.0,
                    high: 4.0,
                },
                component: Component::Cutter,
            }],
        )]);
        let pose = |x| Pose {
            tip: [x, 0.0, -2.0],
            axis: [0.0, 0.0, 1.0],
        };
        let motion = PoseMove {
            from: pose(-1.0),
            to: pose(1.0),
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0: 0.0,
            t1: 1.0,
        };
        sweep(&[motion], shape, &slabs, settings, None)
            .unwrap()
            .stock
    }
}

#[cfg(test)]
mod contains_tests {
    use super::*;

    #[test]
    fn material_fingerprint_tracks_cut_location_independently_of_replay_timing() {
        let shape = StockShape::Box {
            min: [-2.; 3],
            max: [2.; 3],
        };
        let settings = Settings {
            spacing: Some(0.5),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0., 2.],
                radius: SlabRadius::Linear {
                    low: 0.75,
                    high: 0.75,
                },
                component: Component::Cutter,
            }],
        )]);
        let cut = |y, time| PoseMove {
            from: Pose {
                tip: [-1., y, -1.],
                axis: [0., 0., 1.],
            },
            to: Pose {
                tip: [1., y, -1.],
                axis: [0., 0., 1.],
            },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0: 0.,
            t1: time,
        };
        let run = |motion| {
            sweep(&[motion], shape, &slabs, settings, None)
                .unwrap()
                .stock
        };
        let left = run(cut(-1., 1.));
        let slower = run(cut(-1., 3.));
        let right = run(cut(1., 1.));
        assert_eq!(left.material_fingerprint(), slower.material_fingerprint());
        assert_eq!(left.remaining_mm3(), right.remaining_mm3());
        assert_ne!(left.material_fingerprint(), right.material_fingerprint());
    }

    #[test]
    fn cutting_fingerprint_tracks_lateral_clearance_evidence() {
        let shape = StockShape::Box {
            min: [-2.0; 3],
            max: [2.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.5),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 2.0],
                radius: SlabRadius::Linear {
                    low: 0.75,
                    high: 0.75,
                },
                component: Component::Cutter,
            }],
        )]);
        let cut = |from, to, t0, t1| PoseMove {
            from: Pose {
                tip: from,
                axis: [0.0, 0.0, 1.0],
            },
            to: Pose {
                tip: to,
                axis: [0.0, 0.0, 1.0],
            },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0,
            t1,
        };
        let run = |motion, previous, inset| {
            sweep_with_cutting_inset(&[motion], shape, &slabs, settings, previous, Some(inset))
                .unwrap()
                .stock
        };
        let lateral = cut([-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], 0.0, 1.0);
        let before = run(lateral, None, 0.01);
        let axial = cut([0.0, 1.0, 2.0], [0.0, 1.0, -1.0], 1.0, 2.0);
        let after = run(axial, Some(&before), 0.02);
        assert_ne!(before.material_fingerprint(), after.material_fingerprint());
        assert_eq!(before.cutting_fingerprint(), after.cutting_fingerprint());
        let evidence = after.cutting_replay();
        assert!(evidence.covers_box([-0.1, -1.1, -0.1], [0.1, -0.9, 0.1]));
        assert!(!evidence.covers_box([-0.1, 0.9, -0.1], [0.1, 1.1, 0.1]));
        // A box's corners prove what the box does.
        let corners = |min: Point, max: Point| -> [Point; 8] {
            std::array::from_fn(|c| std::array::from_fn(|a| [min[a], max[a]][c >> a & 1]))
        };
        for (min, max) in [
            ([-0.1, -1.1, -0.1], [0.1, -0.9, 0.1]),
            ([-0.1, 0.9, -0.1], [0.1, 1.1, 0.1]),
            ([1.5, -1.1, -0.1], [1.9, -0.9, 0.1]),
        ] {
            assert_eq!(
                evidence.covers_hull(&corners(min, max)),
                evidence.covers_box(min, max)
            );
        }
        // A thin prism along a chord of the cut's round end, between the
        // directions 30 and 60 degrees round, 0.70 and 0.68 from its centre,
        // is inside the cut though its box is not; pushed to 0.80 it is not.
        let chord = |out: f64| -> [Point; 8] {
            let (long, short) = (0.75f64.sqrt(), 0.5);
            std::array::from_fn(|c| {
                let [x, y] = [[long, short], [short, long]][c & 1];
                let radius = [out, 0.68][c >> 1 & 1];
                let z = [0.0, 0.5][c >> 2 & 1];
                [1.0 + radius * x, -1.0 + radius * y, z]
            })
        };
        let hull = chord(0.70);
        let low = std::array::from_fn(|a| hull.iter().map(|p| p[a]).fold(f64::MAX, f64::min));
        let high = std::array::from_fn(|a| hull.iter().map(|p| p[a]).fold(f64::MIN, f64::max));
        assert!(evidence.covers_hull(&hull));
        assert!(!evidence.covers_box(low, high));
        assert!(!evidence.covers_hull(&chord(0.80)));

        let slower = run(PoseMove { t1: 3.0, ..lateral }, None, 0.01);
        let shifted = run(
            cut([-0.8, -1.0, -1.0], [1.2, -1.0, -1.0], 0.0, 1.0),
            None,
            0.01,
        );
        let inset = run(lateral, None, 0.05);
        assert_eq!(before.cutting_fingerprint(), slower.cutting_fingerprint());
        assert_ne!(before.cutting_fingerprint(), shifted.cutting_fingerprint());
        assert_ne!(before.cutting_fingerprint(), inset.cutting_fingerprint());
        assert_eq!(before.material_fingerprint(), inset.material_fingerprint());
    }

    /// #531: the planning replay keeps a contact by the full replay's rule.
    /// A cut along X leaves a wall at y = -0.35, between the rays; a rapid
    /// beside it, set `into` the wall, removes a slab that thick, which
    /// the rays across it read. Retracing the cut or half a micrometre in
    /// is under what the replay resolves; five micrometres is a contact.
    #[test]
    fn a_planning_contact_is_kept_by_the_full_replay_noise_rule() {
        let shape = StockShape::Box {
            min: [-2.0; 3],
            max: [2.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.5),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 2.0],
                radius: SlabRadius::Linear {
                    low: 0.75,
                    high: 0.75,
                },
                component: Component::Cutter,
            }],
        )]);
        let motion = |y: f64, rapid, t0| PoseMove {
            from: Pose {
                tip: [-1.0, y, -1.0],
                axis: [0.0, 0.0, 1.0],
            },
            to: Pose {
                tip: [1.0, y, -1.0],
                axis: [0.0, 0.0, 1.0],
            },
            rapid,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0,
            t1: t0 + 1.0,
        };
        let contacts = |into: f64| {
            let moves = [motion(-1.1, false, 0.0), motion(-1.1 + into, true, 1.0)];
            sweep(&moves, shape, &slabs, settings, None)
                .unwrap()
                .collisions
                .len()
        };
        // A rapid back along the cut itself.
        assert_eq!(contacts(0.0), 0);
        assert_eq!(contacts(0.5e-3), 0);
        assert_eq!(contacts(5e-3), 1);
    }

    fn shapes() -> [StockShape; 2] {
        [
            StockShape::Box {
                min: [-2.0; 3],
                max: [2.0; 3],
            },
            StockShape::Cylinder {
                start: [0.0, 0.0, -2.0],
                end: [0.0, 0.0, 2.0],
                radius: 2.0,
            },
        ]
    }

    fn snapshots(shape: StockShape) -> [PlanningStock; 2] {
        snapshots_at(shape, 0.5)
    }

    fn snapshots_at(shape: StockShape, spacing: f64) -> [PlanningStock; 2] {
        let settings = Settings {
            spacing: Some(spacing),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 2.0],
                radius: SlabRadius::Linear {
                    low: 0.75,
                    high: 0.75,
                },
                component: Component::Cutter,
            }],
        )]);
        let cut = PoseMove {
            from: Pose {
                tip: [-1.0, 0.0, -1.0],
                axis: [0.0, 0.0, 1.0],
            },
            to: Pose {
                tip: [1.0, 0.0, -1.0],
                axis: [0.0, 0.0, 1.0],
            },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0: 0.0,
            t1: 1.0,
        };
        let uncut = sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let cut = sweep(&[cut], shape, &slabs, settings, Some(&uncut))
            .unwrap()
            .stock;
        [uncut, cut]
    }

    fn coordinates() -> impl Iterator<Item = f64> {
        (-8..=8).flat_map(|i| {
            let point = f64::from(i) * 0.25;
            [point.next_down(), point, point.next_up()]
        })
    }

    #[test]
    fn snapshot_votes_match_simulation_on_box_cylinder_and_cut_boundaries() {
        let boundaries: Vec<_> = [f64::NAN, f64::NEG_INFINITY, f64::INFINITY]
            .into_iter()
            .chain(coordinates())
            .chain([-0.0])
            .collect();
        for shape in shapes() {
            for stock in snapshots(shape) {
                for (i, &x) in boundaries.iter().enumerate() {
                    for (j, &y) in boundaries.iter().enumerate() {
                        let point = [x, y, boundaries[(i * 17 + j * 19) % boundaries.len()]];
                        assert_eq!(
                            stock.contains(point, f64::INFINITY),
                            stock.stock.contains(point, f64::INFINITY),
                            "{point:?} for {shape:?}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn outward_walk_matches_all_cells_after_cut_and_across_flank() {
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let mut start = [0.; 3];
            start[axis] = 2.;
            let mut end = start;
            end[axis] = -2.;
            let shape = StockShape::Cylinder {
                start,
                end,
                radius: 2.,
            };
            for stock in snapshots_at(shape, 0.1) {
                let mut shortened = 0;
                let mut skipped = 0;
                let mut retained = 0;
                let mut full = 0;
                for i in -8..=8 {
                    for j in -8..=8 {
                        let mut origin = [0.; 3];
                        origin[u] = (f64::from(i) * 0.25).next_up();
                        origin[v] = (f64::from(j) * 0.25).next_down();
                        for d in [
                            [0.6, 0.8, 0.],
                            [-1., 1., -1.],
                            [1e-12, 1., -1.],
                            [1., 0., 1.],
                        ] {
                            let direction = [d[axis], d[u], d[v]];
                            let expected = stock
                                .stock
                                .ray_above(origin, direction, RAY_SNAP_MM, f64::INFINITY)
                                .unwrap();
                            assert_eq!(
                                stock.has_material_above(origin, direction).unwrap(),
                                expected,
                                "{axis} {origin:?} {direction:?}"
                            );
                            match stock.bar_exit(origin, direction) {
                                None => full += 1,
                                Some(exit) if exit <= 0. => skipped += 1,
                                Some(exit) if exit < 2. => {
                                    shortened += 1;
                                    retained += usize::from(expected);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                assert!(shortened > 0 && retained > 0 && full > 0);
                assert!(skipped > 0);
                assert!(stock.bar_exit([3.; 3], [1., 1., 1.]).is_none());
                assert!(
                    stock
                        .has_material_above([1.; 3], [f64::NAN, 1., 1.])
                        .is_err()
                );
            }
        }
    }

    /// Away from the cell the plane passes through, where the axial ray is
    /// read directly, stock stands above a point exactly when the full
    /// height query finds stock beyond it.
    #[test]
    fn stock_above_matches_full_height_on_both_sides_of_cell_boundaries() {
        let points: Vec<_> = coordinates().collect();
        let directions = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.8, 0.0],
            [-1.0, -1.0, -1.0],
            [0.0, -8.0, 15.0],
            [1.0, 1e-12, -1.0],
        ];
        for shape in shapes() {
            for stock in snapshots(shape) {
                for (i, &x) in points.iter().enumerate() {
                    for (j, &y) in points.iter().enumerate() {
                        let point = [x, y, points[(i * 17 + j * 19) % points.len()]];
                        for direction in directions {
                            let expected = stock.height(point, direction).unwrap();
                            assert_eq!(
                                stock.has_material_above(point, direction).unwrap(),
                                expected.is_some_and(|z| z > RAY_SNAP_MM),
                                "{point:?} toward {direction:?} in {shape:?}, height {expected:?}",
                            );
                        }
                    }
                }
            }
        }
    }
}
