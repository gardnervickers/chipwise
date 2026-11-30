use super::{FeedsError, OperationFeeds, positive};
use chipwise_geom::{Curve3, Unit3};
use chipwise_toolpath::{
    CompensationSide, CycleKind, Feed, MachineEvent, Move, MoveKind, Span, SpindleDirection,
    Toolpath, ValidateOptions,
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

/// Reduce fixed-axis cut feed where the path turns toward this material side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerReduction {
    /// Material is on the left or right as viewed from the tool axis.
    pub material_side: CompensationSide,
    /// Smallest permitted factor, in (0, 1].
    pub min_factor: f64,
}

/// Canonical feed assignment and optional entry and inside-corner reductions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssignmentPolicy {
    /// How to handle an authored rate.
    pub mode: AssignmentMode,
    /// Factor for assigned Lead, Ramp and Plunge feeds, in (0, 1].
    pub entry_factor: f64,
    /// Optional inside-corner reduction on constant-axis Cut motion.
    pub corner: Option<CornerReduction>,
    /// Default direction if a spindle start must be inserted.
    pub spindle_direction: SpindleDirection,
    /// Toolpath validation settings for this operation.
    pub validation: ValidateOptions,
}

impl Default for AssignmentPolicy {
    fn default() -> Self {
        Self {
            mode: AssignmentMode::Overwrite,
            entry_factor: 1.0,
            corner: None,
            spindle_direction: SpindleDirection::Cw,
            validation: ValidateOptions::default(),
        }
    }
}

impl AssignmentPolicy {
    fn validate(self) -> Result<(), FeedsError> {
        let validate_factor = |factor: f64| {
            if factor > 0.0 && factor <= 1.0 {
                Ok(())
            } else {
                Err(FeedsError::InvalidInput(
                    "Feed reduction factor must be in (0, 1]",
                ))
            }
        };
        validate_factor(self.entry_factor)?;
        if let Some(corner) = self.corner {
            validate_factor(corner.min_factor)?;
            if corner.material_side == CompensationSide::Off {
                return Err(FeedsError::InvalidInput(
                    "Corner reduction requires a material side",
                ));
            }
        }
        Ok(())
    }

    fn replace(self, existing: Feed, requires_programmed: bool) -> bool {
        match existing {
            _ if self.mode == AssignmentMode::Overwrite => true,
            Feed::Rapid => requires_programmed,
            Feed::PerMinute(value) | Feed::PerRevolution(value) => value == 0.0,
        }
    }

    fn move_feed(self, feeds: &OperationFeeds, kind: MoveKind, corner_factor: f64) -> Feed {
        match feeds.feed(kind) {
            Feed::PerMinute(feed) => Feed::PerMinute(
                feed * match kind {
                    MoveKind::Lead | MoveKind::Ramp | MoveKind::Plunge => self.entry_factor,
                    MoveKind::Cut => corner_factor,
                    _ => 1.0,
                },
            ),
            // Synchronized motion must retain the prescribed travel per revolution.
            feed => feed,
        }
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
    policy.validate()?;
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
            Span::ConstantAxis { axis, moves } => assign_moves(moves, *axis, feeds, policy),
            Span::Simultaneous { samples, .. } => {
                let mut cutting = false;
                for sample in samples.iter_mut().skip(1) {
                    cutting |= sample.kind.is_cutting();
                    if policy.replace(sample.feed, sample.kind.is_cutting()) {
                        sample.feed = policy.move_feed(feeds, sample.kind, 1.0);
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
                    cycle.feed = if cycle.kind == CycleKind::RigidTap {
                        let pitch = cycle
                            .pitch
                            .ok_or(FeedsError::InvalidInput("Rigid tap cycle requires a pitch"))?;
                        if feeds.feed(MoveKind::Cut) != Feed::PerRevolution(pitch) {
                            return Err(FeedsError::InvalidInput(
                                "Cycle pitch differs from the tapping operation",
                            ));
                        }
                        Feed::PerRevolution(pitch)
                    } else {
                        feeds.feed(MoveKind::Cut)
                    };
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

fn assign_moves(
    moves: &mut [Move],
    axis: Unit3,
    feeds: &OperationFeeds,
    policy: AssignmentPolicy,
) -> bool {
    let (mut previous, mut cutting) = (None, false);
    for motion in moves {
        cutting |= motion.kind.is_cutting();
        let corner_factor = if let Some(rule) = policy.corner
            && motion.kind == MoveKind::Cut
        {
            rule.factor(axis, previous, motion.curve, feeds.tool_radius_mm)
        } else {
            1.0
        };
        if policy.replace(motion.feed, motion.kind.is_cutting()) {
            motion.feed = policy.move_feed(feeds, motion.kind, corner_factor);
        }
        previous = (motion.kind == MoveKind::Cut).then_some(motion.curve);
    }
    cutting
}

impl CornerReduction {
    fn factor(self, axis: Unit3, previous: Option<Curve3>, curve: Curve3, tool_radius: f64) -> f64 {
        let sign = if self.material_side == CompensationSide::Left {
            1.0
        } else {
            -1.0
        };
        let bend = if let Some(before) = previous {
            let incoming = before.tangent_at(before.length()).get();
            let outgoing = curve.tangent_at(0.0).get();
            if incoming.cross(outgoing).dot(axis.get()) * sign > 0.0 {
                // Use the shorter adjacent length as the available turn distance.
                let angle = incoming.angle_between(outgoing);
                let length = before.length().min(curve.length());
                length / (length + angle * tool_radius)
            } else {
                1.0
            }
        } else {
            1.0
        };
        let arc = if let Curve3::Arc { normal, .. } | Curve3::Helix { normal, .. } = curve
            && normal.get().dot(axis.get()) * sign > 0.0
            && let Some(radius) = curve.radius()
        {
            radius / (radius + tool_radius)
        } else {
            1.0
        };
        bend.min(arc).max(self.min_factor)
    }
}
