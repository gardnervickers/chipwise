use super::*;

pub(super) fn available(
    ctx: &PatternCtx<'_>,
    edge: &Edge,
    placement: Placement,
    notes: &mut Vec<SkipNote>,
) -> Result<Vec<Seg2>, PlanError> {
    let intervals = ctx
        .region
        .map_or_else(
            || Ok(vec![0.0..1.0]),
            |region| region.segment_intervals(edge.curve),
        )
        .map_err(|err| error(ctx, None, err.to_string()))?;
    let mut result = Vec::new();
    for interval in intervals {
        let curve = portion(edge.curve, interval.start, interval.end);
        if curve.length() <= 1e-10 {
            continue;
        }
        if ctx.stock.is_none() {
            result.push(curve);
            continue;
        }
        let count = (curve.length() / 0.5).ceil();
        append_stock_ready(ctx, edge, curve, placement, count, &mut result, notes)?;
    }
    Ok(result)
}

fn append_stock_ready(
    ctx: &PatternCtx<'_>,
    edge: &Edge,
    curve: Seg2,
    placement: Placement,
    count: f64,
    result: &mut Vec<Seg2>,
    notes: &mut Vec<SkipNote>,
) -> Result<(), PlanError> {
    if count > 100_000.0 {
        return Err(error(
            ctx,
            None,
            "Chamfer edge exceeds the stock sampling limit.",
        ));
    }
    let count = count as usize;
    let fraction = |i| i as f64 / count as f64;
    let mut kept = None;
    let mut stock_skipped = false;
    for index in 0..count {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let t = fraction(index).midpoint(fraction(index + 1));
        let has_stock = stock_ready(ctx, curve, t, placement)?;
        if has_stock {
            kept.get_or_insert(index);
            stock_skipped = false;
        } else {
            if let Some(start) = kept.take() {
                result.push(portion(curve, fraction(start), fraction(index)));
            }
            if !stock_skipped {
                notes.push(SkipNote {
                    edge: edge.id.clone(),
                    at: lift(
                        ctx,
                        curve.point_at(t),
                        edge.top - edge.modeled.map_or(0.0, |b| b.depth),
                    )?,
                    reason: SkipReason::UnpreparedStock,
                    detail: None,
                });
            }
            stock_skipped = true;
        }
    }
    if let Some(start) = kept {
        result.push(portion(curve, fraction(start), 1.0));
    }
    Ok(())
}

pub(super) fn stock_ready(
    ctx: &PatternCtx<'_>,
    edge: Seg2,
    fraction: f64,
    placement: Placement,
) -> Result<bool, PlanError> {
    let Some(stock) = ctx.stock else {
        return Ok(true);
    };
    let point = edge.point_at(fraction);
    let inward = edge
        .tangent_at(fraction)
        .map_err(|err| error(ctx, None, err.to_string()))?
        .get()
        .perp();
    let occupied = |point, height| {
        let p = lift(ctx, point, height)?;
        stock
            .occupied(p)
            .map(|occupancy| occupancy.inside)
            .map_err(|err| {
                error(
                    ctx,
                    Some(p),
                    format!("Could not query incoming stock. {err}"),
                )
            })
    };
    let tolerance = ctx.tolerance.total().max(0.005);
    // Look just below the cut. Material inside and air outside identify a
    // wall that has already been cleared within the stock resolution.
    let wall_probe = 2.0 * tolerance;
    let wall_height = placement.top - placement.depth - tolerance;
    let wall = point - inward * (placement.wall_draft * (placement.top - wall_height));
    if !occupied(wall + inward * wall_probe, wall_height)?
        || occupied(wall - inward * wall_probe, wall_height)?
    {
        return Ok(false);
    }
    // Sample stock inside the removable strip. At mid-depth a narrow
    // bevel can put this witness closer to the wall than the dexel sampling
    // distance. Move it parallel to the bevel toward the top until the
    // wall is a tolerance away, keeping the upper quarter-depth as a limit.
    let width = placement.width;
    let margin = (tolerance * 0.5).min(width * 0.25);
    let mid_width = width * 0.5 - margin;
    let shift = (tolerance - mid_width).clamp(0.0, width * 0.25);
    let below_top = placement.depth * (0.5 - shift / width);
    let cut_probe = point + inward * (mid_width + shift - placement.wall_draft * below_top);
    occupied(cut_probe, placement.top - below_top)
}

pub(super) fn portion(curve: Seg2, start: f64, end: f64) -> Seg2 {
    let from = if start == 0.0 {
        curve.from()
    } else {
        curve.point_at(start)
    };
    let to = if end == 1.0 {
        curve.to()
    } else {
        curve.point_at(end)
    };
    match curve {
        Seg2::Line { .. } => Seg2::Line { from, to },
        Seg2::Arc { center, ccw, .. } => Seg2::Arc {
            from,
            to,
            center,
            ccw,
        },
    }
}

pub(super) fn chain(
    ctx: &PatternCtx<'_>,
    mut remaining: Vec<(Seg2, Placement)>,
    tolerance: f64,
) -> Result<Vec<(Contour2, Placement)>, PlanError> {
    let matches = |a: Point2, b: Point2| a.distance(b) <= tolerance;
    let mut chains = Vec::new();
    while !remaining.is_empty() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        // Seed with an endpoint that has no predecessor when available. At
        // branches, preserve edge order and leave the other paths independent.
        let i = remaining
            .iter()
            .position(|(curve, at)| {
                !remaining
                    .iter()
                    .any(|(other, there)| at == there && matches(curve.from(), other.to()))
            })
            .unwrap_or(0);
        let (first, placement) = remaining.remove(i);
        let mut segments = vec![first];
        let mut endpoint = first.to();
        while !matches(first.from(), endpoint) {
            let Some(i) = remaining
                .iter()
                .position(|(curve, at)| *at == placement && matches(endpoint, curve.from()))
            else {
                break;
            };
            let (segment, _) = remaining.remove(i);
            endpoint = segment.to();
            segments.push(segment);
        }
        let closed = matches(first.from(), endpoint);
        let contour = Contour2::new(segments, closed, tolerance).map_err(|err| {
            let at = ctx
                .chart
                .lift(first.from(), placement.top)
                .ok()
                .map(|p| p.point);
            error(ctx, at, format!("Cannot chain chamfer edges. {err}"))
        })?;
        chains.push((contour, placement));
    }
    Ok(chains)
}

pub(super) fn start_on_straight(contour: &Contour2, min_length: f64) -> Vec<Seg2> {
    let segments = contour.segments();
    if !contour.is_closed() {
        return segments.to_vec();
    }
    // A deterministic seam away from the adjoining corners gives a tangent
    // lead more clearance. Split only the chosen line, keeping every arc.
    let Some((index, &Seg2::Line { from, to })) = segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| {
            matches!(segment, Seg2::Line { .. }) && segment.length() >= min_length
        })
        .max_by(|(i, a), (j, b)| a.length().total_cmp(&b.length()).then_with(|| j.cmp(i)))
    else {
        return segments.to_vec();
    };
    let midpoint = from.midpoint(to);
    let mut result = Vec::with_capacity(segments.len() + 1);
    result.push(Seg2::Line { from: midpoint, to });
    result.extend_from_slice(&segments[index + 1..]);
    result.extend_from_slice(&segments[..index]);
    result.push(Seg2::Line { from, to: midpoint });
    result
}

pub(super) fn trim_ends(path: &Contour2, reach: f64) -> Vec<Seg2> {
    let limit = path.length() - reach;
    let mut from = 0.0;
    path.segments()
        .iter()
        .filter_map(|&curve| {
            let length = curve.length();
            let to = from + length;
            let lo = from.max(reach);
            let hi = to.min(limit);
            let piece = (hi > lo + 1e-10).then(|| {
                let start = if lo == from {
                    0.0
                } else {
                    (lo - from) / length
                };
                let end = if hi == to { 1.0 } else { (hi - from) / length };
                portion(curve, start, end)
            });
            from = to;
            piece
        })
        .flat_map(|curve| local_spans(curve, path.segments().len() == 1))
        .collect()
}

fn local_spans(curve: Seg2, isolated: bool) -> impl Iterator<Item = Seg2> {
    // Retain the interior of a long line when a portion near its open
    // ends cannot be certified. The pieces remain analytic lines.
    let count = if isolated && matches!(curve, Seg2::Line { .. }) {
        (curve.length() / 12.0).ceil() as usize
    } else {
        1
    };
    (0..count).map(move |i| {
        portion(
            curve,
            i as f64 / count as f64,
            (i + 1) as f64 / count as f64,
        )
    })
}
