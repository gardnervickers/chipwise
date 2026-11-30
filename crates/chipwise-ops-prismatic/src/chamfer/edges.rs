use super::*;

pub(super) fn available(
    ctx: &PatternCtx<'_>,
    edge: &Edge,
    placement: Placement,
    tolerance: f64,
    notes: &mut Vec<SkipNote>,
) -> Result<Vec<Seg2>, PlanError> {
    if ctx.stock.is_none() && ctx.region.is_none() {
        return Ok(vec![edge.curve]);
    }
    let count = (edge.curve.length() / 0.5).ceil();
    if count > 100_000.0 {
        return Err(error(
            ctx,
            None,
            "Chamfer edge exceeds the stock sampling limit.",
        ));
    }
    let count = count as usize;
    let fraction = |i| i as f64 / count as f64;
    let mut result = Vec::new();
    let mut kept = None;
    let mut stock_skipped = false;
    for index in 0..count {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let t = fraction(index).midpoint(fraction(index + 1));
        let point = edge.curve.point_at(t);
        let selected = ctx
            .region
            .is_none_or(|region| region.contains(point, tolerance) != Containment::Outside);
        let has_stock = if selected {
            stock_ready(ctx, edge.curve, t, placement)?
        } else {
            false
        };
        if has_stock {
            kept.get_or_insert(index);
            stock_skipped = false;
        } else {
            if let Some(start) = kept.take() {
                result.push(portion(edge.curve, fraction(start), fraction(index)));
            }
            if selected && !stock_skipped {
                notes.push(note(ctx, edge, t, SkipReason::UnpreparedStock)?);
            }
            stock_skipped = selected;
        }
    }
    if let Some(start) = kept {
        result.push(portion(edge.curve, fraction(start), 1.0));
    }
    Ok(result)
}

fn stock_ready(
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
    if !occupied(point + inward * wall_probe, wall_height)?
        || occupied(point - inward * wall_probe, wall_height)?
    {
        return Ok(false);
    }
    // At mid-depth the final bevel is half a width in from the wall.
    // A probe further out is in the strip this operation is meant to cut.
    let cut_depth = placement.top - placement.depth * 0.5;
    let near_bevel = (placement.width * 0.5 - tolerance * 0.5).max(placement.width * 0.25);
    let cut_probe = point + inward * near_bevel;
    occupied(cut_probe, cut_depth)
}

fn portion(curve: Seg2, start: f64, end: f64) -> Seg2 {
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
