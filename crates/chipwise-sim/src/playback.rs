//! Shared machine and segment encoding for HTTP and CLI playback consumers.

use std::collections::BTreeMap;

use chipwise_gcode::contract::{MachineConfig, RotaryAxis as ControllerRotary, TcpCodes};
use chipwise_kinematics::{JointName, Joints, Kinematics, Transform};
use chipwise_tools::{LinearAxis, Machine, RotarySide};
use serde::Serialize;

use crate::{
    motion::{JointMove, MotionProgram, MoveKind},
    tool::Tool,
};

/// Configure interpreter joint addresses and modal TCP commands from the physical machine profile.
pub fn configure_controller(
    config: &mut MachineConfig,
    profile: &Machine,
    initial: Joints,
) -> Result<(), String> {
    if let Some(rapid) = profile.max_rapid_mm_min {
        config.rapid_rate_mm_min = rapid;
    }
    for axis in profile.rotary_axes() {
        let name =
            JointName::parse(&axis.name).ok_or_else(|| format!("Unknown rotary {}", axis.name))?;
        let slot = match name {
            JointName::A => &mut config.rotary_a,
            JointName::B => &mut config.rotary_b,
            JointName::C => &mut config.rotary_c,
            _ => return Err(format!("{} is not a rotary joint", axis.name)),
        };
        let prior = slot.get_or_insert_with(ControllerRotary::default);
        prior.initial_deg = initial[name.index()];
        prior.wrapped = axis.wrapped;
        if let Some(rate) = axis.max_velocity {
            prior.rapid_rate_deg_min = rate * 60.;
        }
    }
    config.tcp = profile
        .tcp
        .as_ref()
        .map(|codes| {
            let (on, off) = codes.block_codes()?;
            Ok::<_, String>(TcpCodes { on, off })
        })
        .transpose()?;
    Ok(())
}

/// XYZ playback keeps the legacy A=0 slot. Other machines use their declared joints.
pub fn joint_names(machine: &dyn Kinematics) -> Vec<JointName> {
    let mut joints: Vec<_> = machine.joints().iter().map(|joint| joint.name).collect();
    if joints.len() == 3 {
        joints.push(JointName::A);
    }
    joints
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KinematicsView<'a> {
    kind: &'a str,
    work_from_part: Transform,
    rotary: Vec<RotaryView<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RotaryView<'a> {
    name: &'a str,
    axis: [f64; 3],
    center: [f64; 3],
    sign: f64,
    wrapped: bool,
    min: f64,
    max: f64,
    moves: RotarySide,
    parallel_to: LinearAxis,
}

pub fn kinematics(machine: &dyn Kinematics) -> KinematicsView<'_> {
    KinematicsView {
        kind: machine.kind(),
        work_from_part: machine.work_from_part(),
        rotary: machine
            .rotary()
            .iter()
            .map(|axis| RotaryView {
                name: &axis.name,
                axis: axis.direction(),
                center: axis.center,
                sign: axis.sign,
                wrapped: axis.wrapped,
                min: axis.min,
                max: axis.max,
                moves: axis.moves,
                parallel_to: axis.parallel_to(),
            })
            .collect(),
    }
}

#[derive(Serialize)]
pub struct Segments {
    count: usize,
    t0: Vec<f64>,
    t1: Vec<f64>,
    kind: Vec<u8>,
    interp: Vec<u8>,
    op: Vec<i64>,
    tool: Vec<i64>,
    line: Vec<usize>,
    from: Vec<f64>,
    to: Vec<f64>,
    arc: Arcs,
    #[serde(skip_serializing_if = "Splines::is_empty")]
    spline: Splines,
}

#[derive(Default, Serialize)]
struct Arcs {
    index: Vec<usize>,
    center: Vec<f64>,
    normal: Vec<f64>,
    sweep: Vec<f64>,
}

#[derive(Default, Serialize)]
struct Splines {
    index: Vec<usize>,
    controls: Vec<f64>,
}

impl Splines {
    fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

/// Bind decoded tool numbers to a geometry table in playback order. The
/// caller may include defined but unused tools in the returned table.
pub fn bind_tools(
    motion: &mut MotionProgram,
    tools: BTreeMap<u32, Tool>,
) -> Result<Vec<Tool>, String> {
    let numbers: Vec<_> = tools.keys().copied().collect();
    let indices = motion
        .tools
        .iter()
        .map(|number| {
            numbers
                .binary_search(number)
                .map_err(|_| format!("No simulation geometry for T{number}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(index) = motion
        .moves
        .iter()
        .filter_map(|movement| movement.tool)
        .find(|index| *index >= indices.len())
    {
        return Err(format!("Unknown tool index {index}"));
    }
    for movement in &mut motion.moves {
        movement.tool = movement.tool.map(|index| indices[index]);
    }
    motion.tools = numbers;
    Ok(tools.into_values().collect())
}

pub fn segments(moves: &[JointMove], joints: &[JointName]) -> Segments {
    let count = moves.len();
    let mut out = Segments {
        count,
        t0: Vec::with_capacity(count),
        t1: Vec::with_capacity(count),
        kind: Vec::with_capacity(count),
        interp: Vec::with_capacity(count),
        op: Vec::with_capacity(count),
        tool: Vec::with_capacity(count),
        line: Vec::with_capacity(count),
        from: Vec::with_capacity(count * joints.len()),
        to: Vec::with_capacity(count * joints.len()),
        arc: Arcs::default(),
        spline: Splines::default(),
    };
    for (i, motion) in moves.iter().enumerate() {
        out.t0.push(motion.t0);
        out.t1.push(motion.t1);
        out.kind.push(match motion.kind {
            MoveKind::Rapid => 0,
            MoveKind::Linear => 1,
            MoveKind::Arc {
                center,
                normal,
                sweep,
            } => {
                out.arc.index.push(i);
                out.arc.center.extend(center);
                out.arc.normal.extend(normal);
                out.arc.sweep.push(sweep);
                if sweep < 0. { 2 } else { 3 }
            }
            MoveKind::Spline(curve) => {
                out.spline.index.push(i);
                out.spline
                    .controls
                    .extend(curve.controls_work.into_iter().flatten());
                4
            }
        });
        out.interp.push(motion.interp as u8);
        out.op.push(motion.op.map_or(-1, |op| op as i64));
        out.tool.push(motion.tool.map_or(-1, |tool| tool as i64));
        out.line.push(motion.line);
        out.from
            .extend(joints.iter().map(|joint| motion.from[joint.index()]));
        out.to
            .extend(joints.iter().map(|joint| motion.to[joint.index()]));
    }
    out
}
