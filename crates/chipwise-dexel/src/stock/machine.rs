//! Moves supplied by a machine model. The kernel sweeps straight spans
//! between part-frame poses and asks the caller for anything that depends on
//! joints, kinematics or a controller's timing.

use std::sync::{Arc, atomic::AtomicBool};

use chipwise_geom::array::Pose;
use serde::{Deserialize, Serialize};

use super::{Grid, RecordedSweep, SweepMeta, append_span, check_canceled};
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
}

/// Time along each move of a machine program.
pub trait MoveClock: Send + Sync {
    /// Seconds at `fraction` of the path of move `index`.
    fn time_at(&self, index: usize, fraction: f64) -> f64;
}

/// A timed program in a machine's own coordinates.
pub trait MachineMoves {
    /// One record per move, in program order.
    fn records(&self) -> Vec<MoveRecord>;

    /// Add the spans of every move in program order. A move's index in
    /// [Self::records] is its [SweepSpan::motion].
    fn compile(&self, sweeps: &mut SweepCompiler<'_>, canceled: &AtomicBool) -> Result<(), String>;

    /// Times for the moves of [Self::records], kept with the result.
    fn clock(&self) -> Arc<dyn MoveClock>;
}

/// One straight span of a move, between two fractions of its path.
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
}

impl SweepCompiler<'_> {
    /// The smallest grid pitch, in millimetres.
    pub fn spacing(&self) -> f64 {
        self.grid.pitch.into_iter().reduce(f64::min).unwrap()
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

    /// Sweep one layer of the tool along one span. Spans of one move are
    /// added in time order; at one time, layers meet stock first on the
    /// side the tool moves toward.
    pub fn layer_span(&mut self, tool: usize, layer: usize, span: SweepSpan) -> Result<(), String> {
        let Some(layer) = self.tools.get(tool).and_then(|layers| layers.get(layer)) else {
            return Err(format!(
                "No simulation geometry at tool index {tool} on line {}",
                span.line
            ));
        };
        let meta = SweepMeta {
            motion: span.motion,
            rapid: span.rapid,
            rotary: span.rotary,
            line: span.line,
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
    pub fn span(&mut self, tool: usize, span: SweepSpan) -> Result<(), String> {
        let Some(layers) = self.tools.get(tool) else {
            return Err(format!(
                "No simulation geometry at tool index {tool} on line {}",
                span.line
            ));
        };
        let meta = SweepMeta {
            motion: span.motion,
            rapid: span.rapid,
            rotary: span.rotary,
            line: span.line,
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
    pub fn check_canceled(&self, canceled: &AtomicBool) -> Result<(), String> {
        check_canceled(canceled)
    }
}
