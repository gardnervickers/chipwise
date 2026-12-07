//! Ordered, fixed-axis motion supplied by a planner and assembled without routing.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath};
use serde::{Deserialize, Serialize};

use crate::pipeline::{PlanError, PlanErrorKind, Stage};

/// Provenance of an arriving planner chord.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct PreparedSource {
    /// Planner level in execution order.
    pub level: u32,
    /// Operation-local pass identity.
    pub pass: u32,
    /// Arriving chord identity within the planner level.
    pub chord: u32,
}

/// Stock intent independent of the requested feed and motion label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum PreparedIntent {
    /// The cutter may remove stock while making this move.
    Remove,
    /// The move must remove no stock.
    Travel,
}

/// Circular or helical sweep of a cutting leg about an axis parallel to the
/// stream's tool axis, as posted with G2/G3.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct PreparedTurn {
    /// Axis point in the plane of the leg's start, part-frame millimetres.
    pub center: Point3,
    /// Positive sweep axis. It must be parallel to the stream axis.
    pub normal: Unit3,
    /// Full turns added to the planar sweep in `(0, 2π]`.
    pub turns: u32,
}

/// One tip move at the stream's constant tool axis: a straight chord, or a
/// circular or helical cut when `turn` is set.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct PreparedLeg {
    /// Start point in part-frame millimetres.
    pub from: Point3,
    /// End point in part-frame millimetres.
    pub to: Point3,
    /// Circular sweep for an arc or helix. `None` is a straight chord.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<PreparedTurn>,
    /// Planner's move label.
    pub kind: MoveKind,
    /// Programmed feed.
    pub feed: Feed,
    /// Allowed stock interaction.
    pub intent: PreparedIntent,
    /// Identity used in diagnostics and posted coverage.
    pub source: PreparedSource,
}

/// Complete part-frame program for one operation, in schedule order.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PreparedStream {
    /// Owning operation.
    pub op: OpId,
    /// Tool used throughout the program.
    pub tool: ToolId,
    /// Constant part-frame spindle direction.
    pub axis: Unit3,
    /// Complete ordered motion with no implicit transitions.
    pub legs: Vec<PreparedLeg>,
}

/// Audit counts for one supplied planner level.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PreparedLevelAudit {
    /// Moves attempted.
    pub audited: usize,
    /// Moves certified.
    pub clear: usize,
    /// Moves with a contact witness.
    pub contacts: usize,
    /// Moves whose clearance could not be proved.
    pub unresolved: usize,
    /// Native ray columns examined by the cutter audit.
    pub columns_tested: usize,
}

/// Independent audit results, including the attempted prefix on failure.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PreparedAudit {
    /// Attempted moves and verdicts by planner level.
    pub levels: BTreeMap<u32, PreparedLevelAudit>,
    /// Wall duration of the chronological audit in milliseconds.
    pub audit_ms: f64,
    /// Diagnostic for the first refusal, if any.
    pub failure: Option<String>,
}

/// A decoded NC chord with its canonical span provenance, in part-frame mm.
pub struct DecodedPreparedLeg {
    /// Canonical span index reported by independent readback.
    pub span: usize,
    /// Decoded start point.
    pub from: Point3,
    /// Decoded end point.
    pub to: Point3,
}

impl PreparedLeg {
    /// The leg's tip path: a line, or an arc or helix about its turn.
    pub fn curve(&self) -> Curve3 {
        let (from, to) = (self.from, self.to);
        match self.turn {
            None => Curve3::Line { from, to },
            Some(PreparedTurn {
                center,
                normal,
                turns,
            }) if turns == 0 && (to - from).dot(normal.get()) == 0.0 => Curve3::Arc {
                from,
                to,
                center,
                normal,
            },
            Some(PreparedTurn {
                center,
                normal,
                turns,
            }) => Curve3::Helix {
                from,
                to,
                center,
                normal,
                turns,
            },
        }
    }

    /// The nominal sweep parameter of the leg nearest `p`, increasing from the
    /// start, and the distance from `p` to the leg there.
    fn locate(&self, p: Point3) -> (f64, f64) {
        let Some(PreparedTurn {
            center,
            normal,
            turns,
        }) = self.turn
        else {
            let delta = self.to - self.from;
            let length = delta.length();
            let direction = delta / length;
            let t = (p - self.from).dot(direction).clamp(0.0, length);
            return (t, p.distance(self.from + direction * t));
        };
        let (curve, normal) = (self.curve(), normal.get());
        let planar = |q: Point3| {
            let q = q - center;
            q - normal * q.dot(normal)
        };
        let start = planar(self.from);
        let angle = |q: Point3| {
            let q = planar(q);
            chipwise_trig::atan2(start.cross(q).dot(normal), start.dot(q))
        };
        let tau = std::f64::consts::TAU;
        let mut sweep = angle(self.to).rem_euclid(tau);
        if sweep <= f64::EPSILON * tau {
            sweep = tau;
        }
        let sweep = sweep + tau * f64::from(turns);
        let length = curve.length();
        let phi = angle(p);
        (-1..=i64::from(turns) + 1)
            .map(|winding| {
                let theta = (phi + tau * winding as f64).clamp(0.0, sweep);
                (theta, p.distance(curve.point_at(length * theta / sweep)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("windings")
    }

    /// Fraction of the nominal sweep nearest a reported contact point.
    pub(crate) fn nearest_fraction(&self, at: Point3) -> f64 {
        let curve = self.curve();
        let extent = curve.sweep().unwrap_or_else(|| curve.length());
        (self.locate(at).0 / extent).clamp(0.0, 1.0)
    }

    pub(crate) fn error(
        &self,
        op: &OpId,
        index: usize,
        at: Point3,
        kind: PlanErrorKind,
        reason: impl std::fmt::Display,
    ) -> PlanError {
        let PreparedSource { level, pass, chord } = self.source;
        PlanError::new(
            op,
            Stage::Linking,
            Some(at),
            kind,
            format!(
                "Prepared level {level} pass {pass}, source chord {chord}, move {index} ({:?}): {reason}",
                self.kind
            ),
        )
    }

    fn canonical_kind(self) -> MoveKind {
        if self.intent == PreparedIntent::Travel && self.kind == MoveKind::Plunge {
            MoveKind::Link
        } else {
            self.kind
        }
    }
}

/// Largest cross product of unit axes accepted as parallel.
const AXIS_PARALLEL: f64 = 1e-9;

impl PreparedStream {
    /// Assemble supplied moves exactly, retaining a one-to-one span/source mapping.
    pub(crate) fn assemble(&self, op: &OpId, tool: &ToolId) -> Result<Toolpath, PlanError> {
        if &self.op != op || &self.tool != tool || self.legs.is_empty() {
            return Err(PlanError::new(
                op,
                Stage::Linking,
                None,
                PlanErrorKind::InvalidInput,
                "The prepared stream must supply motion for this operation and tool.",
            ));
        }
        let mut sources = BTreeSet::new();
        let mut previous = None;
        let mut spans = Vec::with_capacity(self.legs.len());
        for (index, leg) in self.legs.iter().enumerate() {
            let label = (leg.source.level, leg.source.pass, leg.source.chord);
            let kind = leg.canonical_kind();
            if leg.turn.is_some_and(|turn| {
                leg.intent != PreparedIntent::Remove
                    || turn.normal.get().cross(self.axis.get()).length() > AXIS_PARALLEL
            }) {
                return Err(leg.error(
                    op,
                    index,
                    leg.from,
                    PlanErrorKind::InvalidInput,
                    "Circular prepared motion must cut about the stream axis.",
                ));
            }
            if kind.is_cutting() != (leg.intent == PreparedIntent::Remove)
                || (leg.feed == Feed::Rapid && kind != MoveKind::Rapid)
                || !sources.insert(label)
                || previous.is_some_and(|tip| tip != leg.from)
            {
                return Err(leg.error(
                    op,
                    index,
                    leg.from,
                    PlanErrorKind::InvalidInput,
                    "Invalid stock intent or feed, duplicate provenance, or discontinuous motion.",
                ));
            }
            spans.push(Span::ConstantAxis {
                axis: self.axis,
                moves: vec![Move {
                    curve: leg.curve(),
                    kind,
                    feed: leg.feed,
                    tag: MoveTag {
                        pass: Some(leg.source.pass),
                        ..MoveTag::default()
                    },
                }],
            });
            previous = Some(leg.to);
        }
        Ok(Toolpath {
            op: op.clone(),
            tool: tool.clone(),
            spans,
            tolerance: Default::default(),
        })
    }

    /// Refuse a posted result whose decoded, source-tagged segments omit any
    /// supplied motion or depart from its straight chord by more than the post step.
    pub fn verify_decoded_coverage(
        &self,
        decoded: &[DecodedPreparedLeg],
        posted_step: f64,
    ) -> Result<(), PlanError> {
        let mut decoded = decoded.iter().peekable();
        for (index, leg) in self.legs.iter().enumerate() {
            let fail = || {
                leg.error(
                    &self.op,
                    index,
                    leg.from,
                    PlanErrorKind::Validation,
                    "Decoded NC does not cover the supplied source chord.",
                )
            };
            let length = leg.curve().length();
            if !(posted_step.is_finite() && posted_step > 0.0 && length.is_finite() && length > 0.0)
            {
                return Err(fail());
            }
            let mut end = leg.from;
            let mut found = false;
            while let Some(piece) = decoded.next_if(|piece| piece.span == index) {
                let (from, to) = (leg.locate(piece.from), leg.locate(piece.to));
                // A chord between two points of an arc departs from it most
                // at its middle, so circular legs also check the midpoint.
                let forward = match leg.turn {
                    None => (piece.to - piece.from).dot(leg.to - leg.from) > 0.0,
                    Some(_) => {
                        to.0 > from.0 && leg.locate((piece.from + piece.to) * 0.5).1 <= posted_step
                    }
                };
                if !(piece.from.distance(end) <= posted_step
                    && from.1 <= posted_step
                    && to.1 <= posted_step
                    && forward)
                {
                    return Err(fail());
                }
                end = piece.to;
                found = true;
            }
            if !found || !(end.distance(leg.to) <= posted_step) {
                return Err(fail());
            }
        }
        if decoded.next().is_some() {
            return Err(PlanError::new(
                &self.op,
                Stage::Validation,
                None,
                PlanErrorKind::Validation,
                "Decoded NC has motion without a prepared source chord.",
            ));
        }
        Ok(())
    }
}
