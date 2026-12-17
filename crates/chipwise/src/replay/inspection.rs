//! On-demand detail from the original playback. A section is a display
//! sample. It establishes neither the absence of material nor clearance.

use super::{Frame, Playback, PlaybackHandover, ReplayError, StockShape, sweeps};
use chipwise_dexel::stock::{Grid, Material, StockTransfer, StockWindow, SweptStock};
use chipwise_kinematics::Transform;
use chipwise_sim::verdict::sweep_inspection_until;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

const SIZE: usize = 256;
const CELLS: usize = 64;
const MAX_MOVES: usize = 131_072;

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

// Intersect the blank bounds with an outward-rounded window anchored on the fine
// blank lattice. Keep one cell beyond each edge and either side of the
// plane. For a disjoint window the nearest edge cell still gives us a valid
// grid and contains() rejects all out-of-blank points. No coarse rays enter.
fn window(
    blank: StockShape,
    normal: usize,
    center: [f64; 3],
    span: f64,
) -> Result<StockWindow<'static>, ReplayError> {
    let spacing = span / CELLS as f64;
    let (mut min, mut max) = blank.bounds()?;
    let cells = Grid::cells(min, max, spacing);
    for axis in 0..3 {
        let n = cells[axis] as f64;
        let pitch = (max[axis] - min[axis]) / n;
        let half = if axis == normal { 0.0 } else { span * 0.5 };
        let at = |d: f64| ((center[axis] + d - min[axis]) / pitch).clamp(0., n);
        let lo = at(-half).floor() - 1.;
        let hi = at(half).ceil() + 1.;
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
    if grid.dims[normal] > 4 || grid.dims.iter().any(|&n| n > CELLS + 5) {
        return Err("Stock inspection exceeds the local grid budget".into());
    }
    Ok(window)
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
        let swept = sweep_inspection_until(
            self.machine.as_ref(),
            &ordered,
            window,
            &self.tools,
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

    /// Sweep the original toolpaths on a local grid at the playback clock
    /// (move index plus fraction, up to the move count). The square spans
    /// 0.1 through 100 mm in the setup work frame. Neither the posted
    /// program nor verification participates. Discard superseded results.
    pub fn inspect_stock(
        &self,
        plane: SectionPlane,
        center: [f64; 3],
        span_mm: f64,
        clock: f64,
        canceled: &AtomicBool,
    ) -> Result<StockSection, ReplayError> {
        let check = || {
            if canceled.load(Ordering::Relaxed) {
                Err(ReplayError::Canceled)
            } else {
                Ok(())
            }
        };
        check()?;
        let (blank, earlier) = self.history().ok_or(
            "Stock inspection requires the original blank and each aligned setup's playback",
        )?;
        let moves = &self.motion.moves;
        if !center.iter().all(|v| v.abs() <= 1e7) || !(0.1..=100.).contains(&span_mm) {
            return Err(
                "Stock inspection needs a finite work position and a span of 0.1 to 100 mm".into(),
            );
        }
        if !(0.0..=moves.len() as f64).contains(&clock) {
            return Err("Stock inspection clock is outside this playback".into());
        }
        // Removal is ordered by first contact. The active move matters even
        // at its starting pose, but later moves cannot have touched the
        // sample yet. Keep the active move whole so subdivision, the contact
        // witness and the fractional clock agree with full playback.
        let count = moves.len().min(clock.floor() as usize + 1);
        let total = earlier
            .iter()
            .fold(count, |n, (p, _)| n.saturating_add(p.motion.moves.len()));
        if total > MAX_MOVES {
            return Err("Stock inspection exceeds the playback move budget at this time".into());
        }
        let part = self
            .stock
            .target()
            .ok_or("Stock inspection requires a playback target")?;
        let [u, v, normal] = plane.axes();
        // Walk the requested slab back to the original blank, then replay
        // chronologically. Each remount receives only the completed fine
        // stock of the previous setup. The playhead belongs to the last one.
        let mut location = center;
        let mut direction = normal;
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
            direction = (0..3)
                .find(|&i| transform[4 * i + direction].abs() == 1.)
                .ok_or("Invalid stock inspection transform")?;
            stages.push((stage, *transform, active));
            stage = prior;
            active = prior.motion.moves.len();
        }
        let original = window(blank, direction, location, span_mm)?;
        let grid = original.grid();
        // In the original frame, every sample on a disjoint plane fails
        // material_at's half-open grid test before it can observe a ray.
        let swept = if stages.is_empty()
            && (location[normal] < grid.min[normal] || location[normal] >= grid.max[normal])
        {
            None
        } else {
            let mut swept = stage.sweep_window(original, active, canceled)?;
            for (next, transform, count) in stages.into_iter().rev() {
                let transfer = StockTransfer::new(&swept, transform)
                    .ok_or("Stock inspection could not remount the local window")?;
                swept = next.sweep_window(StockWindow::remount(transfer)?, count, canceled)?;
            }
            Some(swept)
        };
        check()?;

        let mut stock = vec![0; SIZE * SIZE];
        let mut removed_by = vec![None; SIZE * SIZE];
        let mut target = vec![0; SIZE * SIZE];
        let coordinate = |axis: usize, i: usize| {
            center[axis] - span_mm * 0.5 + span_mm * ((i as f64 + 0.5) / SIZE as f64)
        };
        // In side sections all samples in a column share one vertical
        // crossing list. Keep the mesh's parity fallback for open columns.
        for i in 0..SIZE {
            check()?;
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
        check()?;
        Ok(StockSection {
            size: SIZE,
            pitch_mm: swept.as_ref().map_or(grid, SweptStock::grid).pitch,
            stock,
            removed_by,
            target,
        })
    }
}

#[cfg(test)]
mod tests;
