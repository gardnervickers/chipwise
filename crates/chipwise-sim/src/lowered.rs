//! Replay canonical toolpaths after lowering, before writing controller code.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use chipwise_kinematics::{
    Lowered, TcpMotion, TcpMove,
    lower::{Feed as CanonicalFeed, MoveKind as CanonicalKind},
};

use crate::motion::{Feed, JointMove, MoveKind, MoveSemantic, MoveSource};

/// Convert the lowered motion in execution order, including expanded cycles and repositions.
///
/// The result uses the tool and operation indices supplied by `lowered`. Replay it
/// with the same setup and kinematic chain as lowering. Motion time comes from
/// lowering, with zero gauge length when the tool has no gauge reference.
/// Machine events stay in `lowered`. Dwell and other timed pauses appear as gaps
/// between moves.
pub fn joint_moves(lowered: &Lowered) -> Vec<JointMove> {
    lowered
        .moves()
        .map(|motion| {
            timed_joint_move(
                lowered,
                motion,
                motion.start_s,
                motion.achievable_duration_s(),
            )
        })
        .collect()
}

/// Convert a single lowered move on a playback clock, using its duration
/// for both the move interval and the interpolation profile.
pub fn timed_joint_move(
    lowered: &Lowered,
    motion: &TcpMove,
    start_s: f64,
    duration_s: f64,
) -> JointMove {
    let kind = match motion.motion {
        TcpMotion::Rapid => MoveKind::Rapid,
        TcpMotion::Linear => MoveKind::Linear,
        TcpMotion::Arc {
            center,
            normal,
            sweep,
        } => MoveKind::Arc {
            center,
            normal,
            sweep,
        },
    };
    let mut replay =
        JointMove::new_tcp(kind, motion.from, motion.to, start_s, start_s + duration_s);
    replay.gauge_length = lowered
        .tools
        .get(motion.tool)
        .and_then(|tool| tool.gauge_length)
        .unwrap_or_default();
    replay.feed = match motion.feed {
        CanonicalFeed::Rapid => None,
        CanonicalFeed::PerMinute(feed) => Some(Feed::PerMin(feed)),
        CanonicalFeed::PerRevolution(feed) => Some(Feed::PerRev(feed)),
    };
    replay.spindle_rpm = motion.spindle_rpm;
    replay.tool = Some(motion.tool);
    replay.op = Some(motion.op);
    // A whole joined command cannot name just one of its sources.
    replay.source = motion.stations.is_empty().then_some(MoveSource {
        span: motion.source.span,
        index: motion.source.index,
    });
    replay.semantic = Some(move_semantic(motion.semantic));
    replay
}

/// Replay one command in its original source intervals, retaining the
/// single command's interpolation and clock. Interior stations are not
/// stops. Use this for findings and removal, and [timed_joint_move] for
/// comparisons that pair each command with one posted block.
pub fn timed_source_moves<'a>(
    lowered: &Lowered,
    motion: &'a TcpMove,
    start_s: f64,
    duration_s: f64,
) -> impl Iterator<Item = JointMove> + 'a {
    let command = timed_joint_move(lowered, motion, start_s, duration_s);
    motion.source_intervals().map(move |(source, [a, b])| {
        if motion.stations.is_empty() {
            return command;
        }
        let mut part = JointMove::new_tcp(
            MoveKind::Linear,
            command.joints_at(a),
            command.joints_at(b),
            command.time_at(a),
            command.time_at(b),
        );
        part.source = Some(MoveSource {
            span: source.span,
            index: source.index,
        });
        part.gauge_length = command.gauge_length;
        part.feed = command.feed;
        part.spindle_rpm = command.spindle_rpm;
        part.tool = command.tool;
        part.op = command.op;
        part.semantic = command.semantic;
        part
    })
}

/// The intent of a canonical move in either playback or posted replay.
pub fn move_semantic(kind: CanonicalKind) -> MoveSemantic {
    match kind {
        CanonicalKind::Rapid => MoveSemantic::Rapid,
        CanonicalKind::Lead => MoveSemantic::Lead,
        CanonicalKind::Plunge => MoveSemantic::Plunge,
        CanonicalKind::Ramp => MoveSemantic::Ramp,
        CanonicalKind::Cut => MoveSemantic::Cut,
        CanonicalKind::Link => MoveSemantic::Link,
        CanonicalKind::Retract => MoveSemantic::Retract,
    }
}
