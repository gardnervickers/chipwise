//! Local cutter-footprint height queries against the incoming snapshot.

use chipwise_geom::{Aabb2, Point2, Vec2};
use chipwise_stockview::{Grid2, PlaneFrame, RoundFootprint, StockError, StockView};

pub(super) use chipwise_stockview::ContactHeights as StockLevels;

pub(super) fn levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    point_angle: Option<f64>,
    edge_tolerance: f64,
) -> Result<StockLevels, StockError> {
    sample_levels(stock, frame, center, radius, point_angle, edge_tolerance, 9)
}

pub(super) fn pilot_levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    tolerance: f64,
) -> Result<Option<StockLevels>, StockError> {
    // Inspect the pilot at the transverse planning tolerance. Odd grids
    // retain the centre ray.
    let side = ((2.0 * radius / tolerance).ceil() as usize | 1).max(9);
    if side > 257 {
        return Ok(None);
    }
    sample_levels(stock, frame, center, radius, None, 0.0, side).map(Some)
}

fn sample_levels(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    center: Point2,
    radius: f64,
    point_angle: Option<f64>,
    edge_tolerance: f64,
    side: usize,
) -> Result<StockLevels, StockError> {
    // Cover both the centre and the annulus, which may still need machining
    // when a pilot has opened the centre. The outer ring of cell centres lies
    // just inside the wall. The exact swept clearance check follows this query.
    let half_width = Vec2::splat(radius);
    let grid = Grid2::new(
        Aabb2 {
            min: center - half_width,
            max: center + half_width,
        },
        [side, side],
    )?;
    let slope = match point_angle {
        Some(angle) if angle < std::f64::consts::PI => 1.0 / (angle / 2.0).tan(),
        _ => 0.0,
    };
    stock.contact_heights(
        frame,
        grid,
        RoundFootprint {
            center,
            radius,
            edge_tolerance,
            slope,
        },
    )
}

/// Check the incoming crest at stock resolution, independent of the linker's
/// swept fixture and non-cutting clearance. Neither an unprepared slab nor a
/// blank already cut down to the root is a thread blank.
pub(super) fn check_boss(
    job: &super::OpInput<'_>,
    env: &super::PlanEnv<'_>,
    site: &super::ResolvedHole,
) -> Result<(), super::PlanError> {
    use std::f64::consts::TAU;
    let hole = site.hole;
    let invalid = |msg| super::invalid(job, Some(hole.mouth), msg);
    let stock = env
        .stock
        .ok_or_else(|| invalid("External threading requires incoming boss stock."))?;
    let thread = hole
        .thread
        .ok_or_else(|| invalid("Missing external thread dimensions."))?;
    let radius = thread.major_diameter_mm / 2.;
    let wall = radius - site.cut_diameter_mm / 2.;
    let uncertainty = stock.sampling_error().max(env.tolerance.total());
    let step = stock
        .sampling_pitch()
        .unwrap_or(env.tolerance.total())
        .max(env.tolerance.total())
        .min(thread.pitch_mm / 2.);
    let n = (TAU * radius / step).ceil().max(12.);
    let rows = (site.tip_travel_mm / step).ceil().max(2.);
    if uncertainty >= wall || !(0.0..=1_000_000.).contains(&(n * rows)) {
        return Err(invalid(
            "The stock resolution or sampling limit cannot distinguish this boss crest from its root.",
        ));
    }
    let axis = hole.axis.get();
    let u = axis.any_orthonormal_vector();
    let v = axis.cross(u);
    let mut samples = Vec::with_capacity(n as usize * 2);
    for row in 0..rows as usize {
        env.cancellation.check(&job.op, super::Stage::Pattern)?;
        let depth = (row as f64 + 0.5) * site.tip_travel_mm / rows;
        let center = hole.mouth - axis * depth;
        samples.clear();
        for k in 0..n as usize {
            let (sin, cos) = chipwise_trig::sin_cos(TAU * k as f64 / n);
            let radial = u * cos + v * sin;
            samples.push(center + radial * (radius - uncertainty));
            samples.push(center + radial * (radius + uncertainty));
        }
        let votes = stock.occupied_batch(&samples);
        if votes.len() != samples.len()
            || votes
                .iter()
                .enumerate()
                .any(|(i, vote)| !matches!(vote,Ok(v) if v.inside==(i%2==0)))
        {
            return Err(invalid(
                "Prepare the full boss to its modeled major diameter before thread milling. Check incoming stock and the bottom height.",
            ));
        }
    }
    Ok(())
}
