//! Ordered, fixed-axis motion supplied by a planner and assembled without routing.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath};
use serde::{Deserialize, Serialize};

use crate::pipeline::{PlanError, PlanErrorKind, Stage};

use super::delivery::{Delivery, Station};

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
    /// Rise along the spindle then join the rounded high station.
    /// Every part of the join must clear the incoming stock.
    AxialRise,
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

    /// Register one decoded chord against the expected directed visit. A
    /// short circular chord identifies its local sweep. Unwrap its start
    /// beside the preceding station so crossing a seam never spends the
    /// same turn twice. Diameter chords cannot establish the direction.
    fn decoded_interval(
        &self,
        piece: &DecodedPreparedLeg,
        prior: f64,
        length: f64,
        step: f64,
    ) -> Option<(f64, f64, f64)> {
        let curve = self.curve();
        let (from, to, endpoint_slack) = if let Some(turn) = self.turn {
            use std::f64::consts::{PI, TAU};

            let sweep = curve.sweep()?;
            let axis = turn.normal.get();
            let radial = |p: Point3| {
                let p = p - turn.center;
                p - axis * p.dot(axis)
            };
            let angle = |a: Vec3, b: Vec3| chipwise_trig::atan2(a.cross(b).dot(axis), a.dot(b));
            let initial = radial(self.from);
            let a = radial(piece.from);
            let b = radial(piece.to);
            let advance = angle(a, b);
            if !(advance > 0.0 && advance < PI) {
                return None;
            }
            let unwrap = |phi: f64, near: f64| phi + TAU * ((near - phi) / TAU).round();
            let start = unwrap(angle(initial, a), prior * sweep);
            let end = unwrap(angle(initial, b), start + advance);
            // Endpoint tolerance may absorb rounding but cannot choose a
            // different visit to a circular endpoint.
            (
                start / sweep,
                end / sweep,
                (step / length).min((PI / sweep).next_down()),
            )
        } else {
            let direction = (self.to - self.from) / length;
            let station = |p: Point3| (p - self.from).dot(direction) / length;
            (station(piece.from), station(piece.to), step / length)
        };
        (to > from).then_some((from, to, endpoint_slack))
    }

    /// Certify the whole decoded chord against the source stations paired in
    /// travel order, including after any endpoint rounding allowance.
    fn chord_within(
        curve: Curve3,
        length: f64,
        piece: &DecodedPreparedLeg,
        from: f64,
        to: f64,
        step: f64,
    ) -> bool {
        fn check(
            a: (f64, f64),
            b: (f64, f64),
            curvature: f64,
            limit: f64,
            error_at: &impl Fn(f64) -> f64,
            splits: &mut usize,
        ) -> bool {
            if !(a.1 <= limit && b.1 <= limit) {
                return false;
            }
            // Between samples the vector error stays within M h²/8 of
            // its linear interpolant, where M bounds its second derivative.
            // The norm of the interpolant cannot exceed its endpoint maximum.
            let width = b.0 - a.0;
            if a.1.max(b.1) + (curvature / 8.0) * width * width <= limit {
                return true;
            }
            let mid = f64::midpoint(a.0, b.0);
            if *splits == 0 || mid == a.0 || mid == b.0 {
                return false;
            }
            *splits -= 1;
            let mid = (mid, error_at(mid));
            check(a, mid, curvature, limit, error_at, splits)
                && check(mid, b, curvature, limit, error_at, splits)
        }

        let (curvature, center_scale) = match curve {
            Curve3::Line { .. } => (0.0, 0.0),
            Curve3::Arc { center, .. } | Curve3::Helix { center, .. } => {
                let angle = curve.sweep().expect("circular sweep") * (to - from);
                let radius = curve.radius().expect("circular radius");
                // Axial rise and the stored-endpoint correction are linear.
                (radius * angle * angle, center.abs().max_element())
            }
        };
        let scale = [curve.start(), curve.end(), piece.from, piece.to]
            .iter()
            .map(|point| point.abs().max_element())
            .fold(length.max(center_scale), f64::max);
        // Reserve coordinate-scale roundoff before using the analytic
        // interpolation bound on the sampled distances.
        let limit = step - (64.0 * f64::EPSILON) * scale;
        if !(curvature.is_finite() && limit > 0.0) {
            return false;
        }
        let departure = |t: f64| {
            let expected = curve.point_at(length * (from + t * (to - from)));
            piece.from.lerp(piece.to, t).distance(expected)
        };
        // A near tie or exhausted proof budget is inconclusive. Refuse it
        // rather than crediting an unchecked portion of the chord.
        const MAX_SPLITS: usize = 128;
        let mut splits = MAX_SPLITS;
        check(
            (0.0, departure(0.0)),
            (1.0, departure(1.0)),
            curvature,
            limit,
            &departure,
            &mut splits,
        )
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
                        axial_rise: if leg.intent == PreparedIntent::AxialRise {
                            if kind != MoveKind::Retract {
                                return Err(leg.error(
                                    op,
                                    index,
                                    leg.from,
                                    PlanErrorKind::InvalidInput,
                                    "Expected a fed withdrawal.",
                                ));
                            }
                            Some(Box::new(
                                chipwise_toolpath::AxialRise::new(leg.from, leg.to, self.axis)
                                    .ok_or_else(|| {
                                        leg.error(
                                            op,
                                            index,
                                            leg.from,
                                            PlanErrorKind::InvalidInput,
                                            "Invalid axial command.",
                                        )
                                    })?,
                            ))
                        } else {
                            None
                        },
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
    /// supplied motion or depart from the registered curve by more than the
    /// post step. Circular pieces must arrive as chords shorter than a half-turn.
    /// Entry and exit stations can absorb post rounding within that step when
    /// the observed chord advances. An unresolved geometric bound refuses coverage.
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
            let curve = leg.curve();
            if !(posted_step.is_finite() && posted_step > 0.0)
                || curve.validate(posted_step).is_err()
            {
                return Err(fail());
            }
            let length = curve.length();
            let mut delivery = Delivery::new(index..index + 1);
            let mut previous: Option<(Point3, f64)> = None;
            while let Some(piece) = decoded.next_if(|piece| piece.span == index) {
                let (end, prior) = previous.unwrap_or((leg.from, 0.0));
                let (mut from, mut to, slack) = leg
                    .decoded_interval(piece, prior, length, posted_step)
                    .ok_or_else(fail)?;
                // Rounding may align an endpoint, but cannot manufacture
                // new travel when the observed chord ends behind the cursor.
                if to <= prior || piece.from.distance(end) > posted_step {
                    return Err(fail());
                }
                if previous.is_none() && from.abs() <= slack {
                    from = 0.0;
                } else if piece.from == end {
                    // Shared endpoints have the same station. Computing
                    // an unwrapped angle again can differ by a rounding bit.
                    from = prior;
                }
                let last = decoded.peek().is_none_or(|next| next.span != index);
                if last && (to - 1.0).abs() <= slack && piece.to.distance(leg.to) <= posted_step {
                    to = 1.0;
                }
                if !(0.0 <= from && from < to && to <= 1.0)
                    || !PreparedLeg::chord_within(curve, length, piece, from, to, posted_step)
                {
                    return Err(fail());
                }
                let gap = delivery
                    .record(Station::new(index, from)..Station::new(index, to))
                    .map_err(|()| fail())?;
                if gap.is_some() {
                    return Err(fail());
                }
                previous = Some((piece.to, to));
            }
            if delivery.remaining().is_some() {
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
