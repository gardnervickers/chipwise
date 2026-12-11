//! Stock verification of timed joint moves on the dexel kernel.

use std::sync::{Arc, atomic::AtomicBool};

use chipwise_dexel::{
    part::PartMesh,
    stock::{
        Collision, MachineMoves, MoveClock, MoveRecord, ReplayInput, ReplayTileStore, Settings,
        StockShape, StockSource, StockTransfer, SweepCompiler, SweepSpan, SweptStock,
        sweep_input_remembering,
    },
    tool::Tool,
};
use chipwise_geom::array::{add, dot, sub};
use chipwise_kinematics::Kinematics;

use crate::{
    motion::JointMove,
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
            })
            .collect()
    }

    fn compile(&self, sweeps: &mut SweepCompiler<'_>, canceled: &AtomicBool) -> Result<(), String> {
        let machine = self.machine;
        let spacing = sweeps.spacing();
        for (index, movement) in self.moves.iter().enumerate() {
            sweeps.check_canceled(canceled)?;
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
            let Some(reach) = sweeps.reach(tool) else {
                return Err(format!(
                    "No simulation geometry at tool index {tool} on line {}",
                    movement.line
                ));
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
                for (layer, &extent) in reaches.iter().enumerate() {
                    let samples = movement
                        .samples_with_extent_until(machine, spacing, extent.min(reach), canceled)
                        .map_err(|error| error.to_string())?;
                    pieces.extend(samples.windows(2).map(|pair| (layer, pair[0], pair[1])));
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
                    }
                    sweeps.layer_span(tool, layer, span(from.f, to.f, from.pose, to.pose))?;
                }
            }
        }
        Ok(())
    }

    fn clock(&self) -> Arc<dyn MoveClock> {
        Arc::new(JointClock(self.moves.to_vec()))
    }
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
) -> Result<Simulation, String> {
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
) -> Result<Unjudged, String> {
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
) -> Result<(SweptStock, Vec<Collision>), String> {
    let program = Joints { machine, moves };
    sweep_input_remembering(
        ReplayInput::Machine(&program, tools),
        StockSource::from_shape_and_transfer(shape, transfer),
        settings,
        canceled,
        tiles,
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
