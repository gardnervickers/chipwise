//! Replay caller-supplied part-frame motions through the same dexel sweep.

use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_kinematics::{Pose, add, cross, dot, norm, normalize, rotate, scale, sub};

use super::{Grid, MAX_SWEEPS, PoseMove, RecordedSweep, SweepMeta, append_span, check_canceled};
use crate::tool::Layer;

pub(super) fn compile(
    moves: &[PoseMove],
    layers: &BTreeMap<u32, Vec<Layer>>,
    grid: Grid,
    canceled: &AtomicBool,
) -> Result<Vec<RecordedSweep>, String> {
    let spacing = grid.pitch.into_iter().reduce(f64::min).unwrap();
    let mut sweeps = Vec::new();
    let mut previous_end = 0.0;
    for (index, movement) in moves.iter().enumerate() {
        check_canceled(canceled)?;
        if !movement.t0.is_finite()
            || !movement.t1.is_finite()
            || movement.t0 < previous_end
            || movement.t1 < movement.t0
        {
            return Err(format!(
                "Pose move {index} has unordered or invalid time bounds"
            ));
        }
        previous_end = movement.t1;
        let from = validated_pose(movement.from, index)?;
        let to = validated_pose(movement.to, index)?;
        let Some(tool) = movement.tool else {
            if movement.rapid {
                continue;
            }
            return Err(format!("Pose move {index} has no selected cutter"));
        };
        let tool_layers = layers
            .get(&tool)
            .ok_or_else(|| format!("Pose move {index} has no geometry for T{tool}"))?;
        let delta = sub(to.tip, from.tip);
        let axis = cross(from.axis, to.axis);
        let dot_product = dot(from.axis, to.axis);
        let angle = norm(axis).atan2(dot_product);
        let meta = SweepMeta {
            motion: index,
            line: movement.line,
            rapid: movement.rapid,
            rotary: angle > 0.0,
        };
        if angle <= 1e-14 {
            append_span(&mut sweeps, tool_layers, grid, meta, [0.0, 1.0], from, to)?;
            continue;
        }
        if angle >= std::f64::consts::PI - 1e-10 {
            return Err(format!(
                "Pose move {index} needs an intermediate axis between opposite directions"
            ));
        }
        let rotation_axis = normalize(axis).unwrap();
        let extent = tool_layers
            .iter()
            .map(|layer| layer.high + layer.max_radius)
            .fold(0.0, f64::max);
        let pieces = ((norm(delta) + extent * angle) / (0.5 * spacing))
            .max(angle / 0.5f64.to_radians())
            .ceil() as usize;
        if pieces > MAX_SWEEPS {
            return Err(format!("Pose move {index} exceeds the subdivision budget"));
        }
        let mut previous = from;
        for part in 0..pieces {
            check_canceled(canceled)?;
            let f0 = part as f64 / pieces as f64;
            let f1 = (part + 1) as f64 / pieces as f64;
            let pose = if part + 1 == pieces {
                to
            } else {
                Pose {
                    tip: add(from.tip, scale(delta, f1)),
                    axis: rotate(from.axis, rotation_axis, angle * f1),
                }
            };
            append_span(
                &mut sweeps,
                tool_layers,
                grid,
                meta,
                [f0, f1],
                previous,
                pose,
            )?;
            previous = pose;
        }
    }
    Ok(sweeps)
}

fn validated_pose(pose: Pose, index: usize) -> Result<Pose, String> {
    if !pose.tip.into_iter().all(f64::is_finite) {
        return Err(format!("Pose move {index} has invalid tip coordinates"));
    }
    let axis = normalize(pose.axis)
        .ok_or_else(|| format!("Pose move {index} has an invalid tool axis"))?;
    Ok(Pose {
        tip: pose.tip,
        axis,
    })
}
