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

/// One straight tip chord at the stream's constant tool axis.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub struct PreparedLeg {
    /// Start point in part-frame millimetres.
    pub from: Point3,
    /// End point in part-frame millimetres.
    pub to: Point3,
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
                    curve: Curve3::Line {
                        from: leg.from,
                        to: leg.to,
                    },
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
            let delta = leg.to - leg.from;
            let length = delta.length();
            if !(posted_step.is_finite() && posted_step > 0.0 && length.is_finite() && length > 0.0)
            {
                return Err(fail());
            }
            let direction = delta / length;
            let near_chord = |p: Point3| {
                let t = (p - leg.from).dot(direction).clamp(0.0, length);
                p.distance(leg.from + direction * t) <= posted_step
            };
            let mut end = leg.from;
            let mut found = false;
            while let Some(piece) = decoded.next_if(|piece| piece.span == index) {
                if !(piece.from.distance(end) <= posted_step
                    && near_chord(piece.from)
                    && near_chord(piece.to)
                    && (piece.to - piece.from).dot(direction) > 0.0)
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
