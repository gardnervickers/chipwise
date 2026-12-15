//! Order the fragments of a one-way raster without reversing a stroke.
//! Only the linker can decide how to get between them.

use super::{Pass, PatternCtx, PlanError, Point2, Stage, ToleranceStage, Vec2, permute_rows};

type Stroke = (Point2, Point2);

pub(super) fn one_way(
    ctx: &PatternCtx<'_>,
    passes: &mut [Pass],
    ends: &[usize],
    tangent: Vec2,
) -> Result<(), PlanError> {
    if ends.iter().copied().eq(1..=passes.len()) {
        return Ok(());
    }
    let strokes: Vec<_> = passes
        .iter()
        .map(|p| {
            let Pass::Chart { path, .. } = p else {
                unreachable!("one-way chart path")
            };
            (path.segments[0].from(), path.segments.last().unwrap().to())
        })
        .collect();
    let order = scheduled(
        &strokes,
        ends,
        tangent,
        2. * (ctx.cutter.profile().max_radius()
            + ctx.tolerance.share(ToleranceStage::Tessellation)),
        || ctx.cancellation.check(ctx.op, Stage::Pattern),
    )?;
    permute_rows(passes, order);
    Ok(())
}

// Across a band of lines, the swept footprints of neighbouring columns
// must be disjoint when projected onto the feed direction. Their order can
// then change without moving a later cut ahead of an overlapping earlier
// one. Split the band on a merge, a split, or the loss of that separation.
// Use actual endpoints, including any extension through an open edge.
fn scheduled(
    strokes: &[Stroke],
    ends: &[usize],
    tangent: Vec2,
    separation: f64,
    mut check: impl FnMut() -> Result<(), PlanError>,
) -> Result<Vec<usize>, PlanError> {
    let mut order = Vec::with_capacity(strokes.len());
    let mut bounds = Vec::new();
    let mut line = 0;
    while line < ends.len() {
        check()?;
        let start = order.len();
        let width = ends[line] - start;
        if width <= 1 {
            order.extend(start..ends[line]);
            line += 1;
            continue;
        }
        let origin = strokes[start].0;
        bounds.clear();
        bounds.resize(width, (f64::INFINITY, f64::NEG_INFINITY));
        let mut end = start;
        while line < ends.len() && ends[line] - end == width {
            check()?;
            for (&(a, b), (lo, hi)) in strokes[end..ends[line]].iter().zip(&mut bounds) {
                let u = (a - origin).dot(tangent);
                let v = (b - origin).dot(tangent);
                *lo = lo.min(u.min(v));
                *hi = hi.max(u.max(v));
            }
            if bounds.windows(2).any(|w| w[1].0 - w[0].1 <= separation) {
                break;
            }
            end = ends[line];
            line += 1;
        }
        if end == start {
            // Even the first line has adjacent or overlapping footprints.
            order.extend(start..ends[line]);
            line += 1;
            continue;
        }
        // Include the two joins with the surrounding order. Score projected
        // travel only. Entry, fixture and stock checks still run in order.
        let cost = |path: &[usize]| {
            let mut last = order.last().map(|&i| strokes[i].1);
            let mut distance = 0.;
            for &i in path {
                if let Some(p) = last {
                    distance += p.distance(strokes[i].0);
                }
                last = Some(strokes[i].1);
            }
            if let (Some(p), Some(next)) = (last, strokes.get(end)) {
                distance += p.distance(next.0);
            }
            distance
        };
        let mut best: Vec<_> = (start..end).collect();
        let mut shortest = cost(&best);
        let mut candidate = Vec::with_capacity(end - start);
        for reverse in [false, true] {
            candidate.clear();
            for col in 0..width {
                let offset = if reverse { width - 1 - col } else { col };
                candidate.extend((start + offset..end).step_by(width));
            }
            let travel = cost(&candidate);
            if travel < shortest {
                std::mem::swap(&mut best, &mut candidate);
                shortest = travel;
            }
        }
        order.extend(best);
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(strokes: &[Stroke], order: &[usize]) -> f64 {
        order
            .windows(2)
            .map(|w| strokes[w[0]].1.distance(strokes[w[1]].0))
            .sum()
    }

    #[test]
    fn independent_strips_keep_their_feed_direction_and_monotone_advance() {
        for tangent in [Vec2::X, Vec2::new(-0.6, 0.8)] {
            for reverse in [false, true] {
                let point = |x, y| Point2::new(12., 38.) + tangent * x + tangent.perp() * y;
                let mut strokes = Vec::new();
                let mut ends = Vec::new();
                for y in 0..16 {
                    let y = f64::from(y) / 2.;
                    for x in [0., 27., 54.] {
                        let (a, b) = (point(x, y), point(x + 6., y));
                        strokes.push(if reverse { (b, a) } else { (a, b) });
                    }
                    ends.push(strokes.len());
                }
                let order = scheduled(&strokes, &ends, tangent, 4., || Ok(())).unwrap();
                let raster: Vec<_> = (0..strokes.len()).collect();
                assert!(distance(&strokes, &order) < 0.5 * distance(&strokes, &raster));
                for col in 0..3 {
                    assert!(
                        order
                            .iter()
                            .copied()
                            .filter(|i| i % 3 == col)
                            .eq((col..48).step_by(3))
                    );
                }
            }
        }
    }

    #[test]
    fn a_swept_overlap_stops_reordering_even_with_a_gap_between_centrelines() {
        let line = |x: f64, y: f64| (Point2::new(x + 2., y), Point2::new(x, y));
        // An unsplit line, a pair of columns, a shift through both
        // columns' footprints, an empty line, a tangent pair and a merge.
        let strokes = [
            line(0., 0.),
            line(0., 1.),
            line(20., 1.),
            line(0., 2.),
            line(20., 2.),
            line(16., 3.),
            line(36., 3.),
            line(1., 5.),
            line(7., 5.),
            line(8., 6.),
        ];
        let order = scheduled(&strokes, &[1, 3, 5, 7, 7, 9, 10], Vec2::X, 4., || Ok(())).unwrap();
        let input: Vec<_> = (0..strokes.len()).collect();
        assert!(distance(&strokes, &order) < distance(&strokes, &input));
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, input);
        let position = |n| order.iter().position(|&i| i == n).unwrap();
        assert!(position(4) < position(5));
        assert!(position(7) < position(8));
        assert_eq!(order[0], 0);
        assert_eq!(order[9], 9);
    }
}
