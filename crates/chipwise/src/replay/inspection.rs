//! On-demand display samples from the original playback.

use super::{Frame, Playback, PlaybackHandover, ReplayError, StockShape, sweeps};
use chipwise_dexel::stock::{Grid, Material, StockTransfer, StockWindow, SweptStock};
use chipwise_geom::array::{Point, add, dot, normalize, scale};
use chipwise_kinematics::Transform;
use chipwise_sim::verdict::{InspectionBudget, sweep_inspection_with_budget_until};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

const SIZE: usize = 256;
const CELLS: usize = 64;
const MAX_MOVES: usize = 131_072;

struct InspectionResources {
    sweep: InspectionBudget,
    moves_left: usize,
}

impl InspectionResources {
    fn new(sweep: InspectionBudget) -> Self {
        Self {
            sweep,
            moves_left: MAX_MOVES,
        }
    }
}

/// A local replay must start with the actual blank. A completed coarse
/// volume cannot tell us whether a fine feature survived an earlier setup.
/// Keep no extra owners of either the large playbacks or their volumes.
pub(super) enum Source {
    Blank(StockShape),
    Remount(Weak<Playback>, Transform),
}

impl Source {
    pub(super) fn blank(shape: StockShape, frame: Frame, inherited: bool) -> Option<Self> {
        // The playback cylinder already carries its actual work-frame axis.
        // A tilted box, however, was represented by its enclosing bounds.
        let exact = match shape {
            StockShape::Cylinder { .. } => true,
            StockShape::Box { .. } => frame
                .rows
                .iter()
                .flatten()
                .all(|v| *v == 0. || v.abs() == 1.),
        };
        (!inherited && exact).then_some(Self::Blank(shape))
    }

    pub(super) fn remount(prior: &Arc<Playback>, transform: Transform) -> Option<Self> {
        // StockTransfer already verified rigidity.
        StockWindow::supports_remount(transform)
            .then(|| Self::Remount(Arc::downgrade(prior), transform))
    }
}

/// The horizontal and vertical directions of a section, in setup work coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionPlane {
    Xy,
    Xz,
    Yz,
}

impl SectionPlane {
    fn axes(self) -> [usize; 3] {
        match self {
            Self::Xy => [0, 1, 2],
            Self::Xz => [0, 2, 1],
            Self::Yz => [1, 2, 0],
        }
    }
}

/// Square masks sampled at pixel centres, left to right from the bottom row.
#[derive(Debug)]
pub struct StockSection {
    /// Number of pixels on each side.
    pub size: usize,
    /// Actual X, Y and Z dexel pitches of the local replay, in mm.
    pub pitch_mm: [f64; 3],
    /// Air (0) or remaining stock (1).
    pub stock: Vec<u8>,
    /// Operation index in [Playback::ops] responsible for removal in this
    /// setup. None for remaining material, incoming air, non-cutting contacts
    /// and unassigned moves.
    pub removed_by: Vec<Option<usize>>,
    /// Outside (0), inside (1), or unresolved mesh parity (2).
    pub target: Vec<u8>,
}

/// Display samples on a ray from the picked nominal surface into free space.
#[derive(Debug, PartialEq)]
pub enum SurfaceStock {
    /// Midpoint between the last occupied sample and the first free sample.
    Estimated(f64),
    /// The first outward sample had no stock.
    NoneDetected,
    /// All samples through the inspection reach had stock.
    AtLimit,
    /// A second nominal surface or unresolved mesh parity interrupts the ray.
    TargetBoundary,
    /// The pick does not identify a single outward side of the target mesh.
    UnresolvedSurface,
}

#[derive(Debug)]
pub struct SurfaceInspection {
    /// Observable outcome for this sampling ray.
    pub stock: SurfaceStock,
    /// The replay grid's X, Y and Z spacing, when a ray was sampled.
    pub pitch_mm: Option<Point>,
    /// The normal ray's sampling step, when a ray was sampled.
    pub sample_mm: Option<f64>,
    /// Tessellation setting of the target, when available.
    pub mesh_deflection_mm: Option<f64>,
}

// Intersect the blank bounds with an outward-rounded window anchored on the fine
// blank lattice. Keep one guard cell beyond each edge. For a disjoint window
// the nearest edge cell still gives us a valid
// grid and contains() rejects all out-of-blank points. No coarse rays enter.
fn window(
    blank: StockShape,
    center: Point,
    half: Point,
    span: f64,
) -> Result<StockWindow<'static>, ReplayError> {
    let spacing = span / CELLS as f64;
    let (mut min, mut max) = blank.bounds()?;
    let cells = Grid::cells(min, max, spacing);
    for axis in 0..3 {
        let n = cells[axis] as f64;
        let pitch = (max[axis] - min[axis]) / n;
        let at = |d: f64| ((center[axis] + d - min[axis]) / pitch).clamp(0., n);
        let lo = at(-half[axis]).floor() - 1.;
        let hi = at(half[axis]).ceil() + 1.;
        if hi < n {
            max[axis] = min[axis] + hi * pitch;
        }
        if lo > 0. {
            min[axis] += lo * pitch;
        }
    }
    let window = StockWindow::new(blank, min, max, spacing)?;
    let grid = window.grid();
    // Include the guard cells and allow a rounding cell when fitting the crop.
    if (0..3).any(|axis| grid.dims[axis] > if half[axis] == 0. { 4 } else { CELLS + 5 }) {
        return Err("Stock inspection exceeds the local grid budget".into());
    }
    Ok(window)
}

fn check_canceled(canceled: &AtomicBool) -> Result<(), ReplayError> {
    if canceled.load(Ordering::Relaxed) {
        Err(ReplayError::Canceled)
    } else {
        Ok(())
    }
}

fn valid_window(point: Point, span_mm: f64) -> bool {
    point.iter().all(|v| v.abs() <= 1e7) && (0.1..=100.).contains(&span_mm)
}

impl Playback {
    // Acquire the entire prefix before starting. Cache eviction must never
    // turn missing setup history into a fresh blank.
    fn history(&self) -> Option<(StockShape, Vec<PlaybackHandover>)> {
        let mut earlier = Vec::<PlaybackHandover>::new();
        loop {
            let stage = earlier.last().map_or(self, |(p, _)| p.as_ref());
            if stage.motion.moves.is_empty() || stage.tools.is_empty() {
                return None;
            }
            match (stage.inspection.as_ref()?, stage.transferred) {
                (Source::Blank(shape), false) => return Some((*shape, earlier)),
                (Source::Remount(prior, transform), true) => {
                    earlier.push((prior.upgrade()?, *transform));
                }
                _ => return None,
            }
        }
    }

    fn sweep_window(
        &self,
        window: StockWindow<'_>,
        count: usize,
        budget: &mut InspectionBudget,
        canceled: &AtomicBool,
    ) -> Result<SweptStock, ReplayError> {
        // Keep remote moves, rapids and curved paths. Only the native
        // compiler clips individual swept layers to the requested window.
        let mut ordered = Vec::with_capacity(count);
        for (index, movement) in sweeps::ordered(&self.motion.moves[..count]).enumerate() {
            if index.is_multiple_of(256) && canceled.load(Ordering::Relaxed) {
                return Err(ReplayError::Canceled);
            }
            ordered.push(movement.at(index));
        }
        let swept = sweep_inspection_with_budget_until(
            self.machine.as_ref(),
            &ordered,
            window,
            &self.tools,
            budget,
            canceled,
        );
        if canceled.load(Ordering::Relaxed) {
            return Err(ReplayError::Canceled);
        }
        swept.map_err(|err| err.to_string().into())
    }

    /// Whether this playback has the original blank, motion and target
    /// required for a section. Individual requests also have work limits.
    pub fn can_inspect_stock(&self) -> bool {
        self.stock.target().is_some() && self.history().is_some()
    }

    fn inspection_count(&self, clock: f64) -> Result<usize, ReplayError> {
        let moves = self.motion.moves.len();
        if !(0.0..=moves as f64).contains(&clock) {
            return Err("Stock inspection clock is outside this playback".into());
        }
        // The active move matters even at its starting pose. Preserve its
        // full contact witness and compare against the fractional clock later.
        Ok(moves.min(clock.floor() as usize + 1))
    }

    fn inspection_window(
        &self,
        center: Point,
        half: Point,
        span_mm: f64,
        count: usize,
        resources: &mut InspectionResources,
        canceled: &AtomicBool,
    ) -> Result<(Point, Option<SweptStock>), ReplayError> {
        check_canceled(canceled)?;
        let (blank, earlier) = self.history().ok_or(
            "Stock inspection requires the original blank and each aligned setup's playback",
        )?;
        let total = earlier
            .iter()
            .fold(count, |n, (p, _)| n.saturating_add(p.motion.moves.len()));
        resources.moves_left = resources
            .moves_left
            .checked_sub(total)
            .ok_or("Stock inspection exceeds the playback move budget at this time")?;
        // Walk the requested window back to the original blank, then replay
        // chronologically. Each remount receives only the completed fine
        // stock of the previous setup. The playhead belongs to the last one.
        let mut location = center;
        let mut extent = half;
        let mut stage = self;
        let mut stages = Vec::with_capacity(earlier.len());
        let mut active = count;
        for (prior, transform) in &earlier {
            location = std::array::from_fn(|i| {
                transform[4 * i + 3]
                    + (0..3)
                        .map(|j| transform[4 * i + j] * location[j])
                        .sum::<f64>()
            });
            extent = std::array::from_fn(|i| {
                (0..3).map(|j| transform[4 * i + j].abs() * extent[j]).sum()
            });
            stages.push((stage, *transform, active));
            stage = prior;
            active = prior.motion.moves.len();
        }
        let original = window(blank, location, extent, span_mm)?;
        let grid = original.grid();
        // A disjoint window cannot observe any rays in this frame.
        let swept = if stages.is_empty()
            && (0..3).any(|axis| {
                location[axis] + extent[axis] < grid.min[axis]
                    || location[axis] - extent[axis] >= grid.max[axis]
            }) {
            None
        } else {
            let mut swept = stage.sweep_window(original, active, &mut resources.sweep, canceled)?;
            for (next, transform, count) in stages.into_iter().rev() {
                let transfer = StockTransfer::new(&swept, transform)
                    .ok_or("Stock inspection could not remount the local window")?;
                swept = next.sweep_window(
                    StockWindow::remount(transfer)?,
                    count,
                    &mut resources.sweep,
                    canceled,
                )?;
            }
            Some(swept)
        };
        check_canceled(canceled)?;
        Ok((swept.as_ref().map_or(grid, SweptStock::grid).pitch, swept))
    }

    /// Sweep the original toolpaths on a local grid at the playback clock
    /// (move index plus fraction, up to the move count). The square spans
    /// 0.1 through 100 mm in the setup work frame.
    pub fn inspect_stock(
        &self,
        plane: SectionPlane,
        center: Point,
        span_mm: f64,
        clock: f64,
        canceled: &AtomicBool,
    ) -> Result<StockSection, ReplayError> {
        check_canceled(canceled)?;
        if !valid_window(center, span_mm) {
            return Err(
                "Stock inspection needs a finite work position and a span of 0.1 to 100 mm".into(),
            );
        }
        let part = self
            .stock
            .target()
            .ok_or("Stock inspection requires a playback target")?;
        let [u, v, normal] = plane.axes();
        let half = std::array::from_fn(|axis| if axis == normal { 0. } else { span_mm * 0.5 });
        let count = self.inspection_count(clock)?;
        let (pitch_mm, swept) = self.inspection_window(
            center,
            half,
            span_mm,
            count,
            &mut InspectionResources::new(InspectionBudget::default()),
            canceled,
        )?;

        let mut stock = vec![0; SIZE * SIZE];
        let mut removed_by = vec![None; SIZE * SIZE];
        let mut target = vec![0; SIZE * SIZE];
        let coordinate = |axis: usize, i: usize| {
            center[axis] - span_mm * 0.5 + span_mm * ((i as f64 + 0.5) / SIZE as f64)
        };
        // In side sections all samples in a column share one vertical
        // crossing list. Keep the mesh's parity fallback for open columns.
        for i in 0..SIZE {
            check_canceled(canceled)?;
            let mut point = center;
            point[u] = coordinate(u, i);
            let mut crossings = Vec::new();
            for j in 0..SIZE {
                let index = j * SIZE + i;
                point[v] = coordinate(v, j);
                if let Some(swept) = &swept {
                    match swept.material_at(point, clock) {
                        Material::Stock => stock[index] = 1,
                        Material::Removed { source, .. } => {
                            let removal = swept.removal(source);
                            if !removal.is_contact() {
                                removed_by[index] = removal.op();
                            }
                        }
                        Material::Air => {}
                    }
                }
                if j == 0 || v != 2 {
                    crossings = part.crossings([point[0], point[1]]);
                }
                target[index] = part
                    .contains_with_vertical(point, &crossings)
                    .map_or(2, u8::from);
            }
        }
        check_canceled(canceled)?;
        Ok(StockSection {
            size: SIZE,
            pitch_mm,
            stock,
            removed_by,
            target,
        })
    }

    /// Sample attached stock along the outward normal of a picked point on
    /// the playback's target mesh. All vectors are in the setup work frame.
    /// `reach_mm` is 0.1–100 mm. This samples one line of planned stock with
    /// finite tessellation and grid spacing, with no authority over release.
    pub fn inspect_surface(
        &self,
        point: Point,
        normal: Point,
        reach_mm: f64,
        clock: f64,
        canceled: &AtomicBool,
    ) -> Result<SurfaceInspection, ReplayError> {
        check_canceled(canceled)?;
        let count = self.inspection_count(clock)?;
        if !valid_window(point, reach_mm) {
            return Err(
                "Stock inspection needs a finite work position and a reach of 0.1 to 100 mm".into(),
            );
        }
        let normal = normalize(normal).ok_or("Stock inspection needs a surface direction")?;
        let part = self
            .stock
            .target()
            .ok_or("Stock inspection requires a playback target")?;
        let mut result = SurfaceInspection {
            stock: SurfaceStock::UnresolvedSurface,
            pitch_mm: None,
            sample_mm: None,
            mesh_deflection_mm: self.inspection_deflection_mm,
        };
        // The viewport picks a single-precision mesh. Snap to its native
        // counterpart, requiring an aligned triangle to guard shared edges.
        let rounding =
            point.into_iter().map(f64::abs).fold(1., f64::max) * f64::from(f32::EPSILON) * 4.;
        let Some(hit) = part
            .nearest_surface(point)
            .filter(|hit| hit.distance <= rounding + 1e-6 && dot(hit.normal, normal).abs() >= 0.99)
        else {
            return Ok(result);
        };
        let inside =
            |[x, y, z]: Point| part.contains_with_vertical([x, y, z], &part.crossings([x, y]));
        // Confirm the outward side with the solid rather than the camera or
        // mesh winding. Ambiguous target parity cannot support the readout.
        let away = |d| add(hit.point, scale(hit.normal, d));
        let outside = match (inside(away(-1e-5)), inside(away(1e-5))) {
            (Some(true), Some(false)) => hit.normal,
            (Some(false), Some(true)) => scale(hit.normal, -1.),
            _ => return Ok(result),
        };
        let at = |d| add(hit.point, scale(outside, d));
        let step = reach_mm / SIZE as f64;
        result.sample_mm = Some(step);
        result.stock = SurfaceStock::AtLimit;
        let mut resources = InspectionResources::new(InspectionBudget::surface());
        // Look near the surface first. Use the same blank lattice and sample
        // phase as the full request. Extend only if the stock remains attached
        // throughout this prefix, and charge both replays to one work budget.
        for limit in [SIZE / 4, SIZE] {
            let half_reach = step * limit as f64 * 0.5;
            let half = scale(outside, half_reach).map(f64::abs);
            let (pitch, swept) = self.inspection_window(
                at(half_reach),
                half,
                reach_mm,
                count,
                &mut resources,
                canceled,
            )?;
            result.pitch_mm = Some(pitch);
            let samples = limit + usize::from(limit == SIZE);
            // Measure the first material run. An opposite wall across free
            // space is a separate surface.
            for i in 0..samples {
                check_canceled(canceled)?;
                let distance = ((i as f64 + 0.5) * step).min(reach_mm);
                let sample = at(distance);
                if inside(sample) != Some(false) {
                    result.stock = SurfaceStock::TargetBoundary;
                    return Ok(result);
                }
                if !swept
                    .as_ref()
                    .is_some_and(|swept| swept.contains(sample, clock))
                {
                    result.stock = if i == 0 {
                        SurfaceStock::NoneDetected
                    } else {
                        let previous = (i as f64 - 0.5) * step;
                        SurfaceStock::Estimated(previous.midpoint(distance))
                    };
                    return Ok(result);
                }
            }
        }
        Ok(result)
    }
}

pub(super) mod continuous;
mod region;
pub use region::{RegionUncertainty, StockRegion};

#[cfg(test)]
mod tests;
