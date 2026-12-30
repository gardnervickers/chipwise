//! Lowering failures as findings: a stable code, a class, the operation and
//! the place in the part frame, and one plain line.

use chipwise_finding::{At, Class, Code, Finding, Frame, Severity, Span, code};

use super::{Location, LoweringError};

impl LoweringError {
    /// Where in the canonical motion lowering failed, when it knows.
    pub fn location(&self) -> Option<&Location> {
        match self {
            Self::ContinuationLimit { witness } => witness.location(),
            Self::UnreachableOrientation { at }
            | Self::WindingExhausted { at }
            | Self::Singular { at }
            | Self::OrientationTolerance { at }
            | Self::Tessellation { at }
            | Self::RepositionBlocked { at }
            | Self::MachineCollision { at, .. }
            | Self::MissingIndexReposition { at }
            | Self::TravelExceeded { at, .. }
            | Self::Timing { at, .. }
            | Self::WorkLimit { at } => Some(at),
            Self::Canceled
            | Self::Kinematics(_)
            | Self::InvalidOptions(_)
            | Self::InvalidToolpath { .. }
            | Self::MachineGeometry(_) => None,
        }
    }

    /// Index in the lowered operation table of the operation that failed,
    /// when the failure belongs to one.
    pub fn operation(&self) -> Option<usize> {
        match self {
            Self::InvalidToolpath { op, .. } => Some(*op),
            other => other.location().map(|at| at.op),
        }
    }

    /// This failure as an error finding. A located failure names its
    /// operation and gives the tip in the part frame; the setup is the
    /// caller's to fill in.
    pub fn finding(&self) -> Finding {
        let (name, class, line) = match self {
            Self::Canceled => ("canceled", Class::Stale, self.to_string()),
            Self::Kinematics(_) => ("kinematics", Class::Unsupported, self.to_string()),
            Self::InvalidOptions(_) => ("invalid_options", Class::Unsupported, self.to_string()),
            Self::InvalidToolpath { error, .. } => (
                "invalid_toolpath",
                Class::Unsupported,
                format!("The toolpath is not valid: {error}"),
            ),
            Self::UnreachableOrientation { .. } => (
                "unreachable_orientation",
                Class::Unreachable,
                "The machine cannot reach this tool direction".into(),
            ),
            Self::WindingExhausted { .. } => (
                "winding_exhausted",
                Class::Unreachable,
                "The rotary axis runs out of travel here".into(),
            ),
            Self::Singular { .. } => (
                "singular",
                Class::Unreachable,
                "The tool axis passes too close to a rotary axis to hold tolerance".into(),
            ),
            Self::OrientationTolerance { .. } => (
                "orientation_tolerance",
                Class::Unreachable,
                "The tool direction cannot be held within tolerance here".into(),
            ),
            Self::Tessellation { .. } => (
                "tessellation",
                Class::Unsupported,
                "This curve cannot be split into moves within tolerance".into(),
            ),
            Self::RepositionBlocked { .. } => (
                "reposition_blocked",
                Class::Inconclusive,
                "Clearance for the requested reposition could not be confirmed".into(),
            ),
            Self::MachineCollision {
                collision,
                reposition,
                ..
            } => {
                let (first, second) = (&collision.first, &collision.second);
                let during = if *reposition {
                    " while repositioning"
                } else {
                    ""
                };
                if collision.unresolved {
                    (
                        "machine_clearance_unresolved",
                        Class::Inconclusive,
                        format!(
                            "Clearance between {first} and {second} could not be confirmed{during}"
                        ),
                    )
                } else {
                    (
                        "machine_collision",
                        Class::Collision,
                        format!("{first} would hit {second}{during}"),
                    )
                }
            }
            Self::MachineGeometry(_) => ("machine_geometry", Class::Unsupported, self.to_string()),
            Self::MissingIndexReposition { .. } => (
                "missing_index_reposition",
                Class::Unsupported,
                "This toolpath starts at a different rotary index with no reposition before it"
                    .into(),
            ),
            Self::TravelExceeded {
                joint, position, ..
            } => (
                "travel_exceeded",
                Class::Unreachable,
                format!(
                    "The {joint} axis would travel to {}, outside the machine's range",
                    (position * 1000.0).round() / 1000.0
                ),
            ),
            Self::Timing { message, .. } => ("timing", Class::Unsupported, (*message).into()),
            Self::ContinuationLimit { witness } => {
                let mut finding = witness.finding();
                let obstacle = finding.text();
                finding.code = Code::scoped(code::LOWER, "continuation_limit");
                if !finding.dangerous() {
                    finding.class = Class::Inconclusive;
                }
                finding.detail = Some(format!(
                    "Rotary search stopped at its work limit. The first route failed. {obstacle}"
                ));
                return finding;
            }
            Self::WorkLimit { .. } => (
                "work_limit",
                Class::Inconclusive,
                "This motion needs more steps than lowering allows".into(),
            ),
        };
        let mut finding = Finding::new(Code::scoped(code::LOWER, name), class, Severity::Error);
        finding.detail = Some(line);
        if let Self::MachineCollision { collision, .. } = self {
            finding.machine_part = Some(collision.first.clone());
        }
        if let Self::InvalidToolpath { error, .. } = self {
            finding.at = error.location.map(|point| At {
                frame: Frame::Part,
                xyz: point.to_array(),
            });
            finding.source = error.span.zip(error.item).and_then(|(span, index)| {
                Some(Span {
                    span: span.try_into().ok()?,
                    index: index.try_into().ok()?,
                })
            });
        }
        if let Some(at) = self.location() {
            finding.op = Some(at.op_id.0.clone());
            finding.at = Some(At {
                frame: Frame::Part,
                xyz: [at.tip.x, at.tip.y, at.tip.z],
            });
            finding.source = Some(Span {
                span: at.span,
                index: at.index,
            });
        }
        finding
    }
}

#[cfg(test)]
mod tests {
    use chipwise_geom::Point3;
    use chipwise_toolpath::OpId;

    use super::*;
    use crate::MachineCollision;

    fn at() -> Location {
        Location {
            op: 2,
            op_id: OpId("op-3".into()),
            span: 4,
            index: 7,
            tip: Point3::new(1.0, 2.0, 3.0),
        }
    }

    #[test]
    fn a_located_failure_names_its_operation_place_and_span() {
        let error = LoweringError::TravelExceeded {
            at: at(),
            joint: "X",
            position: 912.34567,
        };
        assert_eq!(error.operation(), Some(2));
        let finding = error.finding();
        assert_eq!(finding.code.as_str(), "lower.travel_exceeded");
        assert_eq!(finding.class, Class::Unreachable);
        assert!(finding.blocks_post() && !finding.dangerous());
        assert_eq!(finding.op.as_deref(), Some("op-3"));
        let place = finding.at.unwrap();
        assert_eq!((place.frame, place.xyz), (Frame::Part, [1.0, 2.0, 3.0]));
        assert_eq!(finding.source, Some(Span { span: 4, index: 7 }));
        assert_eq!(
            finding.text(),
            "The X axis would travel to 912.346, outside the machine's range"
        );
    }

    #[test]
    fn a_machine_collision_names_the_body_and_an_unresolved_one_is_inconclusive() {
        let collision = |unresolved| LoweringError::MachineCollision {
            at: at(),
            collision: MachineCollision {
                first: "Right bearing stand".into(),
                second: "target".into(),
                tip: Point3::new(1.0, 2.0, 3.0),
                fraction: 0.5,
                unresolved,
            },
            reposition: false,
        };
        let hit = collision(false).finding();
        assert_eq!(hit.code.as_str(), "lower.machine_collision");
        assert_eq!(hit.class, Class::Collision);
        assert!(hit.dangerous());
        assert_eq!(hit.machine_part.as_deref(), Some("Right bearing stand"));
        assert_eq!(hit.text(), "Right bearing stand would hit target");

        let stopped = LoweringError::ContinuationLimit {
            witness: Box::new(collision(false)),
        };
        assert_eq!(stopped.operation(), Some(2));
        let partial = stopped.finding();
        assert_eq!(partial.code.as_str(), "lower.continuation_limit");
        assert!(partial.dangerous() && partial.blocks_post());
        assert_eq!(partial.machine_part, hit.machine_part);
        assert_eq!(partial.source, hit.source);
        assert!(partial.text().contains(&hit.text()));
        let unsure = collision(true).finding();
        assert_eq!(unsure.code.as_str(), "lower.machine_clearance_unresolved");
        assert_eq!(unsure.class, Class::Inconclusive);
        assert!(unsure.blocks_post() && !unsure.dangerous());
    }

    #[test]
    fn a_failure_with_no_place_keeps_lowerings_own_words() {
        let error = LoweringError::InvalidOptions("Rewind distance must be positive");
        assert_eq!(error.operation(), None);
        let finding = error.finding();
        assert_eq!(finding.code.as_str(), "lower.invalid_options");
        assert_eq!((finding.op.as_ref(), finding.at), (None, None));
        assert_eq!(finding.text(), "Rewind distance must be positive");
    }
}
