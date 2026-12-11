//! Limit feed using the controller-rounded interpolation from independent readback.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use chipwise_gcode::contract::{Interpolation, Plane, Severity};
use chipwise_gcode::linuxcnc::ControllerState;

use chipwise_kinematics::{TcpMotion, lower::timing::TcpPath};

use super::{
    Error, ErrorKind, FeedLimit, JointVelocityWarning, Request,
    emit::{Plan, Rate},
    joints,
    readback::{decode, located},
};

/// Limit one stretch's feeds, reading the stretch as emitted from `entry`,
/// the state the stretch before it left as emitted. Returns the state this
/// stretch leaves: `Err` where the program cannot be cut after it.
pub(super) fn apply(
    request: &Request<'_>,
    plan: &mut Plan<'_>,
    policy: FeedLimit,
    entry: Option<&ControllerState>,
    last: bool,
) -> Result<Result<Option<ControllerState>, ()>, Error> {
    if !plan.multi {
        return Ok(Ok(None));
    }
    let read = decode(plan, &plan.posted.text, entry, last);
    let exit = read.exit.filter(|_| !read.ended).map(Some).ok_or(());
    let decoded = read.traced.program;
    if decoded
        .diagnostics
        .iter()
        .any(|f| f.severity == Severity::Error)
    {
        // Verification reports the interpreter's error with its source location.
        return Ok(exit);
    }
    let fail = |line, message: &str| {
        located(
            request,
            plan,
            Some(line),
            ErrorKind::FeedLimit,
            message.into(),
        )
    };
    let mut caps = BTreeMap::<usize, f64>::new();
    let mut warnings = BTreeMap::<(usize, usize), JointVelocityWarning>::new();
    let mut rotary_distances = BTreeMap::new();
    for segment in &decoded.segments {
        if segment.interpolation != Interpolation::Tcp || segment.is_dwell() || segment.is_rapid() {
            continue;
        }
        let line = segment.line;
        let (Some(feed_per_min), Some(word)) = (
            segment.feed_deg_min.or(segment.feed_mm_min),
            segment
                .feed_per_rev
                .or(segment.feed_deg_min)
                .or(segment.feed_mm_min),
        ) else {
            continue;
        };
        let from = joints(segment.start_work, segment.start_rotary());
        let to = joints(segment.end_work, segment.end_rotary());
        let motion = segment
            .arc
            .as_ref()
            .map_or(TcpMotion::Linear, |arc| TcpMotion::Arc {
                center: arc.center_work,
                normal: match arc.plane {
                    Plane::Xy => [0.0, 0.0, 1.0],
                    Plane::Zx => [0.0, 1.0, 0.0],
                    Plane::Yz => [1.0, 0.0, 0.0],
                },
                sweep: arc.sweep_radians,
            });
        let path = TcpPath::new(from, to, motion);
        let distance = path.commanded_distance();
        if distance == 0.0 {
            continue;
        }
        let gauge = segment
            .tool
            .and_then(|tool| plan.posted.gauge_lengths.get(&tool))
            .copied()
            .unwrap_or_default();
        let offset = |mut machine: [f64; 6], work: [f64; 6]| {
            machine[2] += segment
                .tool_length_offset
                .map_or(0.0, |length| length.length_mm);
            std::array::from_fn(|i| machine[i] - work[i])
        };
        let trace = path
            .trace(
                plan.kin.as_ref(),
                gauge,
                [
                    offset(
                        joints(segment.start_machine, segment.start_machine_rotary()),
                        from,
                    ),
                    offset(
                        joints(segment.end_machine, segment.end_machine_rotary()),
                        to,
                    ),
                ],
                || false,
            )
            .ok_or_else(|| {
                fail(
                    line,
                    "TCP interpolation exceeds the joint velocity trace budget",
                )
            })?;
        if policy == FeedLimit::Warn {
            for warning in
                trace.velocity_warnings(plan.kin.as_ref(), feed_per_min / (60.0 * distance))
            {
                warnings
                    .entry((line, warning.joint.index()))
                    .and_modify(|current| {
                        current.requested = current.requested.max(warning.requested)
                    })
                    .or_insert_with(|| JointVelocityWarning {
                        line,
                        joint: warning.joint.as_str().to_ascii_uppercase(),
                        requested: warning.requested,
                        limit: warning.limit,
                    });
            }
            continue;
        }
        let spindle = if segment.feed_per_rev.is_some() {
            segment.spindle_rpm
        } else {
            1.0
        };
        let cap = trace.velocity_limit(plan.kin.as_ref()) * (60.0 * distance) / spindle;
        if word > cap {
            if segment.cycle.as_deref() == Some("G84") {
                return Err(fail(
                    line,
                    "A rate-limited synchronized tap requires a lower programmed spindle speed",
                ));
            }
            caps.entry(line)
                .and_modify(|current| *current = current.min(cap))
                .or_insert(cap);
            if segment.feed_deg_min.is_some() {
                rotary_distances.insert(line, distance);
            }
        }
    }
    let format = plan.feed_format;
    let quantum = format.quantum();
    let scale = 10_f64.powi(format.decimals as i32);
    let mut replacements = BTreeMap::new();
    for (line, cap) in caps {
        let mut feed = (cap * scale).floor() / scale;
        if feed > cap {
            feed -= quantum;
        }
        if !feed.is_finite() || feed <= 0.0 {
            return Err(fail(
                line,
                "The joint-limited feed is below the post's positive feed resolution",
            ));
        }
        let word = format
            .word('F', feed)
            .map_err(|message| fail(line, &message))?;
        replacements.insert(line, (feed, word));
    }
    if !replacements.is_empty() {
        let mut text = String::with_capacity(plan.posted.text.len());
        for (index, block) in plan.posted.text.lines().enumerate() {
            let line = index + 1;
            if let Some((_, feed_word)) = replacements.get(&line) {
                let (prefix, _) = block
                    .rsplit_once(" F")
                    .ok_or_else(|| fail(line, "The limited block has no explicit feed word"))?;
                text.push_str(prefix);
                text.push(' ');
                text.push_str(feed_word);
            } else {
                text.push_str(block);
            }
            text.push('\n');
        }
        plan.posted.text = text;
        for piece in &mut plan.pieces {
            let Some(&(feed, _)) = replacements.get(&piece.line) else {
                continue;
            };
            piece.rate = match piece.rate {
                Rate::Rapid => Rate::Rapid,
                Rate::Linear(_) => Rate::Linear(feed),
                Rate::PerRev { rpm, .. } => Rate::PerRev { feed, rpm },
                rate @ Rate::Inverse { .. } => rate,
                Rate::Rotary { seconds, .. } => Rate::Rotary {
                    feed,
                    seconds: rotary_distances
                        .get(&piece.line)
                        .map_or(seconds, |distance| 60.0 * distance / feed),
                },
            };
        }
    }
    plan.posted.joint_velocity_warnings = warnings.into_values().collect();
    Ok(exit)
}
