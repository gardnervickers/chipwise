//! Shorten an obstacle-clipped pass or split it at stock obstructions. Only
//! exact subcurves of the input are candidates. The ordinary linker must
//! still certify every retained cut, its approach and its departure.

use chipwise_geom::Point3;
use chipwise_toolpath::MoveKind;

use crate::pipeline::{PlanError, ResolvedPass, SplitReason, resolved_curve};

use super::check::{Checks, Motion, sub_curve};

/// Bound extra sweep work on a blocked pass. Even after exhausting this
/// budget, check each remaining original move and retain only proven runs.
const MAX_SUBDIVISIONS: usize = 256;

#[derive(Clone, Copy)]
struct Boundary {
    segment: usize,
    fraction: f64,
}

impl Boundary {
    /// Walk from the given end along the actual curves. Never manufacture
    /// a new tool orientation inside a changing-axis move.
    fn inset(pass: &ResolvedPass, mut back: f64, front: bool) -> Option<Self> {
        let n = pass.samples.len() - 1;
        for k in 0..n {
            let segment = if front { k } else { n - 1 - k };
            if back <= 0.0 {
                return Some(Self {
                    segment,
                    fraction: if front { 0.0 } else { 1.0 },
                });
            }
            let pair = &pass.samples[segment..segment + 2];
            let length = resolved_curve(pass, segment, pair).length();
            if length - back < 1e-6 || pair[0].axis != pair[1].axis {
                back -= length;
                continue;
            }
            let t = back / length;
            return Some(Self {
                segment,
                fraction: if front { t } else { 1.0 - t },
            });
        }
        None
    }
}

impl ResolvedPass {
    /// Back off only at clipped ends. Preserve the entry when only the
    /// final departure failed.
    pub(super) fn stopped_short(&self, back: f64, keep_entry: bool) -> Option<Self> {
        let front = !keep_entry && self.split_before.is_some_and(SplitReason::at_obstacle);
        let rear = self.split_after.is_some_and(SplitReason::at_obstacle);
        if !front && !rear {
            return None;
        }
        let from = Boundary::inset(self, if front { back } else { 0.0 }, true)?;
        let to = Boundary::inset(self, if rear { back } else { 0.0 }, false)?;
        if from.segment > to.segment || (from.segment == to.segment && from.fraction >= to.fraction)
        {
            return None;
        }
        Run {
            from,
            to,
            blocked: None,
        }
        .piece(self)
    }
}

pub(super) struct Run {
    from: Boundary,
    to: Boundary,
    /// A tip on the first interval whose sweep was refused.
    pub(super) blocked: Option<Point3>,
}

impl Run {
    /// Keep all interior samples and their source records. Move an end
    /// only within its own fixed-axis primitive. Existing split causes at
    /// the original endpoints survive.
    pub(super) fn piece(&self, pass: &ResolvedPass) -> Option<ResolvedPass> {
        let mut part = pass.slice(self.from.segment..self.to.segment + 2);
        for (at, front) in [(self.from, true), (self.to, false)] {
            let i = at.segment;
            if (front && at.fraction == 0.0) || (!front && at.fraction == 1.0) {
                continue;
            }
            let curve = resolved_curve(pass, i, &pass.samples[i..i + 2]);
            let edge = if self.from.segment == self.to.segment {
                sub_curve(curve, self.from.fraction, self.to.fraction)?
            } else if front {
                sub_curve(curve, at.fraction, 1.0)?
            } else {
                sub_curve(curve, 0.0, at.fraction)?
            };
            let j = if front { 0 } else { part.samples.len() - 1 };
            let sample = &mut part.samples[j];
            sample.tip = if front { edge.start() } else { edge.end() };
            sample.contact = None;
            if let Some(lift) = part.off_contact.get_mut(j) {
                *lift = None;
            }
            if let (Some(out), Some(original)) =
                (&mut part.guide_parameters, &pass.guide_parameters)
            {
                out[j] = original[i] + (original[i + 1] - original[i]) * at.fraction;
            }
            if !part.curves.is_empty() {
                part.curves[i - self.from.segment] = edge;
            }
        }
        if self.from.segment > 0 || self.from.fraction > 0.0 {
            part.split_before = Some(SplitReason::SweepCollision);
        }
        if self.to.segment + 2 < pass.samples.len() || self.to.fraction < 1.0 {
            part.split_after = Some(SplitReason::SweepCollision);
        }
        Some(part)
    }
}

/// Search for all disjoint accessible stretches, in execution order.
/// Refine a failed interval to a fraction of the transfer margin, never
/// below the geometric tolerance. Unknown intervals stay out of the cut.
pub(super) fn stock_runs(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
) -> Result<Option<Vec<Run>>, PlanError> {
    let axis = pass.samples[0].axis;
    if pass.info.prepared_entry
        || pass.info.wear.is_some()
        || pass
            .samples
            .iter()
            .any(|s| s.axis != axis || s.kind != MoveKind::Cut)
    {
        return Ok(None);
    }
    let resolution = (checks.options.stock.margin / 4.0).max(checks.env.tolerance.total());
    let mut budget = MAX_SUBDIVISIONS;
    let mut runs: Vec<Run> = Vec::new();
    let mut stack = Vec::new();
    for (segment, pair) in pass.samples.windows(2).enumerate() {
        let curve = resolved_curve(pass, segment, pair);
        stack.push((0.0, 1.0));
        while let Some((a, b)) = stack.pop() {
            let Some(edge) = sub_curve(curve, a, b) else {
                return Ok(None);
            };
            let motion = Motion {
                curve: edge,
                axis,
                kind: MoveKind::Cut,
            };
            let clear = checks.stock_clear(motion, true, 0.0)?;
            if !clear && edge.length() > resolution && budget > 0 {
                budget -= 1;
                let mid = (a + b) / 2.0;
                stack.push((mid, b));
                stack.push((a, mid));
                continue;
            }
            let to = Boundary {
                segment,
                fraction: b,
            };
            match runs.last_mut() {
                Some(previous) if previous.blocked.is_none() == clear => previous.to = to,
                _ => runs.push(Run {
                    from: Boundary {
                        segment,
                        fraction: a,
                    },
                    to,
                    blocked: (!clear).then(|| edge.point_at(edge.length() * 0.5)),
                }),
            }
        }
    }
    Ok((runs.len() > 1).then_some(runs))
}
