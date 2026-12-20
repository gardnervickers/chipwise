//! Replay caller-supplied part-frame motions through the same dexel sweep.

use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::AtomicBool,
};

use chipwise_geom::array::{Pose, add, cross, dot, norm, normalize, rotate, scale, sub};

use super::{
    Grid, MAX_SWEEPS, PoseMove, RecordedSweep, SweepError, SweepMeta, append_span, check_batch,
    check_canceled,
};
use crate::{
    sweep::{Outer, Sweep, Turn},
    tool::{Component, Layer, Radius},
};

/// The share of the grid pitch by which a move swept as a turn may differ
/// from the move as given: the arc's stand-off from the chord the tip is
/// taken to follow, plus the sliver a bare cutter's wedge leaves above its
/// top rim.
const TURN_SLACK_PITCHES: f64 = 0.25;

pub(super) fn compile(
    moves: &[PoseMove],
    layers: &BTreeMap<u32, Vec<Layer>>,
    grid: Grid,
    canceled: &AtomicBool,
) -> Result<Vec<RecordedSweep>, SweepError> {
    let spacing = grid.pitch.into_iter().reduce(f64::min).unwrap();
    compile_with(moves, layers, grid, canceled, TURN_SLACK_PITCHES * spacing)
}

/// [compile] with the most a move swept as a turn may differ from the move
/// as given, in millimetres. Zero cuts every turn into straight pieces.
fn compile_with(
    moves: &[PoseMove],
    layers: &BTreeMap<u32, Vec<Layer>>,
    grid: Grid,
    canceled: &AtomicBool,
    turn_slack: f64,
) -> Result<Vec<RecordedSweep>, SweepError> {
    let spacing = grid.pitch.into_iter().reduce(f64::min).unwrap();
    let mut sweeps = Vec::new();
    let mut previous_end = 0.0;
    let mut traversed = HashSet::new();
    // The last move, when it was swept as a turn. Its last pose is recorded
    // only once the next move is known not to carry the turn on.
    let mut last_turn: Option<LastTurn> = None;
    // Turning moves, those swept as turns, their layers swept as rings and
    // as pieces, and turns that carried on the one before.
    let mut tally = [0usize; 5];
    for (index, movement) in moves.iter().enumerate() {
        check_canceled(canceled)?;
        let last = last_turn.take();
        if !movement.t0.is_finite()
            || !movement.t1.is_finite()
            || movement.t0 < previous_end
            || movement.t1 < movement.t0
        {
            return Err(format!("Pose move {index} has unordered or invalid time bounds").into());
        }
        previous_end = movement.t1;
        let from = validated_pose(movement.from, index)?;
        let to = validated_pose(movement.to, index)?;
        let Some(tool) = movement.tool else {
            if movement.rapid {
                finish_turn(&mut sweeps, last)?;
                continue;
            }
            return Err(format!("Pose move {index} has no selected cutter").into());
        };
        let tool_layers = layers
            .get(&tool)
            .ok_or_else(|| format!("Pose move {index} has no geometry for T{tool}"))?;
        let all_layers = tool_layers;
        let joins_turn = last.as_ref().is_some_and(|last| {
            last.tool == tool && last.to.tip == from.tip && last.to.axis == from.axis
        });
        let delta = sub(to.tip, from.tip);
        let axis = cross(from.axis, to.axis);
        let dot_product = dot(from.axis, to.axis);
        let angle = norm(axis).atan2(dot_product);
        let meta = SweepMeta {
            motion: index,
            line: movement.line,
            rapid: movement.rapid,
            rotary: angle > 0.0,
            interpolation_error: 0.0,
        };
        if angle <= 1e-14 {
            finish_turn(&mut sweeps, last)?;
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
            )
            .into());
        }
        let rotation_axis = normalize(axis).unwrap();
        tally[0] += 1;
        // A tool turning about a line it points through, as on a rotary
        // ring cut: its cylindrical layers sweep wedges of rings, which
        // need no subdivision. Other layers are cut into straight pieces.
        let turned;
        let tool_layers = match pure_turn(from, to, angle, turn_slack) {
            Some(Ring { reach, sag, offset }) => {
                // A turn that carries on the last one, the same way about
                // the same centre, makes one arc with it. An arc covers the
                // tool at every pose along it but its two ends, so the pose
                // between the two moves is not recorded. Turns about centres
                // shifted by their offsets meet at a pose neither covers.
                tally[1] += 1;
                let centre = ring_centre(from, reach, offset);
                match last {
                    Some(last)
                        if joins_turn
                            && dot(last.line, rotation_axis) > 1.0 - 1e-12
                            && (last.reach - reach).abs() <= 1e-9 * (1.0 + reach)
                            && norm(sub(last.centre, centre)) <= 1e-9 * (1.0 + reach) =>
                    {
                        tally[4] += 1;
                    }
                    last => finish_turn(&mut sweeps, last)?,
                }
                let (rings, other): (Vec<_>, Vec<_>) = tool_layers
                    .iter()
                    .map(|layer| {
                        (
                            *layer,
                            ring_reach(
                                layer,
                                tool_layers,
                                reach,
                                turn_slack - sag - 0.5 * norm(offset),
                            ),
                        )
                    })
                    .partition(|(_, outer)| outer.is_some());
                tally[2] += rings.len();
                tally[3] += other.len();
                // A turn that starts where the last one ended starts at a
                // pose that is covered already: by the last turn's arc when
                // this one carries it on, or by its recorded last pose.
                let mut at_last = Vec::new();
                for (layer, outer) in rings {
                    let outer = outer.expect("a layer swept as a ring");
                    append_turn(
                        &mut sweeps,
                        &mut at_last,
                        layer,
                        outer,
                        grid,
                        meta,
                        [from, to],
                        !joins_turn,
                        rotation_axis,
                        angle,
                        reach,
                        offset,
                    )?;
                }
                last_turn = Some(LastTurn {
                    tool,
                    to,
                    line: rotation_axis,
                    centre,
                    reach,
                    at_last,
                });
                if other.is_empty() {
                    continue;
                }
                turned = other
                    .into_iter()
                    .map(|(layer, _)| layer)
                    .collect::<Vec<_>>();
                &turned
            }
            None => {
                finish_turn(&mut sweeps, last)?;
                tool_layers
            }
        };
        // Each layer is cut into as many pieces as its own far end needs,
        // so a short ball or flute is not cut as finely as a long holder.
        // A ball tip that a cutter at least as wide stands on turns inside
        // the whole ball, whose upper half lies in that cutter. A sphere
        // needs no turning: it follows its centre in as few pieces as keep
        // that path within the slack.
        let pieces_for = |layer: &Layer| match whole_ball(layer, all_layers) {
            Some(center) if turn_slack > 0.0 => (1..=64)
                .find(|&k| {
                    center * (1.0 - chipwise_trig::cos(0.5 * angle / k as f64)) <= turn_slack
                })
                .unwrap_or(64),
            _ => ((norm(delta) + (layer.high + layer.max_radius) * angle) / (0.5 * spacing))
                .max(angle / 0.5f64.to_radians())
                .ceil() as usize,
        };
        // Layers above meet stock first on a move up the tool, so at one
        // time they are swept first; on a move down, the tip is.
        let upward = dot(delta, add(from.axis, to.axis)) > 0.0;
        let mut spans = Vec::new();
        for (order, layer) in tool_layers.iter().enumerate() {
            let count = pieces_for(layer);
            if count > MAX_SWEEPS {
                return Err(SweepError {
                    motion: Some(index),
                    cause: super::SweepCause::Budget,
                    message: "Pose move exceeds the subdivision budget".into(),
                });
            }
            spans.extend((0..count).map(|part| (part as f64 / count as f64, order, part, count)));
        }
        spans.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(if upward { b.1.cmp(&a.1) } else { a.1.cmp(&b.1) })
        });
        let pose_at = |part: usize, count: usize| {
            if part == 0 {
                from
            } else if part == count {
                to
            } else {
                let f = part as f64 / count as f64;
                Pose {
                    tip: add(from.tip, scale(delta, f)),
                    axis: rotate(from.axis, rotation_axis, angle * f),
                }
            }
        };
        for (i, &(f0, order, part, count)) in spans.iter().enumerate() {
            if i % 64 == 0 {
                check_canceled(canceled)?;
            }
            let layer = &tool_layers[order];
            let ends = [pose_at(part, count), pose_at(part + 1, count)];
            let f1 = (part + 1) as f64 / count as f64;
            if turn_slack > 0.0 && whole_ball(layer, all_layers).is_some() {
                append_ball(&mut sweeps, layer, all_layers, grid, meta, [f0, f1], ends)?;
            } else {
                append_span(
                    &mut sweeps,
                    std::slice::from_ref(layer),
                    grid,
                    meta,
                    [f0, f1],
                    ends[0],
                    ends[1],
                )?;
            }
        }
    }
    finish_turn(&mut sweeps, last_turn)?;
    if tally[0] > 0 && std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "planning stock: {} of {} turning moves swept as turns ({} carried on), {} layers as rings and {} as pieces, {} sweeps",
            tally[1],
            tally[0],
            tally[4],
            tally[2],
            tally[3],
            sweeps.len()
        );
    }
    Ok(sweeps)
}

/// A move swept as a turn, and the sweeps of the tool at its last pose.
struct LastTurn {
    tool: u32,
    to: Pose,
    line: [f64; 3],
    centre: [f64; 3],
    reach: f64,
    at_last: Vec<RecordedSweep>,
}

/// Record the last pose of a turn that the next move does not carry on.
fn finish_turn(sweeps: &mut Vec<RecordedSweep>, last: Option<LastTurn>) -> Result<(), SweepError> {
    let Some(last) = last else {
        return Ok(());
    };
    check_batch(sweeps.len(), &last.at_last, 0)?;
    sweeps.extend(last.at_last);
    Ok(())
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

/// The radius of a layer that is a plain cylinder.
fn cylindrical(layer: &Layer) -> Option<f64> {
    match layer.radius {
        Radius::Linear { at_low, slope } if slope == 0.0 => Some(at_low),
        _ => None,
    }
}

/// The centre's height above the tip of a ball tip layer that a cutter at
/// least as wide and at least as tall as the ball's radius stands on, or
/// `None` for any other layer. The whole ball then lies inside the tool.
fn whole_ball(layer: &Layer, layers: &[Layer]) -> Option<f64> {
    let Radius::Sphere { radius, center } = layer.radius else {
        return None;
    };
    (layer.component == Component::Cutter
        && layer.low == center - radius
        && layer.high == center
        && layers.iter().any(|above| {
            above.low == layer.high
                && above.component == Component::Cutter
                && above.high - above.low >= radius
                && cylindrical(above).is_some_and(|wide| wide >= radius)
        }))
    .then_some(center)
}

/// Record a ball tip swept whole from its centre at one pose to its centre
/// at another, along the straight line between them.
fn append_ball(
    sweeps: &mut Vec<RecordedSweep>,
    layer: &Layer,
    layers: &[Layer],
    grid: Grid,
    meta: SweepMeta,
    [f0, f1]: [f64; 2],
    [from, to]: [Pose; 2],
) -> Result<(), SweepError> {
    let center = whole_ball(layer, layers).expect("a whole ball");
    let Radius::Sphere { radius, .. } = layer.radius else {
        unreachable!("a ball layer");
    };
    let whole = Layer {
        low: center - radius,
        high: center + radius,
        ..*layer
    };
    // Any axis carries a sphere; place each tip so the centre is exact.
    let axis = from.axis;
    let at = |pose: Pose| Pose {
        tip: sub(add(pose.tip, scale(pose.axis, center)), scale(axis, center)),
        axis,
    };
    let sweep = Sweep::new(at(from), at(to), axis, whole);
    if (0..3).any(|i| sweep.min[i] > grid.max[i] || sweep.max[i] < grid.min[i]) {
        return Ok(());
    }
    if sweeps.len() == MAX_SWEEPS {
        return Err(SweepError::budget(meta.motion));
    }
    sweeps.push(RecordedSweep {
        sweep,
        motion: meta.motion,
        f0,
        f1,
        component: layer.component,
        rotary: meta.rotary,
        collision: meta.rapid,
    });
    Ok(())
}

/// How far out the wedge of a layer of a turning tool reaches, or `None`
/// for a layer that is cut into straight pieces instead.
///
/// - A layer that is not a plain cylinder has no wedge.
/// - A layer that does not cut reaches to the ball, which holds all of it,
///   so none of its contact is missed.
/// - A cutter never reaches past its top face, so it removes nothing it
///   does not touch. That leaves out a sliver above its top rim, of height
///   R² / (2 outer). The sliver is inside a layer at least as wide standing
///   straight on top of the cutter, whose own wedge then covers it. A cutter
///   with no such layer is swept as a wedge only when the sliver is within
///   `slack`.
fn ring_reach(layer: &Layer, layers: &[Layer], reach: f64, slack: f64) -> Option<Outer> {
    let radius = cylindrical(layer)?;
    if layer.component != Component::Cutter {
        return Some(Outer::Ball);
    }
    let covered = layers.iter().any(|above| {
        above.low == layer.high
            && above.high > above.low
            && cylindrical(above).is_some_and(|wide| wide >= radius)
    });
    let sliver = radius * radius / (2.0 * (reach + layer.high));
    (covered || sliver <= slack).then_some(Outer::Top)
}

/// A move swept as a ring about the line it turns the tool about.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ring {
    /// The distance of the tip from the line.
    reach: f64,
    /// How far the arc stands off the chord between the tips.
    sag: f64,
    /// What the tip's move adds to a turn at that reach: an advance along
    /// the line, as on a helix, or a change of reach, as where the tool
    /// drops onto a surface that is not round.
    offset: [f64; 3],
}

/// The ring of a move that turns the tool about a `line` it points
/// through, when the move differs from a turn at one reach by little.
///
/// The ring is swept about the line shifted by half the move's `offset`, so
/// it meets each end pose half the offset away, and in between stands off
/// the move by at most that and the arc's stand-off from its chord. Within
/// `slack`, that is the difference a move swept as a turn may make. Each
/// end pose is still swept where it is.
fn pure_turn(from: Pose, to: Pose, angle: f64, slack: f64) -> Option<Ring> {
    let delta = sub(to.tip, from.tip);
    let spin = sub(to.axis, from.axis);
    let reach = dot(delta, spin) / dot(spin, spin);
    let offset = sub(delta, scale(spin, reach));
    let sag = reach * (1.0 - chipwise_trig::cos(0.5 * angle));
    (reach.is_finite() && reach > 0.0 && slack > 0.0 && sag + 0.5 * norm(offset) <= slack)
        .then_some(Ring { reach, sag, offset })
}

/// The point on the line a ring turns about, shifted halfway along what the
/// move adds to a turn at its reach.
fn ring_centre(from: Pose, reach: f64, offset: [f64; 3]) -> [f64; 3] {
    add(sub(from.tip, scale(from.axis, reach)), scale(offset, 0.5))
}

/// Record a cylindrical layer of a tool turning about a line: the layer at
/// the first pose if asked for, and the two halves of the wedge it sweeps.
/// The layer at the last pose goes to `at_last`, to be recorded if the turn
/// ends there.
#[allow(clippy::too_many_arguments)]
fn append_turn(
    sweeps: &mut Vec<RecordedSweep>,
    at_last: &mut Vec<RecordedSweep>,
    layer: Layer,
    outer: Outer,
    grid: Grid,
    meta: SweepMeta,
    [from, to]: [Pose; 2],
    at_first: bool,
    line: [f64; 3],
    angle: f64,
    reach: f64,
    offset: [f64; 3],
) -> Result<(), SweepError> {
    let centre = ring_centre(from, reach, offset);
    let radius = cylindrical(&layer).expect("a cylindrical layer");
    let halves = Turn::halves(
        centre,
        line,
        from.axis,
        angle,
        [reach + layer.low, reach + layer.high],
        radius,
        outer,
    );
    let still = |pose: Pose| Sweep::new(pose, pose, pose.axis, layer);
    let record = |sweep: Sweep, [f0, f1]: [f64; 2]| {
        (0..3)
            .all(|i| sweep.min[i] <= grid.max[i] && sweep.max[i] >= grid.min[i])
            .then_some(RecordedSweep {
                sweep,
                motion: meta.motion,
                f0,
                f1,
                component: layer.component,
                rotary: meta.rotary,
                collision: meta.rapid || layer.component != Component::Cutter,
            })
    };
    let records = [
        at_first.then(|| record(still(from), [0.0, 0.0])).flatten(),
        record(Sweep::turned(halves[0], layer), [0.0, 1.0]),
        record(Sweep::turned(halves[1], layer), [0.0, 1.0]),
    ];
    for recorded in records.into_iter().flatten() {
        if sweeps.len() == MAX_SWEEPS {
            return Err(SweepError::budget(meta.motion));
        }
        sweeps.push(recorded);
    }
    at_last.extend(record(still(to), [1.0, 1.0]));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_budget_names_first_overflowing_move_in_rebound_batch() {
        let layer = Layer {
            low: 0.0,
            high: 2.0,
            radius: Radius::Linear {
                at_low: 1.0,
                slope: 0.0,
            },
            max_radius: 1.0,
            component: Component::Cutter,
        };
        let pose = Pose {
            tip: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
        };
        let record = |motion| RecordedSweep {
            sweep: Sweep::new(pose, pose, pose.axis, layer),
            motion,
            f0: 0.0,
            f1: 1.0,
            component: Component::Cutter,
            collision: false,
            rotary: true,
        };
        let batch = [record(1), record(1), record(4)];
        assert!(check_batch(MAX_SWEEPS - 3, &batch, 8).is_ok());
        let failure = check_batch(MAX_SWEEPS - 2, &batch, 8).unwrap_err();
        assert_eq!(failure.motion, Some(12));
        assert_eq!(
            failure.describe(|i| (Some(3), 90 + i)),
            "Program exceeds the simulator sweep budget at move 13, operation 4, line 102"
        );
        // A deferred turn end is already in program coordinates.
        assert_eq!(
            check_batch(MAX_SWEEPS, &batch, 0).unwrap_err().motion,
            Some(1)
        );
    }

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

    /// The removed runs of every fourth ray of a grid, per ray axis.
    fn removed(sweeps: &[RecordedSweep], grid: Grid) -> Vec<Vec<[f64; 2]>> {
        let mut rays = Vec::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for a in (0..grid.dims[u]).step_by(4) {
                for b in (0..grid.dims[v]).step_by(4) {
                    let mut point = [0.0; 3];
                    point[u] = grid.min[u] + (a as f64 + 0.5) * grid.pitch[u];
                    point[v] = grid.min[v] + (b as f64 + 0.5) * grid.pitch[v];
                    let limits = crate::sweep::Range::new(grid.min[axis], grid.max[axis]);
                    let mut runs: Vec<[f64; 2]> = sweeps
                        .iter()
                        .filter(|record| {
                            point[u] >= record.sweep.min[u]
                                && point[u] <= record.sweep.max[u]
                                && point[v] >= record.sweep.min[v]
                                && point[v] <= record.sweep.max[v]
                        })
                        .flat_map(|record| {
                            let mut ranges = Vec::new();
                            record
                                .sweep
                                .along(axis)
                                .ranges(point, limits, &mut ranges, |_| true);
                            ranges.into_iter().map(|range| [range.low, range.high])
                        })
                        .collect();
                    runs.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    let mut merged: Vec<[f64; 2]> = Vec::new();
                    for run in runs {
                        match merged.last_mut() {
                            Some(last) if run[0] <= last[1] => last[1] = last[1].max(run[1]),
                            _ => merged.push(run),
                        }
                    }
                    rays.push(merged);
                }
            }
        }
        rays
    }

    /// The length two sets of sorted, separate runs share.
    fn shared(a: &[[f64; 2]], b: &[[f64; 2]]) -> f64 {
        a.iter()
            .flat_map(|a| b.iter().map(|b| (a[1].min(b[1]) - a[0].max(b[0])).max(0.0)))
            .sum()
    }

    /// A flat cutter turned about a line it points through removes the same
    /// stock whether its turn is swept as wedges of a ring or cut into
    /// straight pieces, to within the pieces' own resolution and the sliver
    /// above the cutter's top rim, and takes fewer sweeps.
    #[test]
    fn a_turn_swept_as_a_ring_matches_its_straight_pieces() {
        let grid = Grid::new([-34.0; 3], [34.0; 3], 0.5).unwrap();
        let cutter = Layer {
            low: 0.0,
            high: 20.0,
            radius: Radius::Linear {
                at_low: 4.0,
                slope: 0.0,
            },
            max_radius: 4.0,
            component: Component::Cutter,
        };
        let layers = BTreeMap::from([(1, vec![cutter])]);
        // Lines along X, Y and a skew direction, at several reaches and
        // angles per move, over 150 degrees.
        let skew = normalize([1.0, 2.0, -1.0]).unwrap();
        for (line, reach, step_deg) in [
            ([1.0, 0.0, 0.0], 12.0, 6.0_f64),
            ([1.0, 0.0, 0.0], 8.0, 10.0),
            ([0.0, 1.0, 0.0], 12.0, 7.5),
            (skew, 10.0, 6.0),
        ] {
            let first = normalize(cross(line, [0.3, 0.5, 0.8])).unwrap();
            let count = (150.0 / step_deg) as usize;
            let poses: Vec<Pose> = (0..=count)
                .map(|index| {
                    let axis = rotate(first, line, (step_deg * index as f64).to_radians());
                    Pose {
                        tip: scale(axis, reach),
                        axis,
                    }
                })
                .collect();
            let moves: Vec<PoseMove> = poses
                .windows(2)
                .enumerate()
                .map(|(index, pair)| PoseMove {
                    from: pair[0],
                    to: pair[1],
                    rapid: false,
                    tool: Some(1),
                    op: None,
                    line: index,
                    t0: index as f64,
                    t1: index as f64 + 1.0,
                })
                .collect();
            let canceled = AtomicBool::new(false);
            // Far above any sag here, so every move is swept as a turn.
            let ring = compile_with(&moves, &layers, grid, &canceled, 1.0).unwrap();
            let pieces = compile_with(&moves, &layers, grid, &canceled, 0.0).unwrap();
            // Two halves per move, and the arc's first and last pose.
            assert_eq!(ring.len(), 2 * count + 2);
            assert!(pieces.len() > 4 * ring.len(), "{} pieces", pieces.len());
            let (ring, pieces) = (removed(&ring, grid), removed(&pieces, grid));
            let length = |runs: &[[f64; 2]]| runs.iter().map(|run| run[1] - run[0]).sum::<f64>();
            let (mut total, mut apart) = (0.0, 0.0);
            for (ring, pieces) in ring.iter().zip(&pieces) {
                total += length(pieces);
                apart += length(ring) + length(pieces) - 2.0 * shared(ring, pieces);
            }
            assert!(total > 500.0, "{total}");
            // They differ by the chords' sag, the pieces' half-pitch steps
            // and the sliver above the top rim, all thin against the cut.
            assert!(apart < 0.03 * total, "{apart} of {total} mm apart");
        }
    }

    /// A helix, the tool turning about a line while its tip advances a little
    /// along it, is swept as rings about the line through each move's middle.
    /// It removes what straight pieces remove to within half an advance. Its
    /// moves turn about centres an advance apart, so none carries on the
    /// last, whose end pose is swept. So is a tool dropped onto a flat as it
    /// turns, whose reach changes from move to move. A move that adds more
    /// than the slack allows is cut into pieces.
    #[test]
    fn a_helix_swept_as_rings_matches_its_straight_pieces() {
        let grid = Grid::new([-34.0; 3], [34.0; 3], 0.5).unwrap();
        let cutter = Layer {
            low: 0.0,
            high: 20.0,
            radius: Radius::Linear {
                at_low: 4.0,
                slope: 0.0,
            },
            max_radius: 4.0,
            component: Component::Cutter,
        };
        let layers = BTreeMap::from([(1, vec![cutter])]);
        let line = [1.0, 0.0, 0.0];
        let first = normalize(cross(line, [0.3, 0.5, 0.8])).unwrap();
        // One turn in 6° moves, advancing 0.05 mm along X per move.
        let helix = |advance: f64, across: f64| -> Vec<PoseMove> {
            let pose = |index: usize| {
                let axis = rotate(first, line, (6.0 * index as f64).to_radians());
                let along = [-1.5 + advance * index as f64, across * index as f64, 0.0];
                Pose {
                    tip: add(along, scale(axis, 12.0)),
                    axis,
                }
            };
            (0..60)
                .map(|index| PoseMove {
                    from: pose(index),
                    to: pose(index + 1),
                    rapid: false,
                    tool: Some(1),
                    op: None,
                    line: index,
                    t0: index as f64,
                    t1: index as f64 + 1.0,
                })
                .collect()
        };
        let canceled = AtomicBool::new(false);
        let moves = helix(0.05, 0.0);
        let ring = compile_with(&moves, &layers, grid, &canceled, 1.0).unwrap();
        let pieces = compile_with(&moves, &layers, grid, &canceled, 0.0).unwrap();
        // Two halves and the last pose per move, and the helix's first pose.
        assert_eq!(ring.len(), 3 * 60 + 1);
        assert!(pieces.len() > 4 * ring.len(), "{} pieces", pieces.len());
        let (ring, pieces) = (removed(&ring, grid), removed(&pieces, grid));
        let length = |runs: &[[f64; 2]]| runs.iter().map(|run| run[1] - run[0]).sum::<f64>();
        let (mut total, mut apart) = (0.0, 0.0);
        for (ring, pieces) in ring.iter().zip(&pieces) {
            total += length(pieces);
            apart += length(ring) + length(pieces) - 2.0 * shared(ring, pieces);
        }
        assert!(total > 500.0, "{total}");
        assert!(apart < 0.03 * total, "{apart} of {total} mm apart");
        // The arc of a 6° move 12 mm out stands 0.016 mm off its chord.
        let turn = |moves: &[PoseMove], slack| {
            pure_turn(moves[0].from, moves[0].to, 6f64.to_radians(), slack)
        };
        let ring = turn(&helix(0.05, 0.0), 0.05).expect("a helix within the slack");
        assert!((norm(ring.offset) - 0.05).abs() < 1e-12 && (ring.reach - 12.0).abs() < 1e-9);
        assert_eq!(turn(&helix(0.08, 0.0), 0.05), None);
        assert!(turn(&helix(0.0, 0.01), 0.05).is_some());
        assert_eq!(turn(&helix(0.0, 0.08), 0.05), None);

        // A ball dropped radially onto a flat 10 mm from the line, as a
        // rotary finish rings a face that is not round: the reach changes
        // with the angle, a few hundredths of a millimetre per 2° move.
        let flat = |index: usize| {
            let degrees = -16.0 + 2.0 * index as f64;
            let axis = rotate([0.0, 0.0, 1.0], line, degrees.to_radians());
            Pose {
                tip: scale(axis, 10.0 / chipwise_trig::cos(degrees.to_radians())),
                axis,
            }
        };
        let moves: Vec<PoseMove> = (0..16)
            .map(|index| PoseMove {
                from: flat(index),
                to: flat(index + 1),
                rapid: false,
                tool: Some(1),
                op: None,
                line: index,
                t0: index as f64,
                t1: index as f64 + 1.0,
            })
            .collect();
        // A shank as wide as the cutter covers the sliver above its rim.
        let shank = Layer {
            low: 20.0,
            high: 40.0,
            component: Component::Holder,
            ..cutter
        };
        let layers = BTreeMap::from([(1, vec![cutter, shank])]);
        let slack = 0.25 * 0.5;
        let ring = compile_with(&moves, &layers, grid, &canceled, slack).unwrap();
        let pieces = compile_with(&moves, &layers, grid, &canceled, 0.0).unwrap();
        // For each layer, two halves and the last pose per move, and the
        // first pose: each move turns about its own centre.
        assert_eq!(ring.len(), 2 * (3 * 16 + 1), "{} sweeps", ring.len());
        assert!(pieces.len() > 2 * ring.len(), "{} pieces", pieces.len());
        let (ring, pieces) = (removed(&ring, grid), removed(&pieces, grid));
        let (mut total, mut apart) = (0.0, 0.0);
        for (ring, pieces) in ring.iter().zip(&pieces) {
            total += length(pieces);
            apart += length(ring) + length(pieces) - 2.0 * shared(ring, pieces);
        }
        assert!(total > 100.0, "{total}");
        assert!(apart < 0.03 * total, "{apart} of {total} mm apart");
    }

    /// A ball mill turning about a line while it drops onto a flat, as a
    /// rotary finish does: its ball is swept whole along its centre in one
    /// piece per move, and removes what straight pieces of the whole tool
    /// remove.
    #[test]
    fn a_turning_ball_is_swept_whole_along_its_centre() {
        let grid = Grid::new([-34.0; 3], [34.0; 3], 0.5).unwrap();
        let ball = Layer {
            low: 0.0,
            high: 3.0,
            radius: Radius::Sphere {
                radius: 3.0,
                center: 3.0,
            },
            max_radius: 3.0,
            component: Component::Cutter,
        };
        let flute = Layer {
            low: 3.0,
            high: 20.0,
            radius: Radius::Linear {
                at_low: 3.0,
                slope: 0.0,
            },
            max_radius: 3.0,
            component: Component::Cutter,
        };
        let shank = Layer {
            low: 20.0,
            high: 40.0,
            component: Component::Holder,
            ..flute
        };
        let layers = BTreeMap::from([(1, vec![ball, flute, shank])]);
        let line = [1.0, 0.0, 0.0];
        // Dropped onto a flat 10 mm from the line, 3° per move: the reach
        // changes too much per move for a ring, so every layer is pieced.
        let flat = |index: usize| {
            let degrees = -24.0 + 3.0 * index as f64;
            let axis = rotate([0.0, 0.0, 1.0], line, degrees.to_radians());
            Pose {
                tip: add(
                    [0.3 * index as f64, 0.0, 0.0],
                    scale(axis, 10.0 / chipwise_trig::cos(degrees.to_radians())),
                ),
                axis,
            }
        };
        let moves: Vec<PoseMove> = (0..16)
            .map(|index| PoseMove {
                from: flat(index),
                to: flat(index + 1),
                rapid: false,
                tool: Some(1),
                op: None,
                line: index,
                t0: index as f64,
                t1: index as f64 + 1.0,
            })
            .collect();
        let canceled = AtomicBool::new(false);
        let whole = compile_with(&moves, &layers, grid, &canceled, 0.125).unwrap();
        let pieces = compile_with(&moves, &layers, grid, &canceled, 0.0).unwrap();
        let balls = |sweeps: &[RecordedSweep]| {
            sweeps
                .iter()
                .filter(|record| record.sweep.max[2] - record.sweep.min[2] < 12.0)
                .count()
        };
        assert!(
            balls(&whole) * 4 < balls(&pieces),
            "{} {}",
            balls(&whole),
            balls(&pieces)
        );
        let (whole, pieces) = (removed(&whole, grid), removed(&pieces, grid));
        let length = |runs: &[[f64; 2]]| runs.iter().map(|run| run[1] - run[0]).sum::<f64>();
        let (mut total, mut apart) = (0.0, 0.0);
        for (whole, pieces) in whole.iter().zip(&pieces) {
            total += length(pieces);
            apart += length(whole) + length(pieces) - 2.0 * shared(whole, pieces);
        }
        assert!(total > 100.0, "{total}");
        assert!(apart < 0.03 * total, "{apart} of {total} mm apart");
    }

    /// A bare cutter is swept as a wedge only while the sliver above its
    /// top rim is within the slack; a layer at least as wide straight on
    /// top covers the sliver; a layer that does not cut takes the ball.
    #[test]
    fn a_layer_is_swept_as_a_ring_only_where_that_loses_nothing() {
        let layer = |low: f64, high: f64, radius: f64, component| Layer {
            low,
            high,
            radius: Radius::Linear {
                at_low: radius,
                slope: 0.0,
            },
            max_radius: radius,
            component,
        };
        let cutter = layer(0.0, 20.0, 4.0, Component::Cutter);
        // 4² / (2 (12 + 20)) = 0.25 mm.
        assert_eq!(ring_reach(&cutter, &[cutter], 12.0, 0.25), Some(Outer::Top));
        assert_eq!(ring_reach(&cutter, &[cutter], 12.0, 0.25 - 1e-9), None);
        let shank = layer(20.0, 40.0, 4.0, Component::Holder);
        let thin = layer(20.0, 40.0, 3.0, Component::Holder);
        let apart = layer(21.0, 40.0, 4.0, Component::Holder);
        assert_eq!(
            ring_reach(&cutter, &[cutter, shank], 12.0, 0.0),
            Some(Outer::Top)
        );
        assert_eq!(ring_reach(&cutter, &[cutter, thin], 12.0, 0.0), None);
        assert_eq!(ring_reach(&cutter, &[cutter, apart], 12.0, 0.0), None);
        assert_eq!(
            ring_reach(&shank, &[cutter, shank], 12.0, 0.0),
            Some(Outer::Ball)
        );
        let cone = Layer {
            radius: Radius::Linear {
                at_low: 4.0,
                slope: 0.5,
            },
            ..shank
        };
        assert_eq!(ring_reach(&cone, &[cutter, cone], 12.0, 1.0), None);
    }

    /// Turning cuts through the stock replay: continuing densely and through
    /// the changed rays alone give the same stock, removal and contacts, and
    /// the ring sweep removes what straight pieces remove.
    #[test]
    fn turns_replay_the_same_densely_and_sparsely() {
        use super::super::{
            Settings, StockShape,
            planning::{
                ProfileSlab, SlabRadius, sweep, sweep_prepared_with_cutting_inset,
                sweep_with_cutting_inset,
            },
        };

        let shape = StockShape::Box {
            min: [-4.0; 3],
            max: [4.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slab = |z: [f64; 2], radius: f64, component| ProfileSlab {
            z,
            radius: SlabRadius::Linear {
                low: radius,
                high: radius,
            },
            component,
        };
        let slabs = BTreeMap::from([(
            1,
            vec![
                slab([0.0, 2.0], 0.75, Component::Cutter),
                slab([2.0, 3.0], 1.0, Component::Holder),
            ],
        )]);
        // The tip 2 mm from the X axis, turning about it in 10° moves: the
        // holder dips into the block's corners.
        let pose = |degrees: f64| {
            let axis = rotate([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], degrees.to_radians());
            Pose {
                tip: add([1.0, 0.0, 0.0], scale(axis, 2.0)),
                axis,
            }
        };
        let start = || sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let (mut dense, mut sparse) = (start(), start());
        let (mut removed, mut collisions) = (0.0, 0);
        for index in 0..18 {
            let motion = [PoseMove {
                from: pose(10.0 * index as f64),
                to: pose(10.0 * (index + 1) as f64),
                rapid: false,
                tool: Some(1),
                op: Some(index),
                line: index,
                t0: index as f64,
                t1: (index + 1) as f64,
            }];
            let full =
                sweep_with_cutting_inset(&motion, shape, &slabs, settings, Some(&dense), Some(0.0))
                    .unwrap();
            let delta = sweep_prepared_with_cutting_inset(
                &motion,
                shape,
                &slabs,
                settings,
                &sparse,
                Some(0.0),
            )
            .unwrap();
            assert_eq!(full.removed_mm3.to_bits(), delta.removed_mm3.to_bits());
            assert_eq!(
                format!("{:?}", full.collisions),
                format!("{:?}", delta.collisions)
            );
            assert_eq!(
                full.stock.remaining_mm3().to_bits(),
                delta.stock.remaining_mm3().to_bits()
            );
            removed += full.removed_mm3;
            collisions += full.collisions.len();
            dense = full.stock;
            sparse = delta.stock;
        }
        assert!(collisions > 0);
        // Half a ring of a 1.5 mm wide cutter between 2 and 4 mm, and the
        // holder's corners: about π/2 (4² - 2²) 1.5 = 28 mm³ and more.
        assert!(removed > 25.0 && removed < 45.0, "{removed}");
    }

    /// Four rings of a held end mill around a bar-sized block, replayed
    /// through the planning stock: in moves short enough to sweep as turns,
    /// and in moves just too long, which are cut into straight pieces. The
    /// same rings come out of the stock either way, and the turns take a
    /// fraction of the time.
    #[test]
    fn ring_cuts_replay_faster_as_turns() {
        use super::super::{
            Settings, StockShape,
            planning::{ProfileSlab, SlabRadius, sweep},
        };

        let shape = StockShape::Box {
            min: [-24.0; 3],
            max: [24.0; 3],
        };
        let settings = Settings {
            spacing: Some(0.3),
            ..Settings::default()
        };
        let slab = |z: [f64; 2], radius: f64, component| ProfileSlab {
            z,
            radius: SlabRadius::Linear {
                low: radius,
                high: radius,
            },
            component,
        };
        let slabs = BTreeMap::from([(
            1,
            vec![
                slab([0.0, 20.0], 4.0, Component::Cutter),
                slab([20.0, 40.0], 4.0, Component::Holder),
                slab([40.0, 70.0], 15.0, Component::Holder),
            ],
        )]);
        // The tip 15 mm from the X axis: a chord of 6° stands 0.02 mm off
        // its arc, inside a quarter of the pitch; one of 9° 0.046 mm, also
        // inside; one of 12° 0.082 mm, outside.
        let rings = |step_deg: f64| -> Vec<PoseMove> {
            let per_ring = (360.0 / step_deg) as usize;
            (0..4)
                .flat_map(|ring| (0..per_ring).map(move |index| (ring, index)))
                .enumerate()
                .map(|(line, (ring, index))| {
                    let pose = |index: usize| {
                        let axis = rotate(
                            [0.0, 1.0, 0.0],
                            [1.0, 0.0, 0.0],
                            (step_deg * index as f64).to_radians(),
                        );
                        Pose {
                            tip: add([-6.0 + 4.0 * ring as f64, 0.0, 0.0], scale(axis, 15.0)),
                            axis,
                        }
                    };
                    PoseMove {
                        from: pose(index),
                        to: pose(index + 1),
                        rapid: false,
                        tool: Some(1),
                        op: Some(0),
                        line,
                        t0: line as f64,
                        t1: line as f64 + 1.0,
                    }
                })
                .collect()
        };
        let replay = |step_deg: f64| {
            let moves = rings(step_deg);
            let started = std::time::Instant::now();
            let swept = sweep(&moves, shape, &slabs, settings, None).unwrap();
            (started.elapsed(), swept.removed_mm3, swept.collisions.len())
        };
        let (turn_time, turn_removed, turn_contacts) = replay(9.0);
        let (piece_time, piece_removed, piece_contacts) = replay(12.0);
        eprintln!("four rings: {turn_time:?} as turns, {piece_time:?} as pieces");
        assert_eq!((turn_contacts, piece_contacts), (0, 0));
        // Four 8 mm wide rings from 15 mm out to the block's faces and
        // corners, 4 mm apart, so they overlap into one band.
        assert!(turn_removed > 10_000.0, "{turn_removed}");
        assert!(
            (turn_removed - piece_removed).abs() < 0.01 * piece_removed,
            "{turn_removed} against {piece_removed}"
        );
        assert!(
            turn_time * 3 < piece_time,
            "{turn_time:?} against {piece_time:?}"
        );
    }
}
