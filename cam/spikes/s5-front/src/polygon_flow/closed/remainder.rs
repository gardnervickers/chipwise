//! Bounded contact stretches on the stock remaining after the entry rings.
use super::*;
use crate::tolerance::POSTED_TOLERANCE_MM;

pub(super) fn cut(
    flow: &mut Flow<'_>,
    reach: &Paths64,
    mut cleared: Paths64,
    mut position: Point64,
    step: f64,
    budget: usize,
) -> Result<usize, String> {
    let radius = flow.level.tool_radius;
    let mut stock = intersect_64(&flow.live, reach, FillRule::NonZero);
    // Allow for integer rounding on the sampled wall chord. The planner's
    // normal centre clearance is already included in flow.domain.
    let wall = offset(&flow.domain, -2.0 / GRID, EndType::Polygon);
    let inner_rail = offset(&wall, -radius / 4.0, EndType::Polygon);
    let rails: Paths64 = wall
        .iter()
        .filter_map(|ring| {
            let mut path = ring.clone();
            path.push(path[0]);
            let mut path = sampled(&path);
            path.dedup();
            (path.len() >= 4 && path.first() == path.last()).then_some(path)
        })
        .collect();
    let mut corner_rails = rails.clone();
    let inside = offset(&wall, -SAG, EndType::Polygon);
    for blend in [radius / 32.0, radius / 16.0, radius / 8.0] {
        corner_rails.extend(rounded_ring_paths(&wall, blend));
        corner_rails.extend(rounded_ring_paths(&inside, blend));
    }
    for band in 0..budget {
        let available = offset(&cleared, -radius - WALL_MARGIN, EndType::Polygon);
        let trial = Trial {
            flow,
            available: Region::indexed(&available),
            domain: Region::indexed(&flow.domain),
            live: Region::indexed(&flow.live),
            position,
        };
        let Some((path, on_wall)) = next(
            &trial,
            &cleared,
            &stock,
            &wall,
            &inner_rail,
            &rails,
            &corner_rails,
            step,
        )?
        else {
            return Ok(band);
        };
        if !flow.commit_polyline(path, &[], on_wall, false, 0, 0) {
            return Ok(band);
        }
        let pass = flow.passes.last_mut().unwrap();
        let committed = pass.points.iter().copied().map(scaled).collect();
        let footprint = sweep(&committed, radius);
        stock = difference_64(&stock, &footprint, FillRule::NonZero);
        cleared = union_64(&cleared, &footprint, FillRule::NonZero);
        pass.pocket_shortcut = true;
        position = scaled(*pass.points.last().unwrap());
    }
    Err("pocket reached the remaining-stock band limit".into())
}

fn next(
    trial: &Trial<'_>,
    cleared: &Paths64,
    stock: &Paths64,
    wall: &Paths64,
    inner_rail: &Paths64,
    rails: &Paths64,
    corner_rails: &Paths64,
    step: f64,
) -> Result<Option<(Path64, bool)>, String> {
    let radius = trial.flow.level.tool_radius;
    if area_paths(stock) <= (SAG * GRID).powi(2) {
        return Ok(None);
    }
    let finishing = Region::indexed(&offset(cleared, 1.25 * step - radius, EndType::Polygon));
    let near_wall = |w| Region::indexed(&offset(cleared, w - radius, EndType::Polygon));
    let last_band = rails.iter().all(|rail| {
        rail.windows(2).all(|edge| {
            let point = mix(mm(edge[0]), mm(edge[1]), 0.5);
            finishing.contains(point)
                || edge_contact(&trial.live, &trial.flow.directions, edge, radius).total() == 0
        })
    });
    if last_band
        && let Some(path) = choose(
            trial,
            stock,
            rails,
            step,
            Some(&finishing),
            radius / 8.0,
            false,
        )
    {
        return Ok(Some((path, true)));
    }
    if last_band
        && let Some(path) = choose(trial, stock, rails, step, Some(&finishing), MIN_CHORD, true)
    {
        return Ok(Some((path, true)));
    }

    // A rounded wall turn can be reachable in the order it cuts, even
    // when erosion of the cleared footprint misses the acute vertex.
    // Probe the wall after clearing the broad bands.
    if area_paths(stock) <= 8.0 * step * radius * GRID.powi(2)
        && let Some(path) = choose(trial, stock, corner_rails, step, None, 4.0 * radius, false)
    {
        return Ok(Some((path, true)));
    }

    let mut advance = if !last_band && step >= radius / 4.0 {
        let mut low = 1.25 * step;
        let mut high = 2.0 * step;
        let within = |region: &Region| rails.iter().flatten().all(|&p| region.contains(mm(p)));
        if high > low && within(&near_wall(high)) {
            while high - low > SAG {
                let middle = (high + low) / 2.0;
                if within(&near_wall(middle)) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let half = high / 2.0;
            if half >= radius / 4.0 { half } else { step }
        } else {
            step
        }
    } else {
        step
    };
    while advance >= 2.0 * SAG {
        // This is an inward offset of the previous stock envelope around
        // the cutter, advanced by the band width. The wall clips that front.
        let expanded_stock = offset(stock, radius - advance, EndType::Polygon);
        for domain in [inner_rail, wall] {
            if domain.is_empty() {
                continue;
            }
            let paths: Paths64 = cuttable_contours(expanded_stock.clone(), domain)?
                .into_iter()
                .filter(|p| p.len() >= 2)
                .map(|path| {
                    let mut path = sampled(&path);
                    remove_short_chords(&mut path);
                    path
                })
                .collect();
            if let Some(path) = choose(trial, stock, &paths, advance, None, radius / 8.0, false) {
                return Ok(Some((path, false)));
            }
        }
        advance /= 2.0;
    }

    // A locally reachable wall can remain next to an overloaded corner.
    if let Some(path) = choose(
        trial,
        stock,
        corner_rails,
        step,
        Some(&finishing),
        radius / 8.0,
        false,
    ) {
        return Ok(Some((path, true)));
    }
    let mut advance = step;
    while advance >= 2.0 * SAG {
        let grown = offset(cleared, advance - radius, EndType::Polygon);
        let envelope = intersect_64(&grown, wall, FillRule::NonZero);
        for blend in [0.0, radius / 8.0] {
            let paths: Paths64 = rounded_ring_paths(&envelope, blend).collect();
            if let Some(path) = choose(trial, stock, &paths, advance, None, radius / 8.0, false) {
                return Ok(Some((path, false)));
            }
        }
        advance /= 2.0;
    }

    // The skin can taper beneath the regular contact threshold. Its local
    // continuation still needs measurable removal and the full load proof.
    Ok(choose(trial, stock, rails, step, None, MIN_CHORD, true)
        .or_else(|| choose(trial, stock, corner_rails, step, None, MIN_CHORD, true))
        .map(|path| (path, true)))
}

struct Stretch<'a> {
    ring: &'a Path64,
    path: Path64,
    score: f64,
    gap: f64,
}

pub(super) fn choose(
    trial: &Trial<'_>,
    stock: &Paths64,
    rails: &[Path64],
    advance: f64,
    finishing: Option<&Region>,
    min_length: f64,
    skin: bool,
) -> Option<Path64> {
    let flow = trial.flow;
    let radius = flow.level.tool_radius;
    let aim = flow.level.max_engagement_rad * flow.directions.len() as f64 / (TAU / 2.0);
    let thresholds = if skin {
        (0.0, 0.0)
    } else {
        (0.25 * aim, 0.18 * aim)
    };
    let skin_centres =
        skin.then(|| Region::indexed(&offset(stock, radius + SAG, EndType::Polygon)));
    let mut pieces = Vec::new();
    for rail in rails {
        let counts: Vec<_> = rail
            .windows(2)
            .map(|edge| {
                if finishing
                    .is_some_and(|limit| !edge.iter().all(|&point| limit.contains(mm(point))))
                {
                    return 0;
                }
                let load = edge_contact(&trial.live, &flow.directions, edge, radius).total();
                if let Some(near_skin) = &skin_centres {
                    let middle = mix(mm(edge[0]), mm(edge[1]), 0.5);
                    return load.max(usize::from(near_skin.contains(middle)));
                }
                load
            })
            .collect();
        for path in stretches(rail, &counts, thresholds) {
            let gap = distance(mm(trial.position), mm(path[0]));
            let score = length(&path) / (1.0 + gap / (2.0 * radius));
            pieces.push(Stretch {
                ring: rail,
                path,
                score,
                gap,
            });
        }
    }
    let join_gap = 4.0 * radius;
    pieces.sort_by(|a, b| {
        (b.gap <= join_gap)
            .cmp(&(a.gap <= join_gap))
            .then_with(|| b.score.total_cmp(&a.score))
    });
    if let Some(path) = pieces.iter().find_map(|Stretch { ring, path, .. }| {
        approach(trial, stock, ring, path.clone(), advance, min_length, skin)
    }) {
        return Some(path);
    }
    for Stretch { ring, path, .. } in pieces {
        // If the previous sweep cannot relieve the turn, take a bounded
        // section of the rail before re-deriving the front at the corner.
        let mut parts = trial.pass().split(path);
        parts.sort_by(|a, b| length(b).total_cmp(&length(a)));
        for part in parts {
            if let Some(accepted) = approach(trial, stock, ring, part, advance, min_length, skin) {
                return Some(accepted);
            }
        }
    }
    None
}

fn approach(
    trial: &Trial<'_>,
    stock: &Paths64,
    ring: &Path64,
    path: Path64,
    advance: f64,
    min_length: f64,
    skin: bool,
) -> Option<Path64> {
    let radius = trial.flow.level.tool_radius;
    if length(&path) < min_length {
        return None;
    }
    let mut path = if path.first() == path.last() {
        trial.enter(path, advance)
    } else if ring.first() == ring.last() {
        trial.enter_piece(ring, path, advance)
    } else {
        trial.pass().approach(path)
    }?;
    // Preserve the wall vertices during contact detection. Merge only the
    // chords too short to keep their direction at posted precision, then
    // recertify the resulting geometry before it can update stock.
    remove_chords_below(&mut path, 4.0 * POSTED_TOLERANCE_MM);
    let tolerance = if ring.first() == ring.last() {
        MIN_CHORD / 20.0
    } else {
        SAG
    };
    let compact = ramer_douglas_peucker(&path, tolerance * GRID);
    let minimum = if skin { 2.0 * SAG * SAG } else { radius * SAG };
    [compact, path].into_iter().find(|p| {
        certified(trial, p)
            && area_paths(&intersect_64(stock, &sweep(p, radius), FillRule::NonZero))
                > minimum * GRID.powi(2)
    })
}

/// Break at the least engaged station so a stretch crossing the artificial
/// seam stays in one piece. Use a lower threshold to keep an existing cut.
fn stretches(path: &Path64, counts: &[usize], (on, off): (f64, f64)) -> Paths64 {
    let seam = if path.first() == path.last() {
        counts
            .iter()
            .position(|&count| count as f64 <= off)
            .unwrap_or(0)
    } else {
        0
    };
    let n = counts.len();
    let mut result = Vec::new();
    let mut active = Vec::new();
    for i in (seam..seam + n).map(|i| i % n) {
        let threshold = if active.is_empty() { on } else { off };
        if counts[i] as f64 > threshold {
            if active.is_empty() {
                active.push(path[i]);
            }
            active.push(path[i + 1]);
        } else if !active.is_empty() {
            result.push(std::mem::take(&mut active));
        }
    }
    if !active.is_empty() {
        result.push(active);
    }
    result
}

pub(super) fn certified(trial: &Trial<'_>, path: &Path64) -> bool {
    if path.len() < 2 || path.windows(2).any(|edge| edge[0] == edge[1]) {
        return false;
    }
    let clipped = clip_open(path, &trial.flow.domain);
    if !clipped
        .is_ok_and(|paths| paths.iter().map(length).sum::<f64>() + 4.0 / GRID >= length(path))
    {
        return false;
    }
    let path = sampled(path);
    let chords: Vec<_> = path
        .windows(2)
        .map(|edge| [mm(edge[0]), mm(edge[1])])
        .collect();
    let flow = trial.flow;
    let radius = flow.level.tool_radius;
    let limit = trial.pass().limit;
    for (i, &[a, b]) in chords.iter().enumerate() {
        let heading = direction(a, b);
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let station = mix(a, b, t);
            for r in [radius, radius + 2.0 * SAG] {
                let visible = contact(&trial.live, &flow.directions, station, heading, r);
                if visible.left == 0 && visible.total() <= limit {
                    continue;
                }
                let prior: Vec<_> = chords[..i]
                    .iter()
                    .filter(|&&[u, v]| near_segment(station, u, v) <= 2.0 * radius)
                    .collect();
                let mut load = Contact::default();
                let normal = [-heading[1], heading[0]];
                for &[x, y] in &flow.directions {
                    let point = [
                        station[0] + r * (x * heading[0] + y * normal[0]),
                        station[1] + r * (x * heading[1] + y * normal[1]),
                    ];
                    if trial.live.contains(point)
                        && prior
                            .iter()
                            .all(|&&[u, v]| near_segment(point, u, v) > radius - 2.0 * SAG)
                    {
                        if y < 0.0 {
                            load.right += 1;
                        } else {
                            load.left += 1;
                        }
                    }
                }
                if load.total() > limit || (load.left > 0 && load.right <= load.left) {
                    return false;
                }
            }
        }
    }
    true
}
