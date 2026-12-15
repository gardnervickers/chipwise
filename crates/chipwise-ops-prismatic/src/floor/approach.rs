//! Interior approach lines for the shared finishing linker.

use chipwise_camcore::{
    pattern::{EntryRunway, PatternCtx},
    pipeline::{PlanError, Stage},
};
use chipwise_geom::{
    Point2, Vec2,
    plane2d::{Plane2dError, Region2, Seg2},
};

use super::{invalid, planar};

pub(super) const RAMP_ANGLE: f64 = 3.0_f64.to_radians();

/// A wall can block every column along a row. Intersect a circle at
/// the intended ramp run with the actual tool-centre region. Even a
/// narrow opening between islands has its own interval on this circle.
pub(super) fn interior_runway(
    ctx: &PatternCtx<'_>,
    region: &Region2,
    first: Seg2,
    skin: f64,
) -> Result<Option<EntryRunway>, PlanError> {
    let join = first.from();
    let tangent = first.tangent_at(0.0).map_err(|e| planar(ctx, e))?.get();
    let point = |p| {
        ctx.chart
            .lift(p, ctx.depth)
            .map(|sample| sample.point)
            .map_err(|e| invalid(ctx, e.to_string()))
    };
    let slope = chipwise_trig::tan(RAMP_ANGLE);
    let max_run = region.bounds().extent().length();
    // Look for a single descent first. Only then consider the shorter
    // footprint of a return over the same line.
    // On sampled stock the nominal top of the skin can lie in an
    // occupied cell. Offer room for one extra cell along the same
    // contained approach. The linker can still use a shorter prefix.
    let nominal = skin + ctx.tolerance.total();
    let pitch = ctx
        .stock
        .and_then(|stock| stock.sampling_pitch())
        .unwrap_or(0.);
    for legs in 1..=3 {
        for height in [nominal + pitch, nominal, skin] {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let run = height / (slope * f64::from(legs));
            if run <= 1e-9 || run > max_run {
                continue;
            }
            if let Some(inside) =
                clear_start(region, join, tangent, run).map_err(|e| planar(ctx, e))?
            {
                return Ok(Some(EntryRunway {
                    join: point(join)?,
                    inside: point(inside)?,
                }));
            }
        }
    }
    Ok(None)
}

fn clear_start(
    region: &Region2,
    join: Point2,
    tangent: Vec2,
    run: f64,
) -> Result<Option<Point2>, Plane2dError> {
    // Put the circle seam behind the row. Rank by space at the approach
    // column, then check the whole chord, including any holes in between.
    let circle = |radius: f64| {
        let seam = join - tangent * radius;
        Seg2::Arc {
            from: seam,
            to: seam,
            center: join,
            ccw: true,
        }
    };
    let ring = circle(run);
    let mut sectors = region.segment_intervals(ring)?;
    // A clear launch point can be hidden behind an island. If it is,
    // intersect the remaining sectors with a circle *inside* that gap.
    // Every admissible straight approach must also cross this circle in
    // the region. Bound the search, but always check the complete chord.
    for _ in 0..8 {
        let mut best = None;
        let mut clearance = 0.0;
        for interval in &sectors {
            let width = interval.end - interval.start;
            let half = (4.0 * width).floor() as i32;
            for i in -half..=half {
                let t = 0.5 + f64::from(i) / f64::from(2 * half + 1);
                let at = ring.point_at(interval.start + width * t);
                let space = region.signed_clearance(at);
                if space > clearance {
                    clearance = space;
                    best = Some(at);
                }
            }
        }
        let Some(to) = best else { break };
        let spans = region.segment_intervals(Seg2::Line { from: join, to })?;
        let Some(first) = spans.first() else { break };
        // The join is itself a clipped endpoint. Allow the endpoint
        // tolerance plus reconstruction roundoff in model coordinates,
        // never a gap between separate intervals.
        let scale = join.abs().max(to.abs()).max_element().max(run);
        let endpoint = 1e-9 + 64.0 * f64::EPSILON * scale;
        let gap = if first.start * run > endpoint {
            0.0..first.start
        } else if spans.len() > 1 || (1.0 - first.end) * run > endpoint {
            first.end..spans.get(1).map_or(1.0, |s| s.start)
        } else {
            return Ok(Some(to));
        };
        let inner = region.segment_intervals(circle(0.5 * (gap.start + gap.end) * run))?;
        let mut visible = Vec::new();
        let mut prior = sectors.as_slice();
        for arc in inner {
            while let Some(s) = prior.first().filter(|s| s.start < arc.end) {
                let overlap = s.start.max(arc.start)..s.end.min(arc.end);
                if !overlap.is_empty() {
                    visible.push(overlap);
                }
                if s.end > arc.end {
                    break;
                }
                prior = &prior[1..];
            }
        }
        sectors = visible;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::plane2d::{BooleanOp, OffsetOptions};

    #[test]
    fn ramp_columns_must_be_visible_from_the_join_across_the_whole_floor() {
        let strip = Region2::rectangle(Point2::new(0., -2.), Point2::new(10., 2.)).unwrap();
        let island = Region2::rectangle(Point2::new(2., -1.), Point2::new(4., 1.)).unwrap();
        let cut = strip
            .boolean(&island, BooleanOp::Difference, OffsetOptions::default())
            .unwrap()
            .region;
        let join = Point2::new(1., 0.);
        // The launch circle reaches the far side, but every chord crosses
        // the island. An open strip at the same coordinates works.
        assert!(clear_start(&cut, join, Vec2::X, 7.).unwrap().is_none());
        assert!(clear_start(&strip, join, Vec2::X, 7.).unwrap().is_some());
        // An intersection rounded onto the clipper's boundary band and
        // a start separated from that band by a real gap.
        for (x, visible) in [(-1e-9 - f64::EPSILON, true), (-1e-5, false)] {
            assert_eq!(
                clear_start(&strip, Point2::new(x, 0.), Vec2::X, 3.)
                    .unwrap()
                    .is_some(),
                visible
            );
        }
    }

    #[test]
    fn ramp_finds_the_visible_part_of_a_narrow_opening_beside_a_round_island() {
        let wall = Region2::rectangle(Point2::new(0., -8.), Point2::new(12., 8.)).unwrap();
        let island = Region2::circle(Point2::new(5., 0.), 4.).unwrap();
        let cut = wall
            .boolean(&island, BooleanOp::Difference, OffsetOptions::default())
            .unwrap()
            .region;
        let join = Point2::new(1., 0.);
        for heading in [Vec2::X, Vec2::new(-0.8, 0.6)] {
            let start = clear_start(&cut, join, heading, 3.5).unwrap().unwrap();
            assert!(start.x > 0. && start.x <= join.x + 1e-8);
            assert!((start.distance(join) - 3.5).abs() < 1e-8);
            for i in 0..=64 {
                let p = join.lerp(start, f64::from(i) / 64.);
                assert!(p.distance(Point2::new(5., 0.)) >= 4. - 1e-9);
            }
        }
    }
}
