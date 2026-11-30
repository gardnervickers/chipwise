//! Tip-feed diagnostics for TCP timing and a preflight rotary-rate query.

use chipwise_geom::Vec3;
use chipwise_kinematics::{
    JointName, Joints, Kinematics, Lowered, MachineModel, Setup, Source, TcpMotion, TcpMove,
};
use chipwise_toolpath::{Feed, MoveKind, OpId};

use super::{FeedsError, positive};

/// Default threshold for counting cutting time at reduced tip feed.
pub const DEFAULT_BELOW_PROGRAMMED_FRACTION: f64 = 0.8;

/// Feed and timing of one TCP command, with its canonical provenance.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveFeedReport {
    /// Index into [FeedReport::operations].
    pub op: usize,
    /// Canonical span and item.
    pub source: Source,
    /// Canonical machining intent.
    pub kind: MoveKind,
    /// Original feed with its units preserved.
    pub feed: Feed,
    /// TCP tip path length in millimetres.
    pub tip_length_mm: f64,
    /// Programmed tip speed, absent when the rapid speed is unspecified.
    pub programmed_mm_min: Option<f64>,
    /// Tip path length divided by the duration recorded by lowering.
    pub effective_mm_min: f64,
    /// Effective divided by programmed tip feed, in [0, 1].
    pub cap_ratio: Option<f64>,
    /// Motion duration from lowering, in seconds.
    pub duration_s: f64,
    /// Extra duration due to rate limits, in seconds.
    pub cap_delay_s: f64,
    /// Whether lowering flagged the move as rate limited.
    pub rate_limited: bool,
    /// Rate-limiting joints where attributable, in XYZABC address order.
    pub limiting_joints: Vec<JointName>,
}

/// Counts, time and distance for an operation or the full program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedStats {
    /// Number of TCP motion commands, including expanded cycles and repositions.
    pub moves: usize,
    /// Number of commands flagged as rate limited by lowering.
    pub rate_limited_moves: usize,
    /// Number of rate-limited commands for which no joint could be identified.
    pub unattributed_caps: usize,
    /// Number of caps attributed to each joint in XYZABC address order.
    /// A single command can count toward multiple tied limits.
    pub caps_by_joint: [usize; 6],
    /// Sum of additional motion time due to rate caps.
    pub cap_delay_s: f64,
    /// Total cutting distance, including leads, entries and cycle advances.
    pub cutting_length_mm: f64,
    /// Cutting time at programmed feed before caps.
    pub programmed_cutting_time_s: f64,
    /// Actual cutting time after caps.
    pub cutting_time_s: f64,
    /// Actual cutting time strictly below the report's feed-ratio threshold.
    pub cutting_time_below_threshold_s: f64,
}

impl FeedStats {
    /// Cutting distance divided by programmed cutting time, in mm/min.
    pub fn programmed_cutting_mm_min(&self) -> Option<f64> {
        (self.programmed_cutting_time_s > 0.0)
            .then(|| 60.0 * (self.cutting_length_mm / self.programmed_cutting_time_s))
    }

    /// Cutting distance divided by actual cutting time, in mm/min.
    pub fn effective_cutting_mm_min(&self) -> Option<f64> {
        (self.cutting_time_s > 0.0).then(|| 60.0 * (self.cutting_length_mm / self.cutting_time_s))
    }

    /// Programmed divided by actual cutting time, in [0, 1].
    pub fn cutting_cap_ratio(&self) -> Option<f64> {
        (self.cutting_time_s > 0.0)
            .then(|| (self.programmed_cutting_time_s / self.cutting_time_s).min(1.0))
    }

    /// Share of actual cutting time below the report's threshold.
    pub fn cutting_share_below_threshold(&self) -> Option<f64> {
        (self.cutting_time_s > 0.0)
            .then(|| self.cutting_time_below_threshold_s / self.cutting_time_s)
    }

    fn add(&mut self, movement: &MoveFeedReport, nominal_s: f64, threshold: f64) {
        self.moves += 1;
        if movement.rate_limited {
            self.rate_limited_moves += 1;
            self.cap_delay_s += movement.cap_delay_s;
            self.unattributed_caps += usize::from(movement.limiting_joints.is_empty());
            for joint in &movement.limiting_joints {
                self.caps_by_joint[joint.index()] += 1;
            }
        }
        if movement.kind.is_cutting() {
            self.cutting_length_mm += movement.tip_length_mm;
            self.programmed_cutting_time_s += nominal_s;
            self.cutting_time_s += movement.duration_s;
            if movement.cap_ratio.is_some_and(|ratio| ratio < threshold) {
                self.cutting_time_below_threshold_s += movement.duration_s;
            }
        }
    }
}

/// Statistics for one canonical operation in input order.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationFeedReport {
    /// Canonical operation ID.
    pub op: OpId,
    /// Summary of its TCP motion commands.
    pub stats: FeedStats,
}

/// Feed metrics for a lowered TCP program.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedReport {
    /// Fraction of the programmed feed used for the cutting-time metric.
    pub below_programmed_fraction: f64,
    /// TCP commands in execution order.
    pub moves: Vec<MoveFeedReport>,
    /// Operations in input order.
    pub operations: Vec<OperationFeedReport>,
    /// Program-wide statistics.
    pub totals: FeedStats,
}

/// Read tip-feed timing from lowering, using the default reduction threshold.
///
/// Use [feed_report_with_machine] to include known rapid speeds and to
/// attribute caps to individual joints.
pub fn feed_report(lowered: &Lowered) -> Result<FeedReport, FeedsError> {
    build_report(lowered, None, DEFAULT_BELOW_PROGRAMMED_FRACTION)
}

/// Report tip-feed timing and joint attribution using the lowering machine
/// and mounting, and a reduction threshold in (0, 1].
///
/// Rotary travel time is exact for the commanded joint deltas. Linear travel
/// time can be attributed for straight motion with fixed orientations. The
/// derivative bounds used for arcs and simultaneous linear carriage movement
/// are internal to lowering, so caps matching neither a rotary nor a
/// fixed-orientation straight linear limit have no joint attribution.
pub fn feed_report_with_machine(
    lowered: &Lowered,
    machine: &MachineModel,
    setup: &Setup,
    below_programmed_fraction: f64,
) -> Result<FeedReport, FeedsError> {
    let kinematics = machine
        .kinematics(setup)
        .map_err(|_| FeedsError::InvalidInput("Invalid feed report mounting"))?;
    build_report(
        lowered,
        Some((machine, kinematics.as_ref())),
        below_programmed_fraction,
    )
}

fn build_report(
    lowered: &Lowered,
    machine: Option<(&MachineModel, &dyn Kinematics)>,
    threshold: f64,
) -> Result<FeedReport, FeedsError> {
    if !(threshold > 0.0 && threshold <= 1.0) {
        return Err(FeedsError::InvalidInput(
            "The feed reduction threshold must be in (0, 1]",
        ));
    }
    let mut report = FeedReport {
        below_programmed_fraction: threshold,
        moves: Vec::new(),
        operations: lowered
            .ops
            .iter()
            .map(|op| OperationFeedReport {
                op: op.clone(),
                stats: FeedStats::default(),
            })
            .collect(),
        totals: FeedStats::default(),
    };
    for command in lowered.moves() {
        let operation = report
            .operations
            .get_mut(command.op)
            .ok_or(FeedsError::InvalidInput("Unknown lowered operation index"))?;
        let (movement, nominal_s) = report_move(command, machine)?;
        operation.stats.add(&movement, nominal_s, threshold);
        report.totals.add(&movement, nominal_s, threshold);
        report.moves.push(movement);
    }
    if report.moves.is_empty() {
        return Err(FeedsError::InvalidInput(
            "The lowered program has no motion",
        ));
    }
    let totals = &report.totals;
    if [
        totals.cap_delay_s,
        totals.cutting_length_mm,
        totals.programmed_cutting_time_s,
        totals.cutting_time_s,
    ]
    .into_iter()
    .any(|value| !value.is_finite())
    {
        return Err(FeedsError::InvalidInput("Feed report totals overflow"));
    }
    Ok(report)
}

fn report_move(
    command: &TcpMove,
    machine: Option<(&MachineModel, &dyn Kinematics)>,
) -> Result<(MoveFeedReport, f64), FeedsError> {
    let duration_s = command.duration_s;
    positive(duration_s, "Invalid TCP duration")?;
    let tip_length_mm = tip_length(command)?;
    let programmed_mm_min = match command.feed {
        Feed::Rapid if command.semantic.is_cutting() => {
            return Err(FeedsError::InvalidInput("A cutting move uses rapid feed"));
        }
        Feed::Rapid => machine.and_then(|(m, _)| m.machine().max_rapid_mm_min),
        Feed::PerMinute(feed) => Some(feed),
        Feed::PerRevolution(feed) => {
            let rpm = command.spindle_rpm.unwrap_or_default();
            positive(rpm, "Per-revolution feed requires a positive spindle speed")?;
            Some(feed * rpm)
        }
    };
    if let Some(feed) = programmed_mm_min {
        positive(feed, "Invalid TCP programmed feed")?;
    }
    let effective_mm_min = 60.0 * tip_length_mm / duration_s;
    let nominal_s = programmed_mm_min.map_or(0.0, |feed| 60.0 * tip_length_mm / feed);
    if !effective_mm_min.is_finite() || !nominal_s.is_finite() {
        return Err(FeedsError::InvalidInput("TCP feed is not representable"));
    }
    let rate_limited = command.flags.rate_limited;
    let cap_ratio = programmed_mm_min.map(|_| {
        if (nominal_s - duration_s).abs() <= duration_s * 1e-12 {
            1.0
        } else {
            (nominal_s / duration_s).min(1.0)
        }
    });
    let cap_delay_s = if rate_limited && programmed_mm_min.is_some() {
        (duration_s - nominal_s).max(0.0)
    } else {
        0.0
    };
    let limiting_joints = match machine {
        Some((machine, kin)) if rate_limited => identify_joints(command, machine, kin)?,
        _ => Vec::new(),
    };
    Ok((
        MoveFeedReport {
            op: command.op,
            source: command.source,
            kind: command.semantic,
            feed: command.feed,
            tip_length_mm,
            programmed_mm_min,
            effective_mm_min,
            cap_ratio,
            duration_s,
            cap_delay_s,
            rate_limited,
            limiting_joints,
        },
        nominal_s,
    ))
}

fn tip_length(command: &TcpMove) -> Result<f64, FeedsError> {
    validate_joints(command.from, command.to)?;
    let from = tip(command.from);
    let to = tip(command.to);
    let length = match command.motion {
        TcpMotion::Arc {
            center,
            normal,
            sweep,
        } => {
            positive(sweep, "Invalid TCP arc sweep")?;
            let center = Vec3::from_array(center);
            let normal = Vec3::from_array(normal);
            if !center.is_finite() || !normal.is_normalized() {
                return Err(FeedsError::InvalidInput("Invalid TCP arc frame"));
            }
            let radius = normal
                .cross(from - center)
                .length()
                .min(normal.cross(to - center).length());
            positive(radius, "Invalid TCP arc radius")?;
            (radius * sweep).hypot((to - from).dot(normal))
        }
        TcpMotion::Linear | TcpMotion::Rapid => {
            let delta = to - from;
            delta.x.hypot(delta.y).hypot(delta.z)
        }
    };
    if !length.is_finite() {
        return Err(FeedsError::InvalidInput(
            "The TCP path length is not representable",
        ));
    }
    Ok(length)
}

fn identify_joints(
    command: &TcpMove,
    machine: &MachineModel,
    kinematics: &dyn Kinematics,
) -> Result<Vec<JointName>, FeedsError> {
    let matches_duration =
        |seconds: f64| (seconds - command.duration_s).abs() <= 1e-9 * command.duration_s;
    let mut joints = Vec::new();
    let mut rotates = false;
    for timing in rotary_times(machine, command.from, command.to) {
        let (joint, seconds) = timing?;
        rotates = true;
        if matches_duration(seconds) {
            joints.push(joint);
        }
    }
    if !rotates && !matches!(command.motion, TcpMotion::Arc { .. }) {
        // With a fixed rotary setting the carriage transform is affine.
        // Gauge length and work offset cancel in the endpoint difference.
        let carriage = |joints| kinematics.joints_for_tip(tip(joints).to_array(), joints, 0.0);
        let from = carriage(command.from);
        let to = carriage(command.to);
        for axis in machine.linear() {
            let i = axis.name.index();
            if axis
                .max_velocity
                .is_some_and(|rate| matches_duration((to[i] - from[i]).abs() / rate))
            {
                joints.push(axis.name);
            }
        }
    }
    joints.sort_unstable_by_key(|joint| joint.index());
    Ok(joints)
}

/// Maximum tip feed allowed by rotary velocity for a given TCP segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotaryFeedCeiling {
    /// Maximum tip speed in mm/min.
    pub feed_mm_min: f64,
    /// The rotary with the greatest travel time. Ties use address order.
    pub joint: JointName,
}

/// Estimate the rotary-only tip-feed ceiling for a segment before lowering.
///
/// For a path length `L` in mm, a joint traveling `|Δq|` degrees at
/// `ωmax` degrees/s allows `60 * L * ωmax / |Δq|` mm/min. The
/// tightest limit wins. Unwrapped joint angles preserve winding. For a
/// wrapped move at radius R the ceiling is R times the angular rate.
/// Returns `None` when every configured rotary is stationary.
pub fn rotary_feed_ceiling(
    machine: &MachineModel,
    from: Joints,
    to: Joints,
    tip_path_mm: f64,
) -> Result<Option<RotaryFeedCeiling>, FeedsError> {
    positive(tip_path_mm, "Tip path length must be positive and finite")?;
    validate_joints(from, to)?;
    let mut limit: Option<(JointName, f64)> = None;
    for timing in rotary_times(machine, from, to) {
        let (joint, seconds) = timing?;
        if limit.is_none_or(|(current, time)| {
            seconds > time || (seconds == time && joint.index() < current.index())
        }) {
            limit = Some((joint, seconds));
        }
    }
    limit
        .map(|(joint, seconds)| {
            let feed_mm_min = 60.0 * (tip_path_mm / seconds);
            positive(feed_mm_min, "Rotary feed ceiling is not representable")?;
            Ok(RotaryFeedCeiling { feed_mm_min, joint })
        })
        .transpose()
}

fn rotary_times(
    machine: &MachineModel,
    from: Joints,
    to: Joints,
) -> impl Iterator<Item = Result<(JointName, f64), FeedsError>> + '_ {
    machine
        .rotaries()
        .iter()
        .map(move |axis| {
            let i = axis.name.index();
            (axis, (to[i] - from[i]).abs())
        })
        .filter(|&(_, delta)| delta > 0.0)
        .map(|(axis, delta)| {
            let rate = axis.max_rate.ok_or(FeedsError::InvalidInput(
                "The machine profile has no rate for a moving rotary",
            ))?;
            let seconds = delta / rate;
            positive(seconds, "Rotary motion time is not representable")?;
            Ok((axis.name, seconds))
        })
}

fn validate_joints(from: Joints, to: Joints) -> Result<(), FeedsError> {
    if from.into_iter().chain(to).any(|value| !value.is_finite()) {
        return Err(FeedsError::InvalidInput("Non-finite TCP joint coordinate"));
    }
    Ok(())
}

fn tip([x, y, z, ..]: Joints) -> Vec3 {
    Vec3::new(x, y, z)
}
