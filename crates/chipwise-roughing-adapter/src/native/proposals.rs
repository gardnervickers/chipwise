//! Only the geometric proposal is independent of the accepted prefix, and
//! only after checking the complete live level. Never share links, stock
//! reads, gap decisions or audit results. Rates, heights and entry error
//! are fixed for this invocation of LivePattern::prepare.

use super::{Level, LevelPlan, PatternCtx, drive, inputs};
use rayon::prelude::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Proposals {
    /// Scheduled descending sections in reverse order, before live rolling.
    pending: Vec<(Level, LevelPlan)>,
    /// Compare can revisit the original floor and the lower levels of a
    /// shorter trial. Keep one proposal per depth for this group only.
    previous: BTreeMap<u64, (Level, LevelPlan)>,
    remaining_points: usize,
}

impl Proposals {
    pub(super) fn comparing() -> Self {
        Self {
            remaining_points: 512 * 1024,
            ..Self::default()
        }
    }

    fn take(&mut self, live: &Level) -> Option<LevelPlan> {
        if let Some((expected, plan)) = self.pending.pop() {
            if expected == *live {
                return Some(plan);
            }
            // A roll or a refused arrival changed the section. Do not keep
            // anticipating the same unchanged descent.
            self.pending.clear();
        }
        let (mut old, plan) = self.previous.remove(&live.depth.to_bits())?;
        // The sequence number labels diagnostics only. The same floor
        // can be first on one branch and last on another.
        old.level = live.level;
        (old == *live).then_some(plan)
    }

    fn remember(&mut self, level: &Level, plan: &LevelPlan) {
        if self.remaining_points == 0 {
            return;
        }
        // Charge the retained copies, including the ring and pass headers.
        let points = outlines(level)
            .chain(&plan.passes)
            .chain(&plan.lead_ins)
            .chain(plan.entries.iter().map(|entry| &entry.orbit))
            .chain(plan.proposed.iter().flatten())
            .chain(plan.gaps.iter().flat_map(|gap| &gap.rings))
            .map(|ring| ring.len() + 4)
            .sum::<usize>()
            + 32;
        if let Some(left) = self.remaining_points.checked_sub(points) {
            self.previous
                .insert(level.depth.to_bits(), (level.clone(), plan.clone()));
            self.remaining_points = left;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan(
        &mut self,
        ctx: &PatternCtx<'_>,
        recipe: &inputs::Recipe<'_>,
        live: &Level,
        wall: bool,
        heights: drive::Heights<'_>,
        scheduled: &inputs::Scheduled,
        following: &[inputs::Scheduled],
    ) -> Result<LevelPlan, String> {
        let solve = |input: &Level| {
            crate::level::plan(
                input,
                wall,
                heights.entry_error,
                &|| ctx.cancellation.is_cancelled(),
                &|points, link| heights.level_seconds(input, points, link),
            )
        };
        // Ascending walls use a different raster. A dump must see the
        // actual, chronological inputs, including repeated visits.
        if wall || std::env::var_os("CHIPWISE_CAM_LEVEL_DUMP").is_some() {
            return solve(live);
        }
        let plan = if let Some(plan) = self.take(live) {
            plan
        } else {
            let mut batch = Vec::new();
            // Only start a batch on an unchanged live section. Building a
            // scheduled Level converts rings, without reading stock. A later
            // failure is handled at that level against its actual input.
            let width = rayon::current_num_threads().min(4);
            if width > 1
                && !following.is_empty()
                && scheduled.source.refinement()
                && small(live)
                && recipe.level(ctx, live.level, scheduled)?.section == live.section
            {
                for next in following.iter().take(width - 1) {
                    if next.source != scheduled.source {
                        break;
                    }
                    let Ok(candidate) = recipe.level(ctx, live.level + 1 + batch.len(), next)
                    else {
                        break;
                    };
                    if !small(&candidate) {
                        break;
                    }
                    batch.push(candidate);
                }
            }
            if batch.is_empty() {
                solve(live)?
            } else {
                let (plan, pending) = rayon::join(
                    || solve(live),
                    || {
                        batch
                            .into_par_iter()
                            .rev()
                            .filter_map(|l| solve(&l).ok().map(|p| (l, p)))
                            .collect()
                    },
                );
                self.pending = pending;
                plan?
            }
        };
        self.remember(live, &plan);
        Ok(plan)
    }
}

fn outlines(level: &Level) -> impl Iterator<Item = &Vec<[f64; 2]>> {
    let section = &level.section;
    section
        .stock_polylines
        .iter()
        .chain(&section.centre_domain_polylines)
        .chain(&section.removable_polylines)
        .chain(&section.protected_polylines)
        .chain(&section.wall_offset_polylines)
}

/// Keep large rasters serial. Estimate the coarse window from all rings,
/// using the standard radius/128 pitch, four fine cells per coarse cell,
/// and space for padding. The kernel still enforces its own hard limit.
fn small(level: &Level) -> bool {
    let points = outlines(level).flatten().copied();
    let span =
        chipwise_geom::Aabb2::from_points(points.map(chipwise_geom::Point2::from_array)).extent();
    let cell = level.tool_radius / 32.0;
    (span.x / cell + 6.) * (span.y / cell + 6.) <= 1024.0 * 1024.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::Section;

    fn proposed() -> (Level, LevelPlan) {
        let outline = vec![vec![[0., 0.], [20., 0.], [20., 12.], [0., 12.]]];
        let level = Level {
            level: 3,
            top: -1.,
            depth: -2.,
            tool_radius: 2.,
            stepover: 0.6,
            max_engagement_rad: 1.,
            section: Section {
                stock_polylines: outline.clone(),
                centre_domain_polylines: outline.clone(),
                removable_polylines: outline,
                protected_polylines: vec![],
                wall_offset_polylines: vec![],
            },
        };
        let plan = crate::level::plan(&level, false, 0., &|| false, &|_, _| 1.).unwrap();
        (level, plan)
    }

    #[test]
    fn live_stock_and_travel_height_must_match_even_on_the_same_floor() {
        let (level, plan) = proposed();
        let mut proposals = Proposals::comparing();
        let mut changed = level.clone();
        changed.section.stock_polylines[0][1][0] = 19.75;
        proposals.pending = vec![(level.clone(), plan.clone()), (level.clone(), plan.clone())];
        assert!(proposals.take(&changed).is_none());
        assert!(proposals.pending.is_empty());
        proposals.remember(&level, &plan);
        assert!(proposals.take(&changed).is_none());
        proposals.remember(&level, &plan);
        let mut changed = level.clone();
        changed.top = changed.top.next_up();
        assert!(proposals.take(&changed).is_none());
        proposals.remember(&level, &plan);
        let mut renumbered = level.clone();
        renumbered.level += 1;
        assert_eq!(proposals.take(&renumbered).unwrap().passes, plan.passes);
    }

    #[test]
    fn large_windows_stay_serial_and_oversized_proposals_are_not_retained() {
        let (mut level, plan) = proposed();
        assert!(small(&level));
        level.tool_radius = 0.25;
        assert!(!small(&level));
        let mut proposals = Proposals {
            remaining_points: 1,
            ..Default::default()
        };
        proposals.remember(&level, &plan);
        assert!(proposals.take(&level).is_none());
    }
}
