use super::{FeedsError, OperationFeeds, positive};
use chipwise_toolpath::{
    CycleKind, Feed, MachineEvent, Move, MoveKind, Span, SpindleDirection, Toolpath,
    ValidateOptions,
};

/// How assignment treats existing positive, finite programmed feeds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssignmentMode {
    /// Replace every feed and update authored spindle starts.
    #[default]
    Overwrite,
    /// Preserve authored feeds and spindle starts. Zero and rapid on cutting
    /// motion or cycles are placeholders.
    FillMissing,
}

/// Canonical feed assignment settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssignmentPolicy {
    /// How to handle an authored rate.
    pub mode: AssignmentMode,
    /// Default direction if a spindle start must be inserted.
    pub spindle_direction: SpindleDirection,
    /// Toolpath validation settings for this operation.
    pub validation: ValidateOptions,
}

impl Default for AssignmentPolicy {
    fn default() -> Self {
        Self {
            mode: AssignmentMode::Overwrite,
            spindle_direction: SpindleDirection::Cw,
            validation: ValidateOptions::default(),
        }
    }
}

impl AssignmentPolicy {
    fn replace(self, existing: Feed, requires_programmed: bool) -> bool {
        match existing {
            _ if self.mode == AssignmentMode::Overwrite => true,
            Feed::Rapid => requires_programmed,
            Feed::PerMinute(value) | Feed::PerRevolution(value) => value == 0.0,
        }
    }
}

/// Choose the programmed rate of an axial cycle. Rigid tapping is always
/// synchronized to its thread pitch in millimetres per spindle revolution.
pub fn cycle_feed(kind: CycleKind, pitch: Option<f64>, cutting: Feed) -> Result<Feed, FeedsError> {
    if kind == CycleKind::RigidTap {
        Ok(Feed::PerRevolution(pitch.ok_or(
            FeedsError::InvalidInput("Rigid tap cycle requires a pitch"),
        )?))
    } else {
        Ok(cutting)
    }
}

/// Assign the operation's feeds and spindle speed, validating before replacing
/// the caller's path. A missing spindle start is inserted before the first
/// cutting span and any cutting span after an explicit stop.
pub fn assign_feeds(
    path: &mut Toolpath,
    feeds: &OperationFeeds,
    policy: AssignmentPolicy,
) -> Result<(), FeedsError> {
    if path.start_pose().is_none() {
        return Err(FeedsError::InvalidInput("Toolpath has no motion"));
    }
    positive(feeds.spindle_rpm, "Spindle RPM must be positive and finite")?;
    let mut candidate = path.clone();
    let mut active_rpm = None;
    let mut spans = Vec::new();
    for mut span in candidate.spans {
        let rpm = active_rpm.unwrap_or(feeds.spindle_rpm);
        let cutting = match &mut span {
            Span::Event(MachineEvent::Spindle { rpm, .. }) => {
                if policy.mode == AssignmentMode::Overwrite || *rpm == 0.0 {
                    *rpm = feeds.spindle_rpm;
                }
                active_rpm = Some(*rpm);
                false
            }
            Span::Event(MachineEvent::SpindleStop) => {
                active_rpm = None;
                false
            }
            Span::ConstantAxis { moves, .. } => assign_moves(moves, feeds, policy, rpm)?,
            Span::Spline { kind, feed, .. } => {
                if policy.replace(*feed, kind.is_cutting()) {
                    *feed = assigned_feed(feeds, *kind, rpm);
                }
                kind.is_cutting()
            }
            Span::Simultaneous { samples, .. } => {
                let mut cutting = false;
                for sample in samples.iter_mut().skip(1) {
                    cutting |= sample.kind.is_cutting();
                    if policy.replace(sample.feed, sample.kind.is_cutting()) {
                        sample.feed = assigned_feed(feeds, sample.kind, rpm);
                    }
                }
                // Sample zero carries the first segment's kind and feed.
                if let [first, second, ..] = samples.as_mut_slice() {
                    first.kind = second.kind;
                    first.feed = second.feed;
                }
                cutting
            }
            Span::Cycle { cycle, .. } => {
                if policy.replace(cycle.feed, true) {
                    let cutting = assigned_feed(feeds, MoveKind::Cut, rpm);
                    let rate = cycle_feed(cycle.kind, cycle.pitch, cutting)?;
                    if cycle.kind == CycleKind::RigidTap && rate != cutting {
                        return Err(FeedsError::InvalidInput(
                            "Cycle pitch differs from the tapping operation",
                        ));
                    }
                    cycle.feed = rate;
                }
                true
            }
            Span::Reposition { .. } | Span::Event(_) => false,
        };
        if cutting && active_rpm.is_none() {
            spans.push(Span::Event(MachineEvent::Spindle {
                rpm: feeds.spindle_rpm,
                direction: policy.spindle_direction,
            }));
            active_rpm = Some(feeds.spindle_rpm);
        }
        spans.push(span);
    }
    candidate.spans = spans;
    candidate
        .validate(&policy.validation)
        .map_err(FeedsError::InvalidToolpath)?;
    *path = candidate;
    Ok(())
}

// Preserve nominal advance per revolution at a slower authored spindle
// speed. A faster spindle cannot authorize exceeding the nominal feed cap.
// Pitch-synchronized moves and noncutting moves need no correction.
fn assigned_feed(feeds: &OperationFeeds, kind: MoveKind, rpm: f64) -> Feed {
    match feeds.feed(kind) {
        Feed::PerMinute(feed) if kind.is_cutting() => {
            Feed::PerMinute(feed * (rpm / feeds.spindle_rpm).min(1.0))
        }
        feed => feed,
    }
}

fn assign_moves(
    moves: &mut [Move],
    feeds: &OperationFeeds,
    policy: AssignmentPolicy,
    rpm: f64,
) -> Result<bool, FeedsError> {
    let mut cutting = false;
    for motion in moves {
        cutting |= motion.kind.is_cutting();
        if policy.replace(motion.feed, motion.kind.is_cutting()) {
            motion.feed = assigned_feed(feeds, motion.kind, rpm);
            if let Some(thread) = feeds.thread_feed
                && motion.kind == MoveKind::Cut
                && matches!(motion.curve, chipwise_geom::Curve3::Helix { .. })
                && let Some(radius) = motion.curve.radius()
                && let Feed::PerMinute(rate) = motion.feed
            {
                motion.feed = Feed::PerMinute(thread.at_radius(rate, radius)?);
            }
        }
    }
    Ok(cutting)
}
