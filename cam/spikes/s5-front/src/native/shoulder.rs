//! Two successive open shoulders can share an axial step. Keep the actual
//! shelf heights and leave the original schedule intact until the motion
//! judge has accepted the replacement.

use std::ops::Range;

use chipwise_camcore::pattern::PatternCtx;
use chipwise_geom::{Aabb2, OffsetOptions, Point2, plane2d::EdgeKind};
use chipwise_ops_prismatic::adaptive::{LevelFamily, RoughingLevel};
use chipwise_stockview::StockView;
use rayon::prelude::*;

use super::{
    inputs::{Recipe, Scheduled, ScheduledSource, through_floors},
    prepared::AxialLimit,
    taper,
};
use crate::section::{Level, LevelPlan};

pub(super) struct Trial {
    pub original_len: usize,
    pub levels: Vec<Scheduled>,
    /// The only descent that goes past a shelf before cutting that shelf.
    pub crossing: usize,
    pub bounds: Aabb2,
}

/// Adjacent floor intervals, including all cleanup levels belonging to
/// their bases. Each base occurs in at most two proposals.
pub(super) fn intervals(schedule: &[Scheduled], stops: &[f64]) -> Vec<(Range<usize>, f64)> {
    let mut stops = stops.to_vec();
    stops.sort_by(f64::total_cmp);
    let mut splits = vec![(0, 0.)];
    for (i, cut) in schedule.iter().enumerate() {
        if matches!(cut.source, ScheduledSource::Base { .. })
            && stops
                .binary_search_by(|z| z.total_cmp(&cut.level.depth))
                .is_ok()
        {
            let mut end = i + 1;
            while schedule
                .get(end)
                .is_some_and(|cut| cut.source == ScheduledSource::StepUp)
            {
                end += 1;
            }
            splits.push((end, cut.level.depth));
        }
    }
    if splits.last().unwrap().0 < schedule.len() {
        splits.push((schedule.len(), 0.));
    }
    splits
        .windows(3)
        .map(|p| (p[0].0..p[2].0, p[1].1))
        .collect()
}

/// Only a rounding loss in the two independent division counts can save a
/// complete axial layer. Split the shared step at the exact shelf for cleanup.
fn fit(
    top: f64,
    floor: f64,
    bottom: f64,
    stepdown: f64,
    count: usize,
    tolerance: f64,
) -> Option<Vec<RoughingLevel>> {
    let mut levels = through_floors(top, bottom, &[], stepdown, 0.).ok()?;
    if levels.len() + 1 != count {
        return None;
    }
    let i = levels.iter().position(|l| {
        l.top - floor > tolerance && floor - l.depth > tolerance && l.top - l.depth <= stepdown
    })?;
    let top = levels[i].top;
    levels[i].top = floor;
    levels.insert(i, RoughingLevel { top, depth: floor });
    Some(levels)
}

fn open(cut: &Scheduled) -> bool {
    cut.section.removable.components().len() == 1
        && cut.section.centre_domain.components().len() == 1
        && cut
            .section
            .edges
            .iter()
            .any(|edge| edge.kind == EdgeKind::Open)
}

pub(super) fn propose(
    ctx: &PatternCtx<'_>,
    family: &dyn LevelFamily,
    recipe: &Recipe<'_>,
    usual: &[Scheduled],
    floor: f64,
    spare: usize,
) -> Option<Trial> {
    if usual.iter().any(|s| s.source.refinement()) {
        return None;
    }
    let bases: Vec<_> = usual
        .iter()
        .filter(|s| matches!(s.source, ScheduledSource::Base { .. }))
        .collect();
    if !bases.iter().all(|s| open(s)) {
        return None;
    }
    let tolerance = ctx.tolerance.total();
    let base = fit(
        bases.first()?.level.top,
        floor,
        bases.last()?.level.depth,
        recipe.goal.params.stepdown,
        bases.len(),
        tolerance,
    )?;
    // Re-section at the actual new depths. Refinements, lost access or an
    // unresolved section retain the ordinary unmodified schedule.
    let cuts = base
        .par_iter()
        .enumerate()
        .map(|(slab, &level)| {
            let section = family.section(ctx, level, &recipe.goal.params).ok()?;
            let cut = Scheduled {
                level,
                section,
                source: ScheduledSource::Base { slab },
            };
            open(&cut).then_some(cut)
        })
        .collect::<Option<Vec<_>>>()?;
    let options = OffsetOptions {
        tolerance_mm: (tolerance / 20.).min(0.005),
    };
    // Only exchange prismatic floors. At both the original and the
    // proposed depths the cutter must see the same legal centres within
    // each band. A ramp, lateral shift or split stays in the ordinary order.
    let upper = bases.iter().find(|s| s.level.depth == floor)?;
    let lower = bases.last()?;
    let wide = &upper.section.centre_domain;
    let narrow = &lower.section.centre_domain;
    if lower.section.removable.area() >= upper.section.removable.area()
        || !taper::subset(narrow, wide, options)?
    {
        return None;
    }
    let prismatic = |s: &Scheduled| {
        let domain = if s.level.depth < floor { narrow } else { wide };
        let actual = &s.section.centre_domain;
        actual == domain
            || actual
                .boolean(domain, chipwise_geom::BooleanOp::Xor, options)
                .is_ok_and(|change| change.region.components().is_empty())
    };
    if !bases.iter().copied().all(prismatic) || !cuts.iter().all(prismatic) {
        return None;
    }
    // Include air landings around the material. Every actual removing
    // sweep must still fit this crop before it can be used for comparison.
    let bounds = cuts
        .iter()
        .chain(bases.iter().copied())
        .fold(Aabb2::empty(), |bounds, s| {
            bounds.union(&s.section.removable.bounds())
        })
        .expanded(2.0 * ctx.cutter.profile().max_radius());
    let mut levels = recipe.refine(ctx, family, &base, cuts).ok()?;
    if levels.len() > usual.len() + spare || levels.iter().any(|s| s.source.refinement()) {
        return None;
    }
    let crossing = levels.iter().position(|s| s.level.depth == floor)?;
    let next = levels.iter().position(|s| s.level.depth < floor)?;
    let mut deep = levels.remove(next);
    deep.level.top = levels[crossing].level.top;
    // Section the whole descent, including material above the higher shelf.
    deep.section = family.section(ctx, deep.level, &recipe.goal.params).ok()?;
    if !open(&deep) || !prismatic(&deep) {
        return None;
    }
    levels.insert(crossing, deep);
    Some(Trial {
        original_len: usual.len(),
        levels,
        crossing,
        bounds,
    })
}

/// The level planner can space rows using the new stock boundary. Only
/// take off leading strokes whose actual cutting cylinders are empty.
pub(super) fn return_plan(
    ctx: &PatternCtx<'_>,
    stock: &dyn StockView,
    recipe: &Recipe<'_>,
    level: &Level,
    planner: &dyn super::LevelPlanner,
) -> Result<Option<LevelPlan>, String> {
    let clear = AxialLimit {
        stepdown: 0.,
        radius: level.tool_radius,
        flute: ctx.cutter.flute_length(),
        tolerance: ctx.tolerance.total(),
    };
    let lift = |p| {
        ctx.chart
            .lift(Point2::from_array(p), level.depth)
            .ok()
            .map(|p| p.point)
    };
    let in_air = |a, b| {
        let (Some(from), Some(to)) = (lift(a), lift(b)) else {
            return false;
        };
        !ctx.cancellation.is_cancelled()
            && clear.clear_above(stock, recipe.goal.frame.axis, from, to)
    };
    let mut plan = planner.plan_revisit(level, &in_air)?;
    if !plan.entries.is_empty() {
        return Ok(None);
    }
    let mut count = 0;
    for pass in &plan.passes {
        let &[a, b] = pass.points.as_slice() else {
            break;
        };
        if !in_air(a, b) {
            break;
        }
        count += 1;
    }
    if count == 0 || count == plan.passes.len() {
        return Ok(None);
    }
    plan.passes.drain(..count);
    plan.proposed.drain(..count.min(plan.proposed.len()));
    // The first retained cut has a new predecessor. Replan its arrival.
    if let Some(link) = plan.proposed.first_mut() {
        *link = None;
    }
    Ok(Some(plan))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_shared_step_keeps_the_floor_at_either_end_of_the_cut_range() {
        for (top, shelf, bottom, count) in [(12., 11., 4., 4), (0., -7., -8., 4), (5., 0., -6.5, 5)]
        {
            let levels = fit(top, shelf, bottom, 3., count, 0.1).unwrap();
            assert_eq!(levels.len(), count);
            assert_eq!(levels.first().unwrap().top, top);
            assert_eq!(levels.last().unwrap().depth, bottom);
            let crossing = levels.windows(2).find(|w| w[0].depth == shelf).unwrap();
            assert_eq!(crossing[1].top, shelf);
            assert!(crossing[0].top - crossing[1].depth <= 3.);
            assert!(
                levels
                    .iter()
                    .all(|l| l.top > l.depth && l.top - l.depth <= 3.)
            );
        }
    }

    #[test]
    fn no_repacking_without_a_whole_layer_or_with_a_fractional_skin() {
        assert!(fit(12., 6., 0., 3., 4, 0.1).is_none());
        assert!(fit(8., 5.02, 0., 3., 3, 0.1).is_none());
        // 6.05 + 2.95 takes four steps separately and three together,
        // but the upper shelf is just 0.05 mm from a regular cut.
        assert!(fit(9., 2.95, 0., 3., 4, 0.1).is_none());
    }
}
