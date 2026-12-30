//! Expand only after the linker has chosen the local R and transfer planes.
//! Each axial rapid retraces a stroke already cut by this same tool. A full
//! withdrawal stops at R and re-enters short of the previous bottom.
use chipwise_camcore::pipeline::{OpInput, PlanEnv, PlanError, Stage};
use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{DrillStations, Feed, Move, MoveKind, MoveTag, Span};

use super::{HoleKind, Holes, ResolvedHoles, invalid};

/// Optional changes to a drilling stroke. The first increment is
/// [`Holes::peck_mm`]. All distances follow the tool axis in millimetres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrillSchedule {
    /// Decrease the next increment by this much, starting after peck one.
    pub reduction_mm: f64,
    /// Required for reduction. The last peck can be shorter.
    pub minimum_mm: Option<f64>,
    /// Zero keeps the selected cycle's withdrawals. Otherwise use short
    /// lifts except for a full return to R every N completed pecks.
    pub full_retract_every: usize,
    /// (Length ending at final tip depth, feed in mm/min). Independent of
    /// point compensation and additional through-hole travel.
    pub breakthrough: Option<(f64, f64)>,
}

impl DrillSchedule {
    pub(super) fn validate(
        self,
        job: &OpInput<'_>,
        holes: &Holes,
        target: &ResolvedHoles,
    ) -> Result<(), PlanError> {
        if self == Self::default() {
            return Ok(());
        }
        let at = target.sites.first().map(|s| s.hole.mouth);
        if holes.kind != HoleKind::Drilling || holes.dwell_s.is_some() {
            return Err(invalid(
                job,
                at,
                "Use the drill schedule only for drilling without dwell.",
            ));
        }
        if self.reduction_mm != 0. || self.minimum_mm.is_some() || self.full_retract_every > 0 {
            let Some(initial) = holes.peck_mm else {
                return Err(invalid(
                    job,
                    at,
                    "Select G73 or G83 and set a positive initial peck.",
                ));
            };
            if !self.reduction_mm.is_finite() || self.reduction_mm < 0. {
                return Err(invalid(
                    job,
                    at,
                    "Peck reduction must be finite and nonnegative.",
                ));
            }
            if self.minimum_mm.is_some_and(|m| !(m > 0. && m <= initial))
                || self.reduction_mm > 0. && self.minimum_mm.is_none()
            {
                return Err(invalid(
                    job,
                    at,
                    "Set a positive minimum peck no greater than the initial peck.",
                ));
            }
        }
        if let Some((length, feed)) = self.breakthrough {
            if !feed.is_finite() || feed <= 0. || !length.is_finite() || length <= 0. {
                return Err(invalid(
                    job,
                    at,
                    "Supply a positive breakthrough feed and feed length.",
                ));
            }
            if let Some(site) = target.sites.iter().find(|s| length > s.tip_travel_mm) {
                return Err(invalid(
                    job,
                    Some(site.hole.mouth),
                    "Breakthrough feed length exceeds travel from the hole mouth to the final tip.",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn explicit(self) -> bool {
        self.reduction_mm > 0. || self.full_retract_every > 0 || self.breakthrough.is_some()
    }

    pub(super) fn expand(
        self,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        mut spans: Vec<Span>,
    ) -> Result<Vec<Span>, PlanError> {
        if !self.explicit() {
            return Ok(spans);
        }
        let mut remaining = 100_000u32;
        // The unsplit schedule uses at most two feed and two return
        // legs per peck. Keep the same total limit for segmented returns.
        let mut remaining_legs = 4 * remaining;
        let work = env
            .admissible
            .machine()
            .map_or(chipwise_geom::array::IDENTITY, |m| m.setup.work_from_part);
        for span in &mut spans {
            let Span::Cycle { axis, cycle, holes } = span else {
                continue; // Preserve separately certified transfers.
            };
            let mut moves = Vec::new();
            let mut previous = None;
            for hole in holes {
                let err = |message| invalid(job, Some(hole.top), message);
                let point = |depth| hole.top - axis.get() * depth;
                let home = point(-hole.retract);
                // The linker coalesces only equal-height, straight transfers.
                let mut at: Point3 = previous.unwrap_or(home);
                let mut leg = |to: Point3, kind, feed, chips| {
                    if at != to {
                        moves.push(Move {
                            curve: Curve3::Line { from: at, to },
                            kind,
                            feed,
                            tag: MoveTag {
                                chip_clearance: chips,
                                ..Default::default()
                            },
                        });
                    }
                    at = to;
                };
                leg(home, MoveKind::Link, Feed::Rapid, false);
                leg(hole.top, MoveKind::Rapid, Feed::Rapid, false);
                let (transition, last_feed) = self
                    .breakthrough
                    .map_or((hole.depth, cycle.feed), |(length, feed)| {
                        (hole.depth - length, Feed::PerMinute(feed))
                    });
                if transition < 0. {
                    return Err(err(
                        "Breakthrough feed length extends above the linked feed plane.",
                    ));
                }
                if self.breakthrough.is_some() && point(transition) == point(hole.depth) {
                    return Err(err("The breakthrough feed length cannot be represented."));
                }
                let initial = cycle.peck.unwrap_or(hole.depth);
                let backoff = (0.5 * initial).min(0.254);
                let mut strokes = Vec::new();
                let mut depth = 0.;
                let mut start = 0.;
                let mut count = 0;
                loop {
                    env.cancellation.check(&job.op, Stage::Pattern)?;
                    let step = (initial - count as f64 * self.reduction_mm)
                        .max(self.minimum_mm.unwrap_or(initial));
                    // No future step can be larger. Reject tiny pecks
                    // before allocating the full expansion.
                    if remaining == 0 || step * f64::from(remaining) + 1e-9 < hole.depth - depth {
                        return Err(err("Drill schedule exceeds 100000 plunges per operation."));
                    }
                    remaining -= 1;
                    let next = depth + step;
                    if next <= depth {
                        return Err(err("The next drilling increment cannot be represented."));
                    }
                    // Avoid a phantom withdrawal at a decimal-grid endpoint.
                    depth = if hole.depth - next <= 1e-9 {
                        hole.depth
                    } else {
                        next
                    };
                    // A lift can cross the band in either direction. Reapply
                    // the feed at the same physical depth on every descent.
                    if start < transition && transition < depth {
                        strokes.push((transition, MoveKind::Plunge, cycle.feed, false));
                    }
                    let feed = if depth > transition {
                        last_feed
                    } else {
                        cycle.feed
                    };
                    strokes.push((depth, MoveKind::Plunge, feed, false));
                    if depth == hole.depth {
                        break;
                    }
                    count += 1;
                    let full = if self.full_retract_every == 0 {
                        cycle.reentry.is_some()
                    } else {
                        count % self.full_retract_every == 0
                    };
                    if full {
                        strokes.push((0., MoveKind::Retract, Feed::Rapid, true));
                        start = depth - backoff;
                        strokes.push((start, MoveKind::Rapid, Feed::Rapid, true));
                    } else {
                        start = depth - cycle.lift.unwrap_or(backoff);
                        strokes.push((start, MoveKind::Retract, Feed::Rapid, true));
                    }
                }
                // Split the original plunges too. For example, the return
                // from full depth may span a change of breakthrough feed
                // or a re-entry after a reducing peck.
                strokes.push((-hole.retract, MoveKind::Retract, Feed::Rapid, false));
                let stations = DrillStations::new(
                    *axis,
                    work,
                    strokes
                        .windows(2)
                        .filter(|p| p[1].1 == MoveKind::Plunge)
                        .map(|p| p[0].0),
                );
                let mut from = 0.;
                for (to, kind, feed, chips) in strokes {
                    for d in stations.to(from, to) {
                        env.cancellation.check(&job.op, Stage::Pattern)?;
                        remaining_legs = remaining_legs.checked_sub(1).ok_or_else(|| {
                            err("Drill schedule exceeds 400000 stroke segments per operation.")
                        })?;
                        let retracing = stations.returns_in_bore(kind, d);
                        leg(point(d), kind, feed, chips || retracing);
                    }
                    from = to;
                }
                previous = Some(home);
            }
            *span = Span::ConstantAxis { axis: *axis, moves };
        }
        Ok(spans)
    }
}
