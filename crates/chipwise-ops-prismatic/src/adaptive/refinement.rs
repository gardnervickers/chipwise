//! Extra axial levels limited to enclosed pockets with changing tool fit.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind},
};
use chipwise_geom::{Aabb2, Region2};
use rayon::prelude::*;

use super::{AdaptiveSection, LevelFamily, MAX_LEVELS, RoughingLevel, RoughingParams, error};

/// The reason a local axial cut is present.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefinementKind {
    /// Fine divisions of a regular slab where one or more pockets taper.
    Taper,
    /// Shallow trials under a pocket that disappears at the slab's floor.
    Terminal,
}

/// A local section and the regular slab that supplied its axial interval.
#[derive(Clone, Debug)]
pub struct RefinedSection {
    /// Axial interval of the fine cut.
    pub level: RoughingLevel,
    /// Section with tool centres restricted to the refined pockets.
    pub section: AdaptiveSection,
    /// Index into the base level schedule.
    pub slab: usize,
    /// Regular taper or terminal trial.
    pub kind: RefinementKind,
}

/// Insert local sections where an enclosed pocket narrows with depth.
/// Pass the ordered base schedule and its corresponding sections.
pub fn refined_sections(
    ctx: &PatternCtx<'_>,
    family: &dyn LevelFamily,
    params: &RoughingParams,
    schedule: &[RoughingLevel],
    sections: &[&AdaptiveSection],
) -> Result<Vec<RefinedSection>, PlanError> {
    if schedule.len() != sections.len() {
        return Err(error(
            ctx,
            PlanErrorKind::InvalidInput,
            "Cavity refinement needs a section for each base level.",
        ));
    }
    let tolerance = ctx.tolerance.total();
    let radius = ctx.cutter.profile().max_radius();
    let spacing = (radius / 10.0).max(tolerance);
    if !family.refines_sloping_pockets() || params.stepdown <= spacing || schedule.len() < 2 {
        return Ok(Vec::new());
    }

    let enclosed: Vec<_> = sections
        .iter()
        .map(|section| enclosed_bounds(section, radius))
        .collect();
    let mut pockets = vec![Vec::new(); schedule.len()];
    let mut terminal = vec![Vec::new(); schedule.len()];
    for (upper, adjacent) in enclosed.windows(2).enumerate() {
        let mut midpoint = None;
        for shallow in &adjacent[0] {
            let contains = |deep: &Aabb2| contains_bounds(*shallow, *deep, tolerance);
            let Some(deep) = adjacent[1].iter().find(|deep| contains(deep)) else {
                continue;
            };
            let change = shallow.extent() - deep.extent();
            let across = usize::from(change.y > change.x);
            let closes = enclosed
                .get(upper + 2)
                .is_some_and(|after| !after.iter().any(contains));
            let steep = change[across] > radius / 2.0;
            if !steep && !(closes && change[across] > 2.0 * tolerance) {
                continue;
            }

            // A pocket with a step or the top of an island can change
            // abruptly. It does not benefit from re-clearing either of the
            // constant sections on both sides of that height.
            if midpoint.is_none() {
                let top = schedule[upper].depth;
                let depth = top.midpoint(schedule[upper + 1].depth);
                let section = family.section(ctx, RoughingLevel { top, depth }, params)?;
                midpoint = Some(enclosed_bounds(&section, radius));
            }
            let tapers = midpoint.as_ref().unwrap().iter().any(|&middle| {
                contains(&middle)
                    && contains_bounds(middle, *deep, tolerance)
                    && shallow.extent()[across] - middle.extent()[across] > tolerance / 2.0
                    && middle.extent()[across] - deep.extent()[across] > tolerance / 2.0
            });
            if !tapers {
                continue;
            }
            if steep {
                pockets[upper].push(*shallow);
                pockets[upper + 1].push(*shallow);
            }
            if closes {
                terminal[upper + 2].push(*deep);
            }
        }
    }

    let mut work = Vec::new();
    let available = MAX_LEVELS.saturating_sub(schedule.len());
    let over_budget = || {
        error(
            ctx,
            PlanErrorKind::ToleranceNotAchievable,
            "Extra cavity cuts exceed the axial level budget.",
        )
    };
    for (slab, ((level, pockets), terminal)) in
        schedule.iter().zip(&pockets).zip(&terminal).enumerate()
    {
        if !pockets.is_empty() {
            let count = ((level.top - level.depth) / spacing).ceil() as usize;
            // The last division already belongs to the base schedule.
            if count.saturating_sub(1) > available - work.len() {
                return Err(over_budget());
            }
            let step = (level.top - level.depth) / count as f64;
            work.extend((1..count).map(|i| {
                (
                    RoughingLevel {
                        depth: level.top - step * i as f64,
                        top: level.top - step * (i - 1) as f64,
                    },
                    pockets,
                    slab,
                    RefinementKind::Taper,
                )
            }));
        }
        if !terminal.is_empty() && pockets.is_empty() {
            let trial_step = spacing / 4.0;
            work.extend((1..=2).filter_map(|i| {
                let depth = level.top - trial_step * f64::from(i);
                (depth > level.depth).then_some((
                    RoughingLevel {
                        depth,
                        top: depth + trial_step,
                    },
                    terminal,
                    slab,
                    RefinementKind::Terminal,
                ))
            }));
            if work.len() > available {
                return Err(over_budget());
            }
        }
    }
    let results: Vec<_> = work
        .par_iter()
        .map(|&(level, pockets, slab, kind)| {
            let mut section = family.section(ctx, level, params)?;
            let contours = section
                .centre_domain
                .components()
                .iter()
                .filter(|component| {
                    let bounds = component.outer.bounds();
                    inside_stock(&section.stock, bounds, radius)
                        && pockets.iter().any(|pocket| bounds.intersects(pocket))
                })
                .flat_map(|component| {
                    std::iter::once(component.outer.clone()).chain(component.holes.iter().cloned())
                })
                .collect();
            section.centre_domain =
                Region2::from_contours(contours, tolerance / 100.0).map_err(|err| {
                    error(ctx, PlanErrorKind::ToleranceNotAchievable, err.to_string())
                })?;
            Ok(RefinedSection {
                level,
                section,
                slab,
                kind,
            })
        })
        .collect();
    results.into_iter().collect()
}

fn contains_bounds(outer: Aabb2, inner: Aabb2, tolerance: f64) -> bool {
    let envelope = outer.expanded(tolerance);
    envelope.contains_point(inner.min) && envelope.contains_point(inner.max)
}

fn enclosed_bounds(section: &AdaptiveSection, radius: f64) -> Vec<Aabb2> {
    section
        .centre_domain
        .components()
        .iter()
        .map(|component| component.outer.bounds())
        .filter(|&bounds| inside_stock(&section.stock, bounds, radius))
        .collect()
}

fn inside_stock(stock: &Region2, bounds: Aabb2, radius: f64) -> bool {
    // Signed clearance is 1-Lipschitz. The half-diagonal and cutter radius
    // enclose the complete sweep, even for a blank with interior holes.
    stock.signed_clearance(bounds.center()) > bounds.extent().length() / 2.0 + radius
}
