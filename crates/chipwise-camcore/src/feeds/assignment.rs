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
    let mut active = false;
    let mut spans = Vec::new();
    for mut span in candidate.spans {
        let cutting = match &mut span {
            Span::Event(MachineEvent::Spindle { rpm, .. }) => {
                if policy.mode == AssignmentMode::Overwrite || *rpm == 0.0 {
                    *rpm = feeds.spindle_rpm;
                }
                active = true;
                false
            }
            Span::Event(MachineEvent::SpindleStop) => {
                active = false;
                false
            }
            Span::ConstantAxis { moves, .. } => assign_moves(moves, feeds, policy),
            Span::Spline { kind, feed, .. } => {
                if policy.replace(*feed, kind.is_cutting()) {
                    *feed = feeds.feed(*kind);
                }
                kind.is_cutting()
            }
            Span::Simultaneous { samples, .. } => {
                let mut cutting = false;
                for sample in samples.iter_mut().skip(1) {
                    cutting |= sample.kind.is_cutting();
                    if policy.replace(sample.feed, sample.kind.is_cutting()) {
                        sample.feed = feeds.feed(sample.kind);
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
                    let cutting = feeds.feed(MoveKind::Cut);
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
        if cutting && !active {
            spans.push(Span::Event(MachineEvent::Spindle {
                rpm: feeds.spindle_rpm,
                direction: policy.spindle_direction,
            }));
            active = true;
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

fn assign_moves(moves: &mut [Move], feeds: &OperationFeeds, policy: AssignmentPolicy) -> bool {
    let mut cutting = false;
    for motion in moves {
        cutting |= motion.kind.is_cutting();
        if policy.replace(motion.feed, motion.kind.is_cutting()) {
            motion.feed = feeds.feed(motion.kind);
        }
    }
    cutting
}
