use chipwise_geom::{
    Aabb3, Unit3, Vec2, Vec3,
    removal::{RemovalPlane, RemovalVolume, RemovalVolumes},
};

use super::*;

// The centerline and widest offset are both chorded within this share of
// the tessellation budget. Use the remainder for clipping and cutter checks.
pub(super) fn volumes(
    ctx: &PatternCtx<'_>,
    ready: Vec<(Seg2, Placement)>,
) -> Result<RemovalVolumes, PlanError> {
    let sharp = ready.into_iter().filter(|(_, at)| at.sharp).collect();
    let tolerance = ctx.tolerance.share(ToleranceStage::Fitting);
    let chord = ctx.tolerance.share(ToleranceStage::Tessellation) / 4.0;
    let band = ctx.tolerance.total() * 0.55;
    let mut cells = Vec::new();
    for (chain, at) in edges::chain(ctx, sharp, tolerance)? {
        let mut points = vec![chain.segments()[0].from()];
        for curve in chain.segments() {
            let count = match *curve {
                Seg2::Line { .. } => 1.0,
                Seg2::Arc { from, center, .. } => {
                    let radius =
                        from.distance(center) + at.width.max(at.wall_draft.abs() * at.depth);
                    let angle = 4.0 * ((chord / (2.0 * radius)).sqrt().min(0.5)).asin();
                    (curve.sweep().abs() / angle).ceil().max(1.0)
                }
            };
            if !count.is_finite() || points.len() as f64 + count > 65_536.0 {
                return Err(error(ctx, None, "Chamfer removal exceeds the chord limit."));
            }
            points.extend((1..=count as usize).map(|i| curve.point_at(i as f64 / count)));
        }
        let tangents: Vec<_> = points
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).normalize())
            .collect();
        let bisect = |i: usize| {
            let prev = i
                .checked_sub(1)
                .and_then(|i| tangents.get(i))
                .copied()
                .or_else(|| chain.is_closed().then(|| tangents[tangents.len() - 1]));
            let next = tangents
                .get(i)
                .copied()
                .or_else(|| chain.is_closed().then(|| tangents[0]));
            match (prev, next) {
                (Some(a), Some(b)) => (a + b).try_normalize().unwrap_or(b),
                _ => prev.or(next).unwrap_or(Vec2::X),
            }
        };
        for (i, pair) in points.windows(2).enumerate() {
            let Some(cell) = cell(
                ctx,
                at,
                [pair[0], pair[1]],
                tangents[i],
                [bisect(i), bisect(i + 1)],
                band,
                chord,
            )?
            else {
                return Err(error(
                    ctx,
                    None,
                    "Cannot form a closed chamfer removal volume.",
                ));
            };
            cells.push(cell);
        }
    }
    Ok(RemovalVolumes::new(cells))
}

fn cell(
    ctx: &PatternCtx<'_>,
    at: Placement,
    [start, end]: [Point2; 2],
    tangent: Vec2,
    [entry, exit]: [Vec2; 2],
    band: f64,
    chord: f64,
) -> Result<Option<RemovalVolume>, PlanError> {
    let inward = tangent.perp();
    let axis = ctx
        .chart
        .nominal_axis(start, at.top)
        .map_err(|err| error(ctx, None, err.to_string()))?;
    let origin = lift(ctx, start, at.top)?;
    let end3 = lift(ctx, end, at.top)?;
    let lift_vector =
        |v: Vec2| -> Result<Vec3, PlanError> { Ok(lift(ctx, start + v, at.top)? - origin) };
    let normal =
        |v: Vec3| Unit3::new(v).ok_or_else(|| error(ctx, Some(origin), "Invalid removal plane."));
    let inward3 = lift_vector(inward)?;
    let slope = at.width / at.depth + at.wall_draft;
    let top = RemovalPlane {
        at: origin + axis.get() * band,
        normal: axis,
    };
    let wall_n = normal(-inward3 + axis.get() * at.wall_draft)?;
    let wall = RemovalPlane {
        at: origin + wall_n.get() * (band + chord),
        normal: wall_n,
    };
    let bevel_n = normal(inward3 - axis.get() * slope)?;
    let bevel = RemovalPlane {
        at: origin + inward3 * at.width + bevel_n.get() * (band + chord),
        normal: bevel_n,
    };
    let cap_start = normal(lift_vector(-entry)?)?;
    let cap_end = normal(lift_vector(exit)?)?;
    let cap_pad = band + chord;
    let begin = RemovalPlane {
        at: origin + cap_start.get() * cap_pad,
        normal: cap_start,
    };
    let finish = RemovalPlane {
        at: end3 + cap_end.get() * cap_pad,
        normal: cap_end,
    };

    // The cross-section is bounded by the top, wall and bevel. Intersect
    // each vertex with both mitre caps to enclose the resulting prism.
    let wall_pad = (band + chord) * at.wall_draft.hypot(1.0);
    let bevel_pad = (band + chord) * slope.hypot(1.0);
    let bottom = -(at.width + bevel_pad + wall_pad) / (slope - at.wall_draft);
    let cross = [
        (-wall_pad + at.wall_draft * band, band),
        (at.width + bevel_pad + slope * band, band),
        (-wall_pad + at.wall_draft * bottom, bottom),
    ];
    let mut vertices = Vec::with_capacity(6);
    for (radial, z) in cross {
        for (edge, cap, padding) in [(start, entry, -cap_pad), (end, exit, cap_pad)] {
            let along = (padding - inward.dot(cap) * radial) / tangent.dot(cap);
            vertices.push(lift(
                ctx,
                edge + inward * radial + tangent * along,
                at.top + z,
            )?);
        }
    }
    let bounds = Aabb3::from_points(vertices).expanded(1e-9);
    Ok(RemovalVolume::new(
        bounds,
        vec![top, wall, bevel, begin, finish],
    ))
}
