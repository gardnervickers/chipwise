use super::pocket::{PocketPass, length};
use super::*;

pub(super) mod morph;
mod remainder;

/// Grow from the helix, then finish from the stock left by the completed sweeps.
pub(super) fn plan(
    flow: &mut Flow<'_>,
    reach: &Paths64,
    step: f64,
    morph: PocketMorph,
    entries: &mut Vec<HelixEntry>,
    gaps: &mut Vec<Gap>,
) -> Result<usize, String> {
    let radius = flow.level.tool_radius;
    let narrow = is_slot(&flow.domain, radius, step);
    let Some(entry) = pocket::helix(&flow.domain, radius, flow.passes.len()) else {
        gaps.push(Gap::no_helix(&flow.domain));
        if narrow {
            record_slot(flow, reach, gaps);
        }
        return Ok(0);
    };
    let orbit: Path64 = entry.orbit.iter().copied().map(scaled).collect();
    let footprint = sweep(&orbit, radius);
    flow.live = difference_64(&flow.live, &footprint, FillRule::NonZero);
    let bands = if narrow {
        let cuts = slot_sides(flow, &footprint, orbit[0]);
        record_slot(flow, reach, gaps);
        cuts
    } else {
        let bands = grow_rings(flow, reach, footprint, orbit[0], step, morph)?;
        let rest = intersect_64(&flow.live, reach, FillRule::NonZero);
        if area_paths(&rest) > radius * SAG * GRID.powi(2) {
            gaps.push(Gap::uncut_pocket(&rest));
        }
        bands
    };
    entries.push(entry);
    Ok(bands)
}

fn is_slot(domain: &Paths64, radius: f64, step: f64) -> bool {
    if !offset(domain, -step, EndType::Polygon).is_empty() {
        return false;
    }
    let (a, b) = long_axis(&domain[0]);
    distance(mm(a), mm(b)) > radius
}

fn record_slot(flow: &Flow<'_>, reach: &Paths64, gaps: &mut Vec<Gap>) {
    let rest = intersect_64(&flow.live, reach, FillRule::NonZero);
    if area_paths(&rest) > flow.level.tool_radius * SAG * GRID.powi(2) {
        gaps.push(Gap::new(AdaptiveGapReason::EngagementLimitedSlot, &rest));
    }
}

/// The opposite extremes of the rail separate the two climb sides. Each
/// side must be reachable from the floor lap or the first side's footprint.
fn slot_sides(flow: &mut Flow<'_>, footprint: &Paths64, mut position: Point64) -> usize {
    let mut sides = flow.domain[0].clone();
    let (a, b) = long_axis(&sides);
    let start = sides.iter().position(|&p| p == a).unwrap();
    sides.rotate_left(start);
    let split = sides.iter().position(|&p| p == b).unwrap();
    sides.push(a);
    let mut cleared = footprint.clone();
    let mut count = 0;
    // The nearer climb start gets first use of the floor lap.
    let mut rails = [sides[..=split].to_vec(), sides[split..].to_vec()];
    rails.sort_by(|a, b| {
        distance(mm(a[0]), mm(position)).total_cmp(&distance(mm(b[0]), mm(position)))
    });
    for rail in rails {
        let trial = trial(flow, &cleared, position);
        let mut rail = sampled(&rail);
        remove_short_chords(&mut rail);
        let Some(cut) = (!rail.is_empty() && trial.fits(&rail))
            .then(|| trial.pass().approach(rail))
            .flatten()
        else {
            continue;
        };
        count += usize::from(commit(flow, cut, &mut cleared, &mut position));
    }
    count
}

fn long_axis(path: &Path64) -> (Point64, Point64) {
    let mut best = (path[0], path[0]);
    let mut span = 0.0;
    for (index, &a) in path.iter().enumerate() {
        for &b in &path[index + 1..] {
            let candidate = distance(mm(a), mm(b));
            if candidate > span {
                best = (a, b);
                span = candidate;
            }
        }
    }
    best
}

fn grow_rings(
    flow: &mut Flow<'_>,
    reach: &Paths64,
    mut cleared: Paths64,
    mut position: Point64,
    step: f64,
    morph: PocketMorph,
) -> Result<usize, String> {
    let min_advance = (step / 16.0).max(4.0 * SAG);
    let keep_rings = convex_pocket(&flow.domain);
    let mut morph = morph;
    let blend_start =
        (morph == PocketMorph::Blend).then(|| offset(&flow.domain, -3.0 * step, EndType::Polygon));
    let mut band = 0;
    while band < 256 {
        let next = offset(&cleared, step - flow.level.tool_radius, EndType::Polygon);
        let touches_wall =
            (morph != PocketMorph::H2 || !keep_rings) && outside(&next, &flow.domain);
        let start_morph = match morph {
            PocketMorph::H2 => false,
            PocketMorph::Blend => {
                (band > 0 || touches_wall) && outside(&next, blend_start.as_ref().unwrap())
            }
            PocketMorph::Harmonic => touches_wall,
        };
        // An initial ring shorter than 3D cannot supply the sustained pass
        // the guide is meant to create. Keep the existing small-pocket route.
        if start_morph && morph::long_enough(&next, flow.level.tool_radius) {
            let before = band;
            if morph == PocketMorph::Harmonic {
                band += approach_wall(flow, &mut cleared, &mut position, step, min_advance);
            }
            band += morph::cut(flow, &mut cleared, &mut position, step, morph, 256 - band);
            if morph::last_bands(flow, &cleared, step) {
                return Ok(band + remainder::cut(flow, reach, cleared, position, step, 256 - band)?);
            }
            // A stalled guide in a convex pocket can still leave connected
            // clipped rings. Give them the same chance as the h2 planner.
            if touches_wall || band > before {
                morph = PocketMorph::H2;
            }
            if band > before {
                continue;
            }
        }
        if !keep_rings && touches_wall {
            return Ok(band + remainder::cut(flow, reach, cleared, position, step, 256 - band)?);
        }
        let mut advance = step;
        let mut complete = Vec::new();
        let mut partial = Vec::new();
        while advance >= min_advance {
            let (full, split) = offer(flow, &cleared, position, advance);
            if !full.is_empty() {
                complete = full;
                break;
            }
            if split.iter().map(length).sum::<f64>() > partial.iter().map(length).sum::<f64>() {
                partial = split;
            }
            advance /= 2.0;
        }
        let mut paths = if complete.is_empty() {
            partial
        } else {
            complete
        };
        paths.sort_by(|a, b| {
            distance(mm(a[0]), mm(position)).total_cmp(&distance(mm(b[0]), mm(position)))
        });
        let mut advanced = false;
        for path in paths {
            if commit(flow, path, &mut cleared, &mut position) {
                flow.passes.last_mut().unwrap().pocket_shortcut = keep_rings;
                advanced = true;
            }
        }
        if !advanced {
            return Ok(band + remainder::cut(flow, reach, cleared, position, step, 256 - band)?);
        }
        band += 1;
    }
    Err("pocket reached the band limit".into())
}

fn outside(front: &Paths64, boundary: &Paths64) -> bool {
    area_paths(&difference_64(front, boundary, FillRule::NonZero)) > (SAG * GRID).powi(2)
}

/// Advance the last circular front to the wall before fixing the field's
/// cleared boundary. A sub-resolution touch keeps the last certified front.
fn approach_wall(
    flow: &mut Flow<'_>,
    cleared: &mut Paths64,
    position: &mut Point64,
    step: f64,
    minimum: f64,
) -> usize {
    let radius = flow.level.tool_radius;
    let (mut low, mut high) = (0.0, step);
    while high - low > SAG {
        let middle = (low + high) / 2.0;
        let front = offset(cleared, middle - radius, EndType::Polygon);
        if outside(&front, &flow.domain) {
            high = middle;
        } else {
            low = middle;
        }
    }
    if low < minimum {
        return 0;
    }
    let (full, _) = offer(flow, cleared, *position, low);
    for path in full {
        if commit(flow, path, cleared, position) {
            flow.passes.last_mut().unwrap().pocket_shortcut = true;
            return 1;
        }
    }
    0
}

/// An uninterrupted convex pocket can keep advancing a climb ring after
/// one side reaches the wall. Let the ordinary ring certificate try that
/// contour before breaking the opposing stock bands into short stretches.
fn convex_pocket(domain: &Paths64) -> bool {
    let [ring] = domain.as_slice() else {
        return false;
    };
    let ring = simplify_path(ring, SAG * GRID, true);
    if ring.len() < 3 || area(&ring) <= 0.0 {
        return false;
    }
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .zip(ring.iter().cycle().skip(2))
        .all(|((&a, &b), &c)| clipper2_rust::cross_product_sign(a, b, c) >= 0)
}

fn offer(
    flow: &Flow<'_>,
    cleared: &Paths64,
    position: Point64,
    advance: f64,
) -> (Paths64, Paths64) {
    let radius = flow.level.tool_radius;
    let trial = trial(flow, cleared, position);
    let front = offset(cleared, advance - radius, EndType::Polygon);
    let envelope = intersect_64(&front, &flow.domain, FillRule::NonZero);
    let mut complete = Vec::new();
    let mut split = Vec::new();
    for blend in [0.0, radius / 4.0, radius / 2.0, 0.75 * radius] {
        for path in rounded_ring_paths(&envelope, blend) {
            if !trial.active(&path) {
                continue;
            }
            if trial.fits(&path) {
                if let Some(cut) = trial
                    .trim_air(&path, advance)
                    .or_else(|| trial.enter(path, advance))
                {
                    complete.push(cut);
                }
            } else if blend == 0.0 {
                let minimum = (length(&path) * 0.33).min(6.0 * radius).max(2.0 * radius);
                for piece in trial.pass().split(path.clone()) {
                    if length(&piece) >= minimum
                        && trial.active(&piece)
                        && trial.fits(&piece)
                        && let Some(cut) = trial.enter_piece(&path, piece, advance)
                    {
                        split.push(cut);
                    }
                }
            }
        }
        if !complete.is_empty() {
            break;
        }
    }
    (complete, split)
}

fn rounded_ring_paths(envelope: &Paths64, blend: f64) -> impl Iterator<Item = Path64> {
    let rounded = if blend == 0.0 {
        envelope.clone()
    } else {
        offset(
            &offset(envelope, -blend, EndType::Polygon),
            blend,
            EndType::Polygon,
        )
    };
    rounded.into_iter().filter_map(|ring| {
        let mut path = simplify_path(&ring, SAG * GRID / 2.0, true);
        if path.len() < 3 {
            return None;
        }
        path.push(path[0]);
        let mut path = sampled(&path);
        remove_short_chords(&mut path);
        (path.len() >= 4 && path.first() == path.last()).then_some(path)
    })
}

struct Trial<'a> {
    flow: &'a Flow<'a>,
    available: Region,
    domain: Region,
    live: Region,
    position: Point64,
}

fn trial<'a>(flow: &'a Flow<'a>, cleared: &Paths64, position: Point64) -> Trial<'a> {
    let free_centres = offset(
        cleared,
        -flow.level.tool_radius - WALL_MARGIN,
        EndType::Polygon,
    );
    Trial {
        flow,
        available: Region::indexed(&free_centres),
        domain: Region::indexed(&flow.domain),
        live: Region::indexed(&flow.live),
        position,
    }
}

impl Trial<'_> {
    fn pass(&self) -> PocketPass<'_, '_> {
        PocketPass {
            flow: self.flow,
            available: &self.available,
            domain: &self.domain,
            live: &self.live,
            limit: (1.22 * self.flow.level.max_engagement_rad * self.flow.directions.len() as f64
                / (TAU / 2.0))
                .floor() as usize,
            position: self.position,
        }
    }

    /// Follow the preceding stations of the same offset while approaching
    /// it from the cleared side. The setback tapers to zero at the seam.
    fn entry_lead(&self, ring: &[Point64], seam: usize, advance: f64) -> Option<Path64> {
        let radius = self.flow.level.tool_radius;
        for (setback, span) in [
            (advance + 6.0 * SAG, radius),
            (advance + 6.0 * SAG, 1.5 * radius),
            (advance + 6.0 * SAG, 2.0 * radius),
            (1.5 * advance + 6.0 * SAG, 2.0 * radius),
        ] {
            let mut lead = vec![ring[seam]];
            let mut travelled = 0.0;
            for offset in 1..ring.len() {
                let i = (seam + ring.len() - offset) % ring.len();
                let p = mm(ring[i]);
                let next = mm(ring[(i + 1) % ring.len()]);
                travelled += distance(p, next);
                let fraction = (travelled / span).min(1.0);
                let easing = fraction * fraction * (3.0 - 2.0 * fraction);
                let previous = mm(ring[(i + ring.len() - 1) % ring.len()]);
                let q = shifted(p, direction(previous, next), setback * easing);
                lead.push(scaled(q));
                if self.available.contains(q) {
                    lead.reverse();
                    if lead.iter().all(|&p| self.domain.contains(mm(p))) && self.fits(&lead) {
                        return Some(lead);
                    }
                    break;
                }
                if travelled >= span {
                    break;
                }
            }
        }
        None
    }

    fn enter(&self, path: Path64, advance: f64) -> Option<Path64> {
        let ring = &path[..path.len() - 1];
        let mut seams: Vec<_> = (0..ring.len()).collect();
        seams.sort_by(|&a, &b| {
            distance(mm(self.position), mm(ring[a]))
                .total_cmp(&distance(mm(self.position), mm(ring[b])))
        });
        for seam in seams.into_iter().step_by(2) {
            if let Some(mut lead) = self.entry_lead(ring, seam, advance) {
                lead.extend(ring.iter().copied().cycle().skip(seam + 1).take(ring.len()));
                return Some(lead);
            }
        }
        self.pass().approach(path)
    }

    /// Remove an idle return along a finished wall when this leaves one
    /// sustained cut. The skipped cutter sweep must already be in air.
    fn trim_air(&self, full: &Path64, advance: f64) -> Option<Path64> {
        let radius = self.flow.level.tool_radius;
        let ring = &full[..full.len() - 1];
        let perimeter = length(full);
        let skip_limit = perimeter - 6.0 * radius;
        if skip_limit <= radius {
            return None;
        }
        let in_air: Vec<_> = full
            .windows(2)
            .map(|edge| edge_contact(&self.live, &self.flow.directions, edge, radius).total() == 0)
            .collect();
        let start = in_air.iter().position(|&clear| !clear)?;
        let mut removed = 0.0;
        let mut first = start;
        let mut best = (0.0, 0, 0);
        for i in start..start + ring.len() {
            let j = i % ring.len();
            if !in_air[j] {
                removed = 0.0;
                first = i + 1;
                continue;
            }
            removed += distance(mm(ring[j]), mm(ring[(j + 1) % ring.len()]));
            while removed > skip_limit && first <= i {
                removed -= distance(
                    mm(ring[first % ring.len()]),
                    mm(ring[(first + 1) % ring.len()]),
                );
                first += 1;
            }
            if removed > best.0 {
                best = (removed, first, i + 1);
            }
        }
        let (removed, before, after) = best;
        if removed < radius {
            return None;
        }
        let piece = ring
            .iter()
            .copied()
            .cycle()
            .skip(after % ring.len())
            .take(ring.len() - (after - before) + 1)
            .collect();
        let cut = self.enter_piece(full, piece, advance)?;
        let replaced = difference_64(
            &sweep(full, radius),
            &sweep(&cut, radius),
            FillRule::NonZero,
        );
        let skipped_stock = intersect_64(&self.flow.live, &replaced, FillRule::NonZero);
        (area_paths(&skipped_stock) <= (SAG * GRID).powi(2)).then_some(cut)
    }

    fn enter_piece(&self, full: &Path64, piece: Path64, advance: f64) -> Option<Path64> {
        let ring = &full[..full.len() - 1];
        let seam = ring.iter().position(|&point| point == piece[0])?;
        if let Some(mut lead) = self.entry_lead(ring, seam, advance) {
            lead.extend(piece.into_iter().skip(1));
            return Some(lead);
        }
        self.pass().approach(piece)
    }

    fn fits(&self, path: &Path64) -> bool {
        let radius = self.flow.level.tool_radius;
        let pass = self.pass();
        path.len() >= 2
            && path.windows(2).all(|edge| {
                pass.edge_bounded(edge)
                    && turn_contacts(&self.live, &self.flow.directions, edge, radius)
                        .all(|c| c.left == 0 || c.right > c.left)
            })
    }

    fn active(&self, path: &Path64) -> bool {
        path.windows(2)
            .filter(|edge| {
                edge_contact(
                    &self.live,
                    &self.flow.directions,
                    edge,
                    self.flow.level.tool_radius,
                )
                .total()
                    > CONTACT_ON
            })
            .map(|edge| distance(mm(edge[0]), mm(edge[1])))
            .sum::<f64>()
            >= self.flow.level.stepover
    }
}

fn commit(
    flow: &mut Flow<'_>,
    path: Path64,
    cleared: &mut Paths64,
    position: &mut Point64,
) -> bool {
    // Earlier components of a split ring may change which side of this
    // component still has stock.
    if !trial(flow, cleared, *position).fits(&sampled(&path))
        || !flow.commit_pass(path, false, false)
    {
        return false;
    }
    let pass = flow.passes.last().unwrap();
    let path = pass.points.iter().copied().map(scaled).collect::<Path64>();
    *position = *path.last().unwrap();
    *cleared = union_64(
        cleared,
        &sweep(&path, flow.level.tool_radius),
        FillRule::NonZero,
    );
    true
}
