//! Replay caller-supplied part-frame motions through the same dexel sweep.

use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::AtomicBool,
};

use chipwise_geom::array::{Pose, add, cross, dot, norm, normalize, rotate, scale, sub};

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
    let mut traversed = HashSet::new();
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
            // The first identical Cartesian cut owns the removal timestamp.
            // Repeating its cylindrical bands in either direction only
            // traverses stock already removed by that first move.
            if let Some(key) = retrace_key(tool, from, to)
                && tool_layers.iter().all(|layer| {
                    matches!(layer.radius, crate::tool::Radius::Linear { slope: 0.0, .. })
                })
                && !traversed.insert(key)
            {
                continue;
            }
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

type RetraceKey = (u32, [u64; 3], [[u64; 3]; 2]);

fn retrace_key(tool: u32, from: Pose, to: Pose) -> Option<RetraceKey> {
    if from.axis != to.axis {
        return None;
    }
    let axis = from.axis.iter().position(|value| value.abs() == 1.0)?;
    if from.tip[axis] != to.tip[axis] || (0..3).any(|i| i != axis && from.axis[i] != 0.0) {
        return None;
    }
    let key = |point: [f64; 3]| point.map(|coordinate| (coordinate + 0.0).to_bits());
    let a = key(from.tip);
    let b = key(to.tip);
    Some((tool, key(from.axis), [a.min(b), a.max(b)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_retrace_requires_the_same_tool_axis_and_depth() {
        let pose = |x, z| Pose {
            tip: [x, 0.0, z],
            axis: [0.0, 0.0, 1.0],
        };
        let (a, b) = (pose(0.0, 1.0), pose(3.0, 1.0));
        assert_eq!(retrace_key(1, a, b), retrace_key(1, b, a));
        assert_ne!(retrace_key(1, a, b), retrace_key(2, a, b));
        assert!(retrace_key(1, a, pose(3.0, 2.0)).is_none());
    }
}
