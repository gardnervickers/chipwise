//! Moves supplied by a machine model. The kernel sweeps tip chords and
//! shortest-arc tool axes between part-frame poses. The caller owns joints,
//! kinematics and controller timing.

use std::sync::{Arc, atomic::AtomicBool};

use chipwise_geom::array::{Pose, normalize};
use serde::{Deserialize, Serialize};

use super::{
    Grid, RecordedSweep, SweepError, SweepMeta, append_span, axes, broad_references, check_batch,
    check_canceled,
};
use crate::tool::Layer;

/// Identifies the move or sample in its canonical motion span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct MoveSource {
    pub span: u32,
    pub index: u32,
}

/// What findings report about the move that caused them.
#[derive(Clone, Copy, Debug)]
pub struct MoveRecord {
    /// Index into the caller's operation table.
    pub op: Option<usize>,
    pub line: usize,
    pub source: Option<MoveSource>,
    /// A commanded feed move with non-cutting intent.
    pub noncutting_feed: bool,
}

/// Time along each move of a machine program.
pub trait MoveClock: Send + Sync {
    /// Seconds at `fraction` of the path of move `index`, nondecreasing
    /// with the fraction.
    fn time_at(&self, index: usize, fraction: f64) -> f64;
}

/// A timed program in a machine's own coordinates.
pub trait MachineMoves {
    /// One record per move, in program order.
    fn records(&self) -> Vec<MoveRecord>;

    /// Add the spans of every move in program order. A move's index in
    /// [Self::records] is its [SweepSpan::motion].
    fn compile(
        &self,
        sweeps: &mut SweepCompiler<'_>,
        canceled: &AtomicBool,
    ) -> Result<(), SweepError>;

    /// Times for the moves of [Self::records], kept with the result.
    fn clock(&self) -> Arc<dyn MoveClock>;
}

/// A span of a move, between two fractions of its path. The tip follows
/// the chord and the axis follows the shortest spherical arc.
#[derive(Clone, Copy, Debug)]
pub struct SweepSpan {
    /// Index of the move in its program.
    pub motion: usize,
    pub line: usize,
    /// Non-cutting motion: any contact with stock is a collision.
    pub rapid: bool,
    pub rotary: bool,
    pub fractions: [f64; 2],
    pub from: Pose,
    pub to: Pose,
}

/// Collects the swept tool layers of a program on one stock grid.
pub struct SweepCompiler<'a> {
    pub(super) sweeps: Vec<RecordedSweep>,
    pub(super) tools: &'a [Vec<Layer>],
    pub(super) grid: Grid,
    pub(super) compiled: Option<&'a dyn CompiledStore>,
}

/// A single path's compiled layers. Motion indices are local to the
/// path. Times, lines and operation numbers always come from the caller.
pub struct CompiledPath(Data);
mod packed;
const MAX_PATH_BYTES: usize = 64 << 20;
enum Data {
    Plain(Box<[RecordedSweep]>),
    Packed(packed::Packed),
}

impl CompiledPath {
    /// Optional storage hint. Oversized paths can use spare space without
    /// displacing ordinary compiled paths. Both require the same exact key.
    pub fn is_opportunistic(&self) -> bool {
        matches!(self.0, Data::Packed(_))
    }

    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
            + match &self.0 {
                Data::Plain(r) => size_of_val(&**r),
                Data::Packed(p) => p.bytes(),
            }
    }
}

/// A bounded, process-local cache. Values are valid only under their
/// original key, including the solver grid, tools and machine path.
pub trait CompiledStore: Sync {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<CompiledPath>>;
    fn insert(&self, key: [u8; 32], value: Arc<CompiledPath>);
}

impl SweepCompiler<'_> {
    /// Compile a path, or rebind the motion indices of an equivalent path.
    /// The caller's digest must name every input to the span generator,
    /// apart from the grid and tool layers which are added here.
    pub fn toolpath(
        &mut self,
        first: usize,
        digest: impl FnOnce() -> Option<[u8; 32]>,
        build: impl FnOnce(&mut Self) -> Result<(), SweepError>,
    ) -> Result<(), SweepError> {
        use crate::tool::Radius;
        use sha2::{Digest, Sha256};
        let Some(store) = self.compiled else {
            return build(self);
        };
        let Some(digest) = digest() else {
            return build(self);
        };
        let mut hash = Sha256::new();
        hash.update(digest);
        for value in self
            .grid
            .min
            .into_iter()
            .chain(self.grid.max)
            .chain(self.grid.pitch)
        {
            hash.update(value.to_le_bytes());
        }
        for tool in self.tools {
            hash.update(tool.len().to_le_bytes());
            for layer in tool {
                let Layer {
                    component,
                    low,
                    high,
                    radius,
                    max_radius,
                } = *layer;
                hash.update([component as u8]);
                for value in [low, high, max_radius] {
                    hash.update(value.to_le_bytes());
                }
                match radius {
                    Radius::Linear { at_low, slope } => {
                        hash.update([0]);
                        hash.update(at_low.to_le_bytes());
                        hash.update(slope.to_le_bytes());
                    }
                    Radius::Sphere { radius, center } => {
                        hash.update([1]);
                        hash.update(radius.to_le_bytes());
                        hash.update(center.to_le_bytes());
                    }
                    Radius::Circular(arc) => {
                        hash.update([2]);
                        for value in arc.parameters() {
                            hash.update(value.to_le_bytes());
                        }
                    }
                }
            }
        }
        let key = hash.finalize().into();
        if let Some(hit) = store.lookup(&key) {
            let records = match &hit.0 {
                Data::Packed(p) => return p.append(&mut self.sweeps, first),
                Data::Plain(r) => r,
            };
            check_batch(self.sweeps.len(), records, first)?;
            self.sweeps
                .extend(records.iter().map(|record| RecordedSweep {
                    motion: record.motion + first,
                    ..*record
                }));
        } else {
            let start = self.sweeps.len();
            build(self)?;
            let records = &self.sweeps[start..];
            if size_of_val(records) <= MAX_PATH_BYTES {
                let local = records
                    .iter()
                    .map(|record| RecordedSweep {
                        motion: record.motion - first,
                        ..*record
                    })
                    .collect();
                store.insert(key, Arc::new(CompiledPath(Data::Plain(local))));
            } else if let Some(p) = packed::Packed::new(records, first, self.tools) {
                store.insert(key, Arc::new(CompiledPath(Data::Packed(p))));
            }
        }
        Ok(())
    }

    /// Sweeps retained on this grid after clipping the compiled spans.
    pub fn sweep_count(&self) -> usize {
        self.sweeps.len()
    }

    /// Charge new inspection spans before the replay allocates any ray grids.
    /// Budgets cover the retained records and conservative bounds on binning,
    /// transverse row preparation, and ray visits, even when the stock is air.
    pub fn charge_local_sweeps(
        &self,
        first: usize,
        bytes_left: &mut usize,
        work_left: &mut usize,
        canceled: &AtomicBool,
    ) -> Result<(), SweepError> {
        *bytes_left = bytes_left
            .checked_sub(size_of_val(&self.sweeps[first..]))
            .ok_or_else(|| {
                "Stock inspection exceeds the local sweep budget for compiled paths".to_owned()
            })?;
        for (index, record) in self.sweeps[first..].iter().enumerate() {
            if index.is_multiple_of(64) {
                self.check_canceled(canceled)?;
            }
            let min = self.grid.coord_index(record.sweep.min);
            let max = self.grid.coord_index(record.sweep.max);
            // Same clipped cells and center test as the dense ray bins.
            let centers: [usize; 3] = std::array::from_fn(|axis| {
                let inside = |index| {
                    let center = self.grid.coordinate(axis, index);
                    center >= record.sweep.min[axis] && center <= record.sweep.max[axis]
                };
                let mut indices = min[axis]..=max[axis];
                let Some(first) = indices.find(|&index| inside(index)) else {
                    return 0;
                };
                indices.rfind(|&index| inside(index)).unwrap_or(first) - first + 1
            });
            let mut cost = 0;
            for axis in 0..3 {
                let (u, v) = axes(axis);
                cost += centers[u] * centers[v];
                // Charge the bin and its later visit, including broad edge
                // cells. A prepared transverse section solves at most one
                // row per cell across either of the two transverse axes.
                cost += 2 * broad_references(axis, min, max);
                cost += max[u] - min[u] + 1 + max[v] - min[v] + 1;
            }
            *work_left = work_left.checked_sub(cost).ok_or_else(|| {
                "Stock inspection exceeds the local sweep budget for ray work".to_owned()
            })?;
        }
        Ok(())
    }

    /// The smallest grid pitch, in millimetres.
    pub fn spacing(&self) -> f64 {
        self.grid.pitch.into_iter().reduce(f64::min).unwrap()
    }

    /// Maximum kinematic chord error for one continuously turning span.
    pub fn interpolation_error_limit(&self) -> f64 {
        crate::sweep::Sweep::tilt_resolution(self.spacing())
    }

    /// The farthest any modeled point of the tool lies from its tip, or
    /// `None` when the tool table has no geometry at this index.
    pub fn reach(&self, tool: usize) -> Option<f64> {
        self.tools.get(tool).map(|layers| {
            layers
                .iter()
                .map(|layer| layer.high + layer.max_radius)
                .reduce(f64::max)
                .unwrap_or(0.0)
        })
    }

    /// How far each layer of the tool reaches from its tip, in layer
    /// order, or `None` when the tool table has no geometry at this index.
    /// A turning move needs only as many pieces for a layer as its own far
    /// end needs, so a cutter is not cut as finely as a long holder.
    pub fn layer_reaches(&self, tool: usize) -> Option<Vec<f64>> {
        self.tools.get(tool).map(|layers| {
            layers
                .iter()
                .map(|layer| layer.high + layer.max_radius)
                .collect()
        })
    }

    /// Whether the inspection grid misses a stationary layer inflated by an
    /// upper bound on the displacement of every point of the layer.
    pub fn inspection_layer_misses(&self, tool: usize, layer: usize, pose: Pose, pad: f64) -> bool {
        use crate::sweep::Sweep;

        let Some((&layer, axis)) = self
            .tools
            .get(tool)
            .and_then(|layers| layers.get(layer))
            .zip(normalize(pose.axis))
        else {
            return false;
        };
        if !pad.is_finite() || pad < 0. || !pose.tip.into_iter().all(f64::is_finite) {
            return false;
        }
        let envelope = Sweep::new(pose, pose, axis, layer);
        (0..3).any(|i| {
            let roundoff = 64.
                * f64::EPSILON
                * envelope.min[i]
                    .abs()
                    .max(envelope.max[i].abs())
                    .max(self.grid.min[i].abs())
                    .max(self.grid.max[i].abs())
                    .max(pad)
                    .max(1.);
            envelope.min[i] - pad - roundoff > self.grid.max[i]
                || envelope.max[i] + pad + roundoff < self.grid.min[i]
        })
    }

    /// Sweep one layer of the tool along one span. Spans of one move are
    /// added in time order; at one time, layers meet stock first on the
    /// side the tool moves toward.
    pub fn layer_span(
        &mut self,
        tool: usize,
        layer: usize,
        span: SweepSpan,
    ) -> Result<(), SweepError> {
        self.layer_span_with_error(tool, layer, span, 0.0)
    }

    /// Sweep a tip chord and shortest-arc axis path with a caller-proved
    /// positional error bound for every point of the layer. End poses are
    /// exact. The error expands possible contact and erodes proven removal.
    pub fn layer_span_with_error(
        &mut self,
        tool: usize,
        layer: usize,
        span: SweepSpan,
        interpolation_error: f64,
    ) -> Result<(), SweepError> {
        let Some(layer) = self.tools.get(tool).and_then(|layers| layers.get(layer)) else {
            return Err(format!(
                "No simulation geometry at tool index {tool} on line {}",
                span.line
            )
            .into());
        };
        let meta = SweepMeta {
            motion: span.motion,
            rapid: span.rapid,
            rotary: span.rotary,
            line: span.line,
            interpolation_error,
        };
        append_span(
            &mut self.sweeps,
            std::slice::from_ref(layer),
            self.grid,
            meta,
            span.fractions,
            span.from,
            span.to,
        )
    }

    /// Sweep every layer of the tool along one span.
    pub fn span(&mut self, tool: usize, span: SweepSpan) -> Result<(), SweepError> {
        let Some(layers) = self.tools.get(tool) else {
            return Err(format!(
                "No simulation geometry at tool index {tool} on line {}",
                span.line
            )
            .into());
        };
        let meta = SweepMeta {
            motion: span.motion,
            rapid: span.rapid,
            rotary: span.rotary,
            line: span.line,
            interpolation_error: 0.0,
        };
        append_span(
            &mut self.sweeps,
            layers,
            self.grid,
            meta,
            span.fractions,
            span.from,
            span.to,
        )
    }

    /// Stop with the kernel's cancellation error when `canceled` is set.
    pub fn check_canceled(&self, canceled: &AtomicBool) -> Result<(), SweepError> {
        check_canceled(canceled).map_err(Into::into)
    }
}
