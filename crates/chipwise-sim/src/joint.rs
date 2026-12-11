//! Stock verification of timed joint moves on the dexel kernel.

use std::sync::{Arc, atomic::AtomicBool};

use chipwise_dexel::{
    part::PartMesh,
    stock::{
        Collision, MachineMoves, MoveClock, MoveRecord, ReplayCheckpointStore, ReplayInput,
        Settings, StockShape, StockSource, StockTransfer, SweepCompiler, SweepSpan, SweptStock,
        sweep_input_remembering,
    },
    tool::Tool,
};
use chipwise_kinematics::Kinematics;

use crate::{
    motion::JointMove,
    verdict::{RemovalAuthorization, Simulation, Unjudged, simulate_machine},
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
                let samples = movement
                    .samples_with_extent_until(machine, spacing, reach, canceled)
                    .map_err(|error| error.to_string())?;
                for pair in samples.windows(2) {
                    sweeps.check_canceled(canceled)?;
                    sweeps.span(tool, span(pair[0].f, pair[1].f, pair[0].pose, pair[1].pose))?;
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
    simulate_with_checkpoints(
        machine, moves, shape, tools, part, settings, transfer, removal, canceled, None,
    )
}

/// Verify the current motion while reusing ray-solver state at operation
/// boundaries. The final stock is judged anew for this part and authorization.
#[allow(clippy::too_many_arguments)]
pub fn simulate_with_checkpoints(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
    checkpoints: Option<&dyn ReplayCheckpointStore>,
) -> Result<Simulation, String> {
    let swept = sweep_joints(
        machine,
        moves,
        shape,
        tools,
        settings,
        transfer,
        canceled,
        checkpoints,
    )?;
    Simulation::judge(swept, part, settings.finish_tolerance, removal, canceled)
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
    sweep_with_checkpoints(
        machine, moves, shape, tools, part, settings, transfer, removal, canceled, None,
    )
}

/// Build an unjudged playback volume from the current motion and reusable
/// ray-solver prefixes. A prefix may originate from any matching compiled sweep.
#[allow(clippy::too_many_arguments)]
pub fn sweep_with_checkpoints(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    shape: StockShape,
    tools: &[Tool],
    part: Option<&PartMesh>,
    settings: Settings,
    transfer: Option<StockTransfer<'_>>,
    removal: Option<RemovalAuthorization>,
    canceled: &AtomicBool,
    checkpoints: Option<&dyn ReplayCheckpointStore>,
) -> Result<Unjudged, String> {
    let swept = sweep_joints(
        machine,
        moves,
        shape,
        tools,
        settings,
        transfer,
        canceled,
        checkpoints,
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
    checkpoints: Option<&dyn ReplayCheckpointStore>,
) -> Result<(SweptStock, Vec<Collision>), String> {
    let program = Joints { machine, moves };
    sweep_input_remembering(
        ReplayInput::Machine(&program, tools),
        StockSource::from_shape_and_transfer(shape, transfer),
        settings,
        canceled,
        checkpoints,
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
