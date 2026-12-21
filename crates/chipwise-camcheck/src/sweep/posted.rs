//! Map independently decoded TCP motion to shared sweep and L5 evidence.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::BTreeMap;

use chipwise_dexel::stock::PoseMove;
use chipwise_gcode::contract::Severity;
use chipwise_geom::{Point3, PointIn, Unit3, VecIn};
use chipwise_kinematics::{IDENTITY, Joint, LoweredItem, Pose, Setup, cross, dot, norm, sub};
use chipwise_post::tcp::commanded_config;
use chipwise_sim::{
    lowered::joint_moves,
    motion::{JointMove, MoveKind as SimMove, OperationLines, decode_with_tools},
};
use chipwise_toolpath::{MoveKind, RepositionReason};

use crate::{
    Case, Error,
    benchmark::{CutBlock, MotionProbe},
    gate::{DEFAULT_SPACING_FACTOR, Gate, Location, Threshold},
    metrics::{self, Metrics},
    posted::{DecodedProgram, PostedCase, PostedReplay, machine::Trace},
    sweep::{Level, Motion, MoveOrigin, sweep},
};

pub(crate) fn decode(posted: &PostedCase, spacing: f64) -> Result<DecodedProgram, Error> {
    let post = &posted.program;
    if post.checks.max_blend_deviation_mm > 0.0 && !posted.machine.bodies().is_empty() {
        return Err(Error::Oracle(
            "Cannot certify a blend envelope against moving machine bodies".into(),
        ));
    }
    let work = posted
        .machine
        .kinematics(&Setup {
            work_from_part: IDENTITY,
            ..posted.setup.clone()
        })
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let part = posted
        .machine
        .kinematics(&posted.setup)
        .map_err(|e| Error::Oracle(e.to_string()))?;
    let op_lines: Vec<_> = post
        .move_lines
        .iter()
        .filter_map(|entry| {
            let lines = entry.lines?;
            Some(OperationLines {
                first: lines.first,
                last: lines.last,
                op: entry.operation,
                planned_feed: None,
            })
        })
        .collect();
    let config = commanded_config(&post.machine_config, posted.setup.start_joints);
    let decoded = decode_with_tools(
        &post.text,
        &config,
        work.as_ref(),
        &op_lines,
        None,
        &post.gauge_lengths,
    );
    let inputs: Vec<_> = posted.lowered.moves().collect();
    let planned = joint_moves(&posted.lowered);
    let splines: BTreeMap<_, _> = posted
        .lowered
        .splines
        .iter()
        .map(|spline| ((spline.op, spline.source.span, spline.source.index), spline))
        .collect();
    if let Some(finding) = decoded.findings.iter().find(|f| {
        // The trace's independent travel checks use the supplied physical
        // offsets. Configuration-less warnings are retained by the post.
        f.severity == Severity::Error
    }) {
        let operation = finding
            .op
            .and_then(|i| posted.lowered.ops.get(i))
            .map_or("unknown", |op| &op.0);
        return Err(Error::Oracle(format!(
            "Operation {operation}, line {:?}: {}",
            finding.line, finding.message
        )));
    }
    // The turn to a tool's first index at its tool change is not planned
    // motion: the post's readback steps over it, and so does this pairing.
    let decoded_moves: Vec<_> = decoded
        .moves
        .iter()
        .filter(|motion| !post.rotary_position_lines.contains(&motion.line))
        .collect();
    if decoded_moves.len() != post.decoded_moves.len() {
        return Err(Error::Oracle(format!(
            "Simulator decoded {} moves; post readback decoded {}",
            decoded_moves.len(),
            post.decoded_moves.len()
        )));
    }
    let mut motion = Motion {
        cycle_time_s: decoded.total,
        cycle_time_jerk_s: post.cycle_time_jerk_s,
        max_winding_deg: decoded
            .winding_turns_by_axis
            .iter()
            .map(|(&axis, &turns)| (axis.to_ascii_uppercase(), turns * 360.0))
            .collect(),
        joint_velocity_warnings: Some(
            decoded
                .findings
                .iter()
                .filter(|f| f.severity == Severity::Warning && f.code == "tcp_joint_velocity")
                .count(),
        ),
        ..Motion::default()
    };
    let mut physical_lines = Vec::new();
    let mut commanded_rapid = Vec::new();
    let mut machine_trace = (!posted.machine.bodies().is_empty())
        .then(|| Trace::new(&posted.machine, &posted.setup, posted.rigid));
    let mut motion_probe = MotionProbe::default();
    motion_probe.result.rewind_count = posted
        .lowered
        .items
        .iter()
        .filter(|item| {
            matches!(item, LoweredItem::Reposition(reposition) if reposition.reason == RepositionReason::Rewind)
        })
        .count();
    let rotary_slots: Vec<_> = work
        .joints()
        .iter()
        .filter_map(|joint| joint.name.is_rotary().then_some(joint.name.index()))
        .collect();
    let mut tip_max: (f64, Option<Location>) = (0.0, None);
    let mut axis_max: (f64, Option<Location>) = (0.0, None);
    let mut axis_rad_max: (f64, Option<Location>) = (0.0, None);
    for (actual, map) in decoded_moves.into_iter().zip(&post.decoded_moves) {
        let canonical = inputs[map.move_index];
        let operation = &posted.lowered.ops[canonical.op].0;
        let tool = actual
            .tool
            .and_then(|i| decoded.tools.get(i).copied())
            .ok_or_else(|| {
                Error::Oracle(format!(
                    "Operation {operation}, line {} has no decoded tool",
                    map.line
                ))
            })?;
        let fail = |message: String| {
            Error::Oracle(format!(
                "Operation {operation}, line {}: {message}",
                map.line
            ))
        };
        if actual.line != map.line || actual.blend_mm != map.blend_mm {
            return Err(fail(format!(
                "Simulator reported line {} and blend {} mm for this motion",
                actual.line, actual.blend_mm
            )));
        }
        let spline = match (map.spline, actual.kind) {
            (true, SimMove::Spline(decoded)) => {
                let key = (canonical.op, canonical.source.span, canonical.source.index);
                let expected = splines
                    .get(&key)
                    .ok_or_else(|| fail("Decoded spline has no canonical curve".into()))?;
                Some((*expected, decoded))
            }
            (true, _) | (false, SimMove::Spline(_)) => {
                return Err(fail(
                    "Simulator and post readback disagree on spline motion".into(),
                ));
            }
            (false, _) => None,
        };
        let part_pose = |pose: Pose| to_part(posted, pose);
        let sample_pose = |f| part_pose(actual.pose(work.as_ref(), f));
        let extent = map.end_fraction - map.start_fraction;
        let progress = |f| map.start_fraction + extent * f;
        let rapid = actual.kind == SimMove::Rapid;
        // A joint line can cover several equal-progress chords. Keep
        // each sweep interval attached to the source it actually cuts.
        let source_at = |f| {
            let scaled = progress(f) * map.index_steps as f64;
            let step = (scaled as usize).min(map.index_steps - 1);
            (map.move_index + step, scaled - step as f64)
        };
        let make_origin = |from, to, f| {
            let (index, local) = source_at(f);
            origin(operation, inputs[index], from, to, local, rapid)
        };
        let mut samples = if actual.is_constant_axis_linear() {
            vec![
                (0.0, actual.t0, sample_pose(0.0)),
                (1.0, actual.t1, sample_pose(1.0)),
            ]
        } else {
            let samples = if let Some((expected, _)) = spline {
                actual.samples_with_chord_tolerance(
                    work.as_ref(),
                    spacing,
                    expected.chord_tolerance_mm,
                )
            } else {
                actual.samples(work.as_ref(), spacing)
            };
            samples
                .map_err(|e| fail(e.to_string()))?
                .into_iter()
                .map(|sample| (sample.f, sample.time, part_pose(sample.pose)))
                .collect()
        };
        // Include source stations in the decoded sweep. Evaluate the actual
        // controller path and clock, never the pre-rounding tip or feed.
        if !canonical.stations.is_empty() || (!rapid && map.index_steps > 1) {
            for step in 1..map.index_steps {
                let f = step as f64 / map.index_steps as f64;
                samples.push((f, actual.time_at(f), sample_pose(f)));
            }
            for &station in &canonical.stations {
                if map.start_fraction < station && station < map.end_fraction {
                    let f = (station - map.start_fraction) / extent;
                    samples.push((f, actual.time_at(f), sample_pose(f)));
                }
            }
            samples.sort_by(|a, b| a.0.total_cmp(&b.0));
            samples.dedup_by(|a, b| a.0 == b.0);
        }
        for (f, p) in samples
            .iter()
            .map(|&(f, _, pose)| (f, pose))
            .chain([0.25, 0.5, 0.75].into_iter().map(|f| (f, sample_pose(f))))
        {
            let expected_f = progress(f);
            let (index, local) = source_at(f);
            let mut expected = planned[index].pose(part.as_ref(), local);
            if let Some((spline, _)) = spline {
                expected.tip = spline.curve.point(expected_f).to_array();
            }
            // A rapid may chord further than a feed move, as the post
            // allows: that wider chord is clearance, not the cut surface.
            let rapid_allowance = if rapid {
                post.checks.rapid_chord_mm - post.checks.linearization_mm
            } else {
                0.0
            };
            let tip_error = (norm(sub(p.tip, expected.tip)) + actual.blend_mm
                - rapid_allowance.max(0.0))
            .max(0.0);
            let axis_error = norm(cross(p.axis, expected.axis)).atan2(dot(p.axis, expected.axis));
            let lever = posted.levers[&posted.lowered.tools[canonical.tool].id.0];
            let witness = || Location::from_origin(&make_origin(p, p, f), p.tip.into());
            if tip_error > tip_max.0 {
                tip_max = (tip_error, Some(witness()));
            }
            if axis_error > axis_rad_max.0 {
                axis_rad_max = (axis_error, Some(witness()));
            }
            if axis_error * lever > axis_max.0 {
                axis_max = (axis_error * lever, Some(witness()));
            }
            let physical = actual.physical_joints(work.as_ref(), f);
            for joint in work.joints() {
                let margin = limit_margin(posted, actual, *joint, physical[joint.name.index()]);
                if let Some(margin) = margin {
                    motion.joint_limit_margin = Some(
                        motion
                            .joint_limit_margin
                            .map_or(margin - actual.blend_mm, |m| {
                                m.min(margin - actual.blend_mm)
                            }),
                    );
                }
            }
        }
        if actual.has_rotary_motion() {
            // The midpoint has peak progress velocity on the simulator's
            // symmetric trapezoid (or its triangular limiting case).
            let half_width = 1e-6;
            let rate = 2.0 * half_width
                / (actual.time_at(0.5 + half_width) - actual.time_at(0.5 - half_width));
            for joint in work.joints().iter().filter(|joint| joint.name.is_rotary()) {
                let i = joint.name.index();
                let peak = rate * (actual.to[i] - actual.from[i]).abs();
                if !peak.is_finite()
                    || joint
                        .max_velocity
                        .is_some_and(|limit| peak > limit * 1.000_01)
                {
                    return Err(fail(format!(
                        "{} peak velocity {peak:.6} degrees/s exceeds the profile",
                        joint.name.as_str()
                    )));
                }
                motion.rotary_rate_max = motion.rotary_rate_max.max(peak);
            }
        }
        let (_, _, first) = samples[0];
        let (_, _, last) = samples[samples.len() - 1];
        if canonical.semantic == MoveKind::Cut {
            let source = make_origin(first, last, 1.0);
            let mut travel = [0.0; 3];
            for &i in &rotary_slots {
                travel[i - 3] = actual.to[i] - actual.from[i];
            }
            motion_probe.observe_cut(CutBlock {
                location: Location::from_origin(&source, source.to.tip),
                t0: actual.t0,
                t1: actual.t1,
                axes: [source.from.axis, source.to.axis],
                travel,
            });
        } else {
            motion_probe.end_cut();
            if canonical.flags.rewind
                && actual.has_rotary_motion()
                && motion_probe.result.rewind_location.is_none()
            {
                motion_probe.result.rewind_location = Some(Location::from_origin(
                    &make_origin(first, last, 1.0),
                    last.tip.into(),
                ));
            }
        }
        if let Some(trace) = &mut machine_trace {
            let start = motion.origins.len();
            trace.push(*actual, start..start + samples.len() - 1, tool);
        }
        for pair in samples.windows(2) {
            let [(f0, t0, from), (f1, t1, to)] = [pair[0], pair[1]];
            motion.moves.push(PoseMove {
                from,
                to,
                rapid: !canonical.semantic.is_cutting(),
                tool: Some(tool),
                op: Some(canonical.op),
                line: motion.origins.len() + 1,
                t0,
                t1,
            });
            let mut origin = make_origin(from, to, f0.midpoint(f1));
            origin.chord_bound_mm = actual.blend_mm;
            if let Some((_, curve)) = spline {
                origin.chord_bound_mm = curve.chord_error_bound() * (f1 - f0).powi(2);
            }
            motion.origins.push(origin);
            physical_lines.push(actual.line);
            commanded_rapid.push(rapid);
        }
    }
    motion.posted_motion = Some(motion_probe.result);
    let fidelity_limit = post.checks.rounding_mm + post.checks.linearization_mm + 1e-8;
    let min_lever = posted
        .levers
        .values()
        .copied()
        .filter(|l| *l > 0.0)
        .reduce(f64::min)
        .unwrap_or(1.0);
    let fidelity_gates = [
        ("l5/tip", "tip_deviation_mm", tip_max, fidelity_limit),
        (
            "l5/axis",
            "axis_lever_deviation_mm",
            axis_max,
            fidelity_limit,
        ),
        (
            "l5/axis_angle",
            "axis_deviation_rad",
            axis_rad_max,
            fidelity_limit / min_lever,
        ),
    ]
    .into_iter()
    .map(|(name, metric, (value, location), limit)| {
        Gate::at_most(name, metric, Some(value), limit, location)
    })
    .collect();
    Ok(DecodedProgram {
        motion,
        physical_lines,
        commanded_rapid,
        fidelity_gates,
        spacing_mm: spacing,
        machine_trace,
    })
}

pub(crate) fn measure(
    case: &Case,
    replay: &PostedReplay,
    spacing: f64,
    point_count: Option<usize>,
    include_engagement: bool,
) -> Result<Metrics, Error> {
    let mut metrics = metrics::measure(case, &replay.sweep, spacing, point_count)?;
    if include_engagement {
        let engagement =
            replay.engagement(case, replay.sweep.simulation.resolution_mm().max(0.25))?;
        metrics.engagement_max_deg = engagement.max_angle_deg;
        metrics.engagement_p95_deg = engagement.p95_angle_deg;
        metrics.axial_engagement_max_mm = engagement.max_axial_mm;
        metrics.air_cut_fraction = engagement.air_fraction;
        metrics.engagement_evidence = Some(engagement.evidence);
    }
    let physical = |line: usize| {
        line.checked_sub(1)
            .and_then(|i| replay.physical_lines.get(i).copied())
    };
    for collision in &mut metrics.collisions {
        collision.line = physical(collision.line).unwrap_or(collision.line);
    }
    for region in &mut metrics.regions {
        region.line = region.line.and_then(physical);
    }
    Ok(metrics)
}

pub(crate) fn compare_stock(
    case: &Case,
    posted: &PostedCase,
    after: &Metrics,
    spacing: f64,
) -> Result<Vec<Gate>, Error> {
    let baseline = sweep(case, Level::L3, spacing)?;
    let before = metrics::measure(case, &baseline, spacing, None)?;
    let post = &posted.program.checks;
    let distance = Threshold::with_spacing(
        post.rounding_mm + post.linearization_mm,
        DEFAULT_SPACING_FACTOR,
    )
    .limit(spacing);
    let area: f64 = (0..case.part.triangles().len())
        .filter_map(|i| case.part.triangle_area(i as u32))
        .sum();
    Ok([
        (
            "removed_volume_mm3",
            before.removed_volume_mm3,
            after.removed_volume_mm3,
            distance * area,
        ),
        (
            "leftover_volume_mm3",
            before.leftover_volume_mm3,
            after.leftover_volume_mm3,
            distance * area,
        ),
        (
            "leftover_max_mm",
            before.leftover_max_mm,
            after.leftover_max_mm,
            distance,
        ),
    ]
    .into_iter()
    .map(|(metric, a, b, limit)| {
        Gate::at_most(
            format!("l5/{metric}"),
            metric,
            Some((a - b).abs()),
            limit,
            None,
        )
    })
    .collect())
}

fn to_part(posted: &PostedCase, pose: Pose) -> Pose {
    let inverse = posted.rigid.inverse();
    Pose {
        tip: inverse
            .apply_point(PointIn::new(pose.tip.into()))
            .into_inner()
            .to_array(),
        axis: inverse
            .apply_vec(VecIn::new(pose.axis.into()))
            .into_inner()
            .to_array(),
    }
}

fn origin(
    op: &str,
    canonical: &chipwise_kinematics::TcpMove,
    from: Pose,
    to: Pose,
    fraction: f64,
    commanded_rapid: bool,
) -> MoveOrigin {
    let source = canonical.source_at(fraction);
    let pose = |p: Pose| chipwise_toolpath::Pose {
        tip: Point3::from_array(p.tip),
        axis: Unit3::new(p.axis.into()).unwrap_or(Unit3::Z),
    };
    MoveOrigin {
        op_id: op.to_owned(),
        span: source.span as usize,
        item: source.index as usize,
        kind: canonical.semantic,
        commanded_rapid,
        from: pose(from),
        to: pose(to),
        tag: canonical.tag.clone().unwrap_or_default(),
        chord_bound_mm: 0.0,
    }
}

fn limit_margin(posted: &PostedCase, motion: &JointMove, joint: Joint, value: f64) -> Option<f64> {
    let i = joint.name.index();
    let value = if joint.name.is_rotary() {
        value
    } else {
        value
            + posted.setup.work_offset.unwrap_or_default()[i]
            + if i == 2 { motion.gauge_length } else { 0.0 }
    };
    joint
        .min
        .map(|min| value - min)
        .into_iter()
        .chain(joint.max.map(|max| max - value))
        .reduce(f64::min)
}
