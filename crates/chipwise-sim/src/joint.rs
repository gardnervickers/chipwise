//! Stock verification of timed joint moves on the dexel kernel.

use std::sync::{Arc, Mutex, atomic::AtomicBool};

use chipwise_dexel::{
    part::PartMesh,
    stock::{
        Collision, MachineMoves, MoveClock, MoveRecord, ReplayInput, ReplayTileStore, Settings,
        StockShape, StockSource, StockTransfer, StockWindow, SweepCompiler, SweepError, SweepSpan,
        SweptStock, sweep_input_remembering,
    },
    tool::Tool,
};
use chipwise_geom::array::{add, dot, sub};
use chipwise_kinematics::Kinematics;

use crate::{
    motion::{JointMove, MoveKind},
    verdict::{RemovalAuthorization, Simulation, Unjudged, VerdictStore, simulate_machine},
};

static NEVER_CANCELED: AtomicBool = AtomicBool::new(false);

/// Joint moves on a machine, as the kernel sweeps them.
struct Joints<'a> {
    machine: &'a dyn Kinematics,
    moves: &'a [JointMove],
}

struct JointClock(Vec<JointMove>);

impl MoveClock for JointClock {
    fn time_at(&self, index: usize, fraction: f64) -> f64 {
        self.0[index].time_at(fraction)
    }
}

impl MachineMoves for Joints<'_> {
    fn records(&self) -> Vec<MoveRecord> {
        self.moves
            .iter()
            .map(|movement| MoveRecord {
                op: movement.op,
                line: movement.line,
                source: movement.source,
                noncutting_feed: movement.kind != MoveKind::Rapid && movement.is_non_cutting(),
            })
            .collect()
    }

    fn compile(
        &self,
        sweeps: &mut SweepCompiler<'_>,
        canceled: &AtomicBool,
    ) -> Result<(), SweepError> {
        let mut first = 0;
        for path in self.moves.chunk_by(|a, b| a.op == b.op) {
            sweeps.check_canceled(canceled)?;
            let program = Joints {
                moves: path,
                machine: self.machine,
            };
            // A constant-axis line needs only two forward evaluations.
            // Cache only paths paying for curved or rotary subdivision.
            sweeps.toolpath(
                first,
                || program.sweep_key(),
                |sweeps| program.compile_at::<false>(first, sweeps, None, canceled),
            )?;
            first += path.len();
        }
        Ok(())
    }

    fn clock(&self) -> Arc<dyn MoveClock> {
        Arc::new(JointClock(self.moves.to_vec()))
    }
}

impl Joints<'_> {
    fn sweep_key(&self) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        if self.moves.iter().all(JointMove::is_constant_axis_linear) {
            return None;
        }
        let mut hash = Sha256::new();
        let family = self.machine.sweep_family()?;
        hash.update(family.len().to_le_bytes());
        hash.update(family);
        // The same map can be replayed as sampled poses or with a
        // rigid-chain bound. Those produce different sweep envelopes.
        hash.update([u8::from(self.machine.follows_rigid_chain())]);
        for value in self.machine.work_from_part() {
            hash.update(value.to_le_bytes());
        }
        hash.update(self.machine.rotary().len().to_le_bytes());
        for axis in self.machine.rotary() {
            hash.update(axis.name.len().to_le_bytes());
            hash.update(&axis.name);
            hash.update([axis.moves as u8]);
            for value in axis.axis.into_iter().chain(axis.center).chain([axis.sign]) {
                hash.update(value.to_le_bytes());
            }
        }
        for movement in self.moves {
            hash.update([
                movement.interp as u8,
                u8::from(movement.is_non_cutting()),
                u8::from(movement.tool.is_some()),
            ]);
            hash.update(movement.tool.unwrap_or_default().to_le_bytes());
            for value in movement
                .from
                .into_iter()
                .chain(movement.to)
                .chain([movement.gauge_length])
            {
                hash.update(value.to_le_bytes());
            }
            match movement.kind {
                MoveKind::Rapid => hash.update([0]),
                MoveKind::Linear => hash.update([1]),
                MoveKind::Arc {
                    center,
                    normal,
                    sweep,
                } => {
                    hash.update([2]);
                    for value in center.into_iter().chain(normal).chain([sweep]) {
                        hash.update(value.to_le_bytes());
                    }
                }
                MoveKind::Spline(cubic) => {
                    hash.update([3]);
                    for value in cubic.controls_work.into_iter().flatten() {
                        hash.update(value.to_le_bytes());
                    }
                }
            }
        }
        Some(hash.finalize().into())
    }

    fn compile_at<const INSPECTION: bool>(
        &self,
        first: usize,
        sweeps: &mut SweepCompiler<'_>,
        budget: Option<&mut InspectionBudget>,
        canceled: &AtomicBool,
    ) -> Result<(), SweepError> {
        let machine = self.machine;
        let spacing = sweeps.spacing();
        let interpolation_limit = sweeps.interpolation_error_limit();
        let mut unused = InspectionBudget::default();
        let InspectionBudget {
            nodes_left,
            bytes_left,
            work_left,
            bound_surface_error,
        } = budget.unwrap_or(&mut unused);
        let mut charged = 0;
        let mut charge = |sweeps: &SweepCompiler<'_>| -> Result<(), SweepError> {
            sweeps.charge_local_sweeps(charged, bytes_left, work_left, canceled)?;
            charged = sweeps.sweep_count();
            Ok(())
        };
        for (offset, movement) in self.moves.iter().enumerate() {
            let index = offset + first;
            sweeps.check_canceled(canceled)?;
            let rapid = movement.is_non_cutting();
            let Some(tool) = movement.tool else {
                if rapid {
                    continue;
                }
                return Err(
                    format!("Feed move has no active tool on line {}", movement.line).into(),
                );
            };
            let Some(reach) = sweeps.reach(tool) else {
                return Err(format!(
                    "No simulation geometry at tool index {tool} on line {}",
                    movement.line
                )
                .into());
            };
            let span = |f0, f1, from, to| SweepSpan {
                motion: index,
                line: movement.line,
                rapid,
                rotary: movement.has_rotary_motion(),
                fractions: [f0, f1],
                from,
                to,
            };
            if movement.is_constant_axis_linear() {
                let ends = [movement.pose(machine, 0.0), movement.pose(machine, 1.0)];
                sweeps.span(tool, span(0.0, 1.0, ends[0], ends[1]))?;
            } else {
                // Each layer is cut into as many pieces as its own far end
                // needs: on a turn a long holder needs many, the cutter few.
                let reaches = sweeps.layer_reaches(tool).unwrap_or_default();
                let mut pieces = Vec::new();
                let mut move_nodes_left = INSPECTION_MOVE_NODES;
                for (layer, &extent) in reaches.iter().enumerate() {
                    if INSPECTION {
                        let spans = movement
                            .inspection_spans_until(
                                machine, spacing, extent.min(reach), *bound_surface_error, interpolation_limit, nodes_left, &mut move_nodes_left,
                                canceled, |midpoint, pad| sweeps.inspection_layer_misses(tool, layer, midpoint, pad),
                            )
                            .map_err(|error| format!("Stock inspection could not subdivide this motion within its budget: {error}"))?;
                        pieces.extend(spans.into_iter().map(|(from, to)| (layer, from, to)));
                    } else {
                        let samples = movement
                            .samples_for_replay(
                                machine,
                                spacing,
                                extent.min(reach),
                                interpolation_limit,
                                canceled,
                            )
                            .map_err(|error| error.to_string())?;
                        pieces.extend(samples.windows(2).map(|pair| (layer, pair[0], pair[1])));
                    }
                }
                // Layers above meet stock first on a move up the tool, so
                // at one time they are swept first; on a move down, the tip is.
                let (start, end) = (movement.pose(machine, 0.0), movement.pose(machine, 1.0));
                let upward = dot(sub(end.tip, start.tip), add(start.axis, end.axis)) > 0.0;
                pieces.sort_by(|a, b| {
                    a.1.f
                        .total_cmp(&b.1.f)
                        .then(if upward { b.0.cmp(&a.0) } else { a.0.cmp(&b.0) })
                });
                for (i, (layer, from, to)) in pieces.into_iter().enumerate() {
                    if i % 64 == 0 {
                        sweeps.check_canceled(canceled)?;
                        if INSPECTION {
                            charge(sweeps)?;
                        }
                    }
                    let error =
                        movement.sampled_layer_error(machine, reaches[layer], [from.f, to.f]);
                    sweeps.layer_span_with_error(
                        tool,
                        layer,
                        span(from.f, to.f, from.pose, to.pose),
                        error,
                    )?;
                }
            }
            if INSPECTION {
                charge(sweeps)?;
            }
        }
        Ok(())
    }
}

// Count visited branches as well as leaves. A full binary tree uses about
// two nodes per leaf, preserving the work envelope of unpruned subdivision.
const INSPECTION_SEARCH_NODES: usize = 2_097_152;
const INSPECTION_MOVE_NODES: usize = 131_072;
const INSPECTION_SWEEP_BYTES: usize = 8 << 20;
const INSPECTION_SWEEP_WORK: usize = 16 << 20;

/// Work available to a local inspection, shared by its windows and remounts.
pub struct InspectionBudget {
    nodes_left: usize,
    bytes_left: usize,
    work_left: usize,
    bound_surface_error: bool,
}

impl Default for InspectionBudget {
    fn default() -> Self {
        Self {
            nodes_left: INSPECTION_SEARCH_NODES,
            bytes_left: INSPECTION_SWEEP_BYTES,
            work_left: INSPECTION_SWEEP_WORK,
            bound_surface_error: false,
        }
    }
}

impl InspectionBudget {
    /// Use the chord and tool-axis approximation error to control sampling
    /// for a local surface measurement.
    pub fn surface() -> Self {
        Self {
            bound_surface_error: true,
            ..Self::default()
        }
    }
}

/// A bounded, uncached local replay. Keep the same kinematics, attribution
/// and clock even for moves that turn out to miss the requested section.
struct Inspection<'a, 'b>(Joints<'a>, Mutex<&'b mut InspectionBudget>);

impl MachineMoves for Inspection<'_, '_> {
    fn records(&self) -> Vec<MoveRecord> {
        self.0.records()
    }

    fn clock(&self) -> Arc<dyn MoveClock> {
        self.0.clock()
    }

    fn compile(
        &self,
        sweeps: &mut SweepCompiler<'_>,
        canceled: &AtomicBool,
    ) -> Result<(), SweepError> {
        let mut budget = self
            .1
            .lock()
            .map_err(|_| "Stock inspection budget was interrupted".to_owned())?;
        self.0
            .compile_at::<true>(0, sweeps, Some(&mut **budget), canceled)?;
        sweeps.check_canceled(canceled)
    }
}

/// Sweep a small window for inspection, refusing excessive subdivision and
/// local sweep counts. A remount inherits the preceding window's fine grid.
/// No replay caches or verification results participate.
pub fn sweep_inspection_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    window: StockWindow<'_>,
    tools: &[Tool],
    canceled: &AtomicBool,
) -> Result<SweptStock, SweepError> {
    sweep_inspection_with_budget_until(
        machine,
        moves,
        window,
        tools,
        &mut InspectionBudget::default(),
        canceled,
    )
}

/// Sweep another window from the same inspection request's remaining work.
pub fn sweep_inspection_with_budget_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    window: StockWindow<'_>,
    tools: &[Tool],
    budget: &mut InspectionBudget,
    canceled: &AtomicBool,
) -> Result<SweptStock, SweepError> {
    let program = Inspection(Joints { machine, moves }, Mutex::new(budget));
    window.sweep(ReplayInput::Machine(&program, tools), canceled)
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
    simulate_with_tiles(
        machine, moves, shape, tools, part, settings, transfer, removal, canceled, None, None,
    )
    .map_err(|error| error.describe(|i| (moves[i].op, moves[i].line)))
}

/// Verify the current motion, reusing the stock tiles and the verdicts on
/// blocks of cells that stores kept from earlier replays of the same content.
#[allow(clippy::too_many_arguments)]
pub fn simulate_with_tiles(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
    tiles: Option<&dyn ReplayTileStore>,
    verdicts: Option<&dyn VerdictStore>,
) -> Result<Simulation, SweepError> {
    let swept = sweep_joints(
        machine, moves, shape, tools, settings, transfer, canceled, tiles,
    )?;
    Simulation::judge_keeping(
        swept,
        part,
        settings.finish_tolerance,
        removal,
        canceled,
        verdicts,
    )
    .map_err(Into::into)
}

/// Sweep timed joints as [simulate_with_transfer_and_removal_until] does,
/// without judging the stock against the part: what a view plays.
#[allow(clippy::too_many_arguments)]
pub fn sweep_with_transfer_and_removal_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Unjudged, String> {
    sweep_with_tiles(
        machine, moves, shape, tools, part, settings, transfer, removal, canceled, None,
    )
    .map_err(|error| error.describe(|i| (moves[i].op, moves[i].line)))
}

/// Build an unjudged playback volume from the current motion, reusing the
/// stock tiles a store kept from earlier replays.
#[allow(clippy::too_many_arguments)]
pub fn sweep_with_tiles(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
    tiles: Option<&dyn ReplayTileStore>,
) -> Result<Unjudged, SweepError> {
    let swept = sweep_joints(
        machine, moves, shape, tools, settings, transfer, canceled, tiles,
    )?;
    Ok(Unjudged::new(
        swept,
        part,
        settings.finish_tolerance,
        removal,
    ))
}

#[allow(clippy::too_many_arguments)]
fn sweep_joints(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    canceled: &AtomicBool,
    tiles: Option<&dyn ReplayTileStore>,
) -> Result<(SweptStock, Vec<Collision>), SweepError> {
    let program = Joints { machine, moves };
    sweep_input_remembering(
        ReplayInput::Machine(&program, tools),
        StockSource::from_shape_and_transfer(shape, transfer),
        settings,
        canceled,
        tiles,
    )
}

/// Sweep a closed mesh for playback without judging its cells.
#[allow(clippy::too_many_arguments)]
pub fn sweep_from_with_removal_until(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    stock: StockSource<'_>,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
) -> Result<Unjudged, SweepError> {
    crate::verdict::sweep_machine(
        &Joints { machine, moves },
        stock,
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
        .map_err(|error| error.describe(|i| (moves[i].op, moves[i].line)))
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
) -> Result<Simulation, SweepError> {
    simulate_machine(
        &Joints { machine, moves },
        stock,
        tools,
        part,
        settings,
        removal,
        canceled,
    )
}

#[cfg(test)]
mod tests;
