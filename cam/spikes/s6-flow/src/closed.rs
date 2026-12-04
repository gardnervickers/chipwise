use super::pocket::{PocketPass, length};
use super::*;

/// Grow each connected pocket from the floor lap. The clipped contour stays
/// intact through short air intervals and through contact with the final wall.
pub(super) fn plan(
    flow: &mut Flow<'_>,
    reach: &Paths64,
    step: f64,
    slot_span: Option<SlotStep>,
    entries: &mut Vec<Helix>,
    gaps: &mut Vec<Gap>,
) -> Result<usize, String> {
    let radius = flow.level.tool_radius;
    let narrow = is_slot(&flow.domain, radius, step);
    let entry = pocket::helix(&flow.domain, radius, flow.passes.len()).or_else(|| {
        (narrow && slot_span.is_some())
            .then(|| pocket::slot_helix(&flow.domain, radius, flow.passes.len()))
            .flatten()
    });
    let Some(entry) = entry else {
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
        let before = slot_span.map(|_| flow.live.clone());
        let pass_index = flow.passes.len();
        let cuts = slot_sides(flow, &footprint, orbit[0]);
        if let (Some(span), Some(live)) = (slot_span, before) {
            let rest = intersect_64(&flow.live, reach, FillRule::NonZero);
            if area_paths(&rest) > radius * SAG * GRID.powi(2) {
                let after_sides = std::mem::replace(&mut flow.live, live);
                let sides = flow.passes.split_off(pass_index);
                if let Some(cuts) = slot::cut(flow, &entry, step, span, entries) {
                    record_slot(flow, reach, gaps);
                    return Ok(cuts);
                }
                flow.live = after_sides;
                flow.passes.extend(sides);
            }
        }
        record_slot(flow, reach, gaps);
        cuts
    } else {
        let bands = grow_rings(flow, footprint, orbit[0], step)?;
        let rest = intersect_64(&flow.live, reach, FillRule::NonZero);
        if area_paths(&rest) > radius * SAG * GRID.powi(2) {
            gaps.push(Gap::uncut_pocket(&rest));
        }
        bands
    };
    entries.push(entry);
    Ok(bands)
}

pub(super) fn is_slot(domain: &Paths64, radius: f64, step: f64) -> bool {
    if !offset(domain, -step, EndType::Polygon).is_empty() {
        return false;
    }
    let (a, b) = long_axis(&domain[0]);
    distance(mm(a), mm(b)) > radius
}

fn record_slot(flow: &Flow<'_>, reach: &Paths64, gaps: &mut Vec<Gap>) {
    let rest = intersect_64(&flow.live, reach, FillRule::NonZero);
    if area_paths(&rest) > flow.level.tool_radius * SAG * GRID.powi(2) {
        gaps.push(Gap::new("engagement_limited_slot", &rest));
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
    mut cleared: Paths64,
    mut position: Point64,
    step: f64,
) -> Result<usize, String> {
    let min_advance = (step / 16.0).max(4.0 * SAG);
    for band in 0..256 {
        let upper_angle = (1.12 * flow.level.max_engagement_rad).min(TAU / 2.0);
        let mut advance = flow.level.tool_radius * (1.0 - upper_angle.cos());
        let mut paths = Vec::new();
        while advance >= min_advance {
            let (full, split) = offer(flow, &cleared, position, advance);
            paths = if band_yield(flow, &split) > band_yield(flow, &full) {
                split
            } else {
                full
            };
            if !paths.is_empty() {
                break;
            }
            advance *= 0.75;
        }
        paths.sort_by(|a, b| {
            distance(mm(a[0]), mm(position)).total_cmp(&distance(mm(b[0]), mm(position)))
        });
        let mut advanced = false;
        for path in paths {
            advanced |= commit(flow, path, &mut cleared, &mut position);
        }
        if !advanced {
            let remaining = finish_pinches(flow, cleared, position, step, 256 - band)?;
            return Ok(band + remaining);
        }
    }
    Err("pocket reached the band limit".into())
}

fn band_yield(flow: &Flow<'_>, cuts: &[Path64]) -> f64 {
    let radius = flow.level.tool_radius;
    let removed: f64 = cuts
        .iter()
        .map(|cut| {
            area_paths(&intersect_64(
                &sweep(cut, radius),
                &flow.live,
                FillRule::NonZero,
            ))
        })
        .sum();
    let travel = cuts
        .iter()
        .map(|cut| length(cut) + 2.0 * radius)
        .sum::<f64>();
    removed / (travel.max(radius) * GRID.powi(2))
}

/// Try finer rounded offsets where the ordinary band cannot turn within
/// the engagement limit. Keep each accepted contour as one pass.
fn finish_pinches(
    flow: &mut Flow<'_>,
    mut cleared: Paths64,
    mut position: Point64,
    step: f64,
    bands_left: usize,
) -> Result<usize, String> {
    let radius = flow.level.tool_radius;
    for band in 0..bands_left {
        let trial = trial(flow, &cleared, position);
        let mut advance = step;
        let mut accepted = None;
        while advance >= 4.0 * SAG && accepted.is_none() {
            let front = offset(&cleared, advance - radius, EndType::Polygon);
            let envelope = intersect_64(&front, &flow.domain, FillRule::NonZero);
            accepted = [0.0, radius / 32.0, radius / 16.0, radius / 8.0]
                .into_iter()
                .flat_map(|blend| rounded_ring_paths(&envelope, blend))
                .filter(|path| trial.active(path) && trial.fits(path))
                .find_map(|path| {
                    let swept = sweep(&path, radius);
                    let removed = intersect_64(&flow.live, &swept, FillRule::NonZero);
                    if area_paths(&removed) < radius * SAG * GRID.powi(2) {
                        return None;
                    }
                    trial
                        .trim_air(&path, advance)
                        .or_else(|| trial.enter(path, advance))
                });
            advance /= 2.0;
        }
        let Some(path) = accepted else {
            return Ok(band);
        };
        if !commit(flow, path, &mut cleared, &mut position) {
            return Ok(band);
        }
    }
    Err("pocket reached the band limit".into())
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
                for stretch in active_stretches(&path, &trial.live, &flow.directions, radius) {
                    for piece in trial.pass().split(stretch) {
                        if length(&piece) >= radius
                            && trial.active(&piece)
                            && trial.fits(&piece)
                            && let Some(cut) = trial.enter_piece(&path, piece, advance)
                        {
                            split.push(cut);
                        }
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
        Some(path)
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
        available: Region::new(&free_centres),
        domain: Region::new(&flow.domain),
        live: Region::new(&flow.live),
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
        for &seam in seams.iter().take(16) {
            if let Some(mut lead) = self.continue_at(ring[seam], ring[(seam + 1) % ring.len()]) {
                lead.extend(ring.iter().copied().cycle().skip(seam + 1).take(ring.len()));
                return Some(lead);
            }
        }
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
        let skip_limit = perimeter - MIN_CHORD;
        if skip_limit <= radius {
            return None;
        }
        let in_air: Vec<_> = full
            .windows(2)
            .map(|edge| {
                edge_contact(&self.live, &self.flow.directions, edge, radius).total() <= CONTACT_ON
            })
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
        (area_paths(&skipped_stock) <= SAG * removed * GRID.powi(2)).then_some(cut)
    }

    fn enter_piece(&self, full: &Path64, piece: Path64, advance: f64) -> Option<Path64> {
        if let Some(mut lead) = self.continue_at(piece[0], piece[1]) {
            lead.extend(piece.into_iter().skip(1));
            return Some(lead);
        }
        let ring = &full[..full.len() - 1];
        let seam = ring.iter().position(|&point| point == piece[0])?;
        if let Some(mut lead) = self.entry_lead(ring, seam, advance) {
            lead.extend(piece.into_iter().skip(1));
            return Some(lead);
        }
        self.pass().approach(piece)
    }

    fn continue_at(&self, seam: Point64, next: Point64) -> Option<Path64> {
        let last = &self.flow.passes.last()?.points;
        let [.., prior, start] = last.as_slice() else {
            return None;
        };
        if scaled(*start) != self.position {
            return None;
        }
        let end = mm(seam);
        let distance = distance(*start, end);
        if distance < MIN_CHORD || distance > 2.0 * self.flow.level.tool_radius {
            return None;
        }
        let entrance = direction(*prior, *start);
        let exit = direction(end, mm(next));
        let heading = direction(*start, end);
        if dot(entrance, heading) <= 0.0 || dot(exit, heading) <= 0.0 {
            return None;
        }
        let span = distance / 3.0;
        let control_a = std::array::from_fn(|i| start[i] + span * entrance[i]);
        let control_b = std::array::from_fn(|i| end[i] - span * exit[i]);
        let samples = (distance / (SAMPLE / 2.0)).ceil().max(2.0) as usize;
        let path: Path64 = (0..=samples)
            .map(|index| {
                let t = index as f64 / samples as f64;
                let a = mix(*start, control_a, t);
                let b = mix(control_a, control_b, t);
                let c = mix(control_b, end, t);
                scaled(mix(mix(a, b, t), mix(b, c, t), t))
            })
            .collect();
        (path.iter().all(|&point| self.domain.contains(mm(point))) && self.fits(&path))
            .then_some(path)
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
    mut path: Path64,
    cleared: &mut Paths64,
    position: &mut Point64,
) -> bool {
    path = correct_spacing(flow, &path, cleared, *position);
    finish_at_stock(flow, &mut path);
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

/// A ring may cross the sweep of its own lead or an earlier flank. Compare
/// the chronological sweep of its prefix before retaining an idle return.
fn finish_at_stock(flow: &Flow<'_>, path: &mut Path64) {
    let radius = flow.level.tool_radius;
    let n = path.len();
    if n < 3 || length(path) < radius {
        return;
    }
    let removal = |end| {
        let swept = sweep(&path[..end].to_vec(), radius);
        area_paths(&intersect_64(&swept, &flow.live, FillRule::NonZero))
    };
    let goal = removal(n) - (SAG * GRID).powi(2);
    let (mut low, mut high) = (2, n);
    while low < high {
        let end = (low + high) / 2;
        if removal(end) >= goal {
            high = end;
        } else {
            low = end + 1;
        }
    }
    if length(&path[low - 1..].to_vec()) >= radius / 2.0 {
        path.truncate(low);
    }
}

/// Advance the underloaded flank of a selected band while holding its lead
/// and departure fixed. The adjusted band must still fit the same guard.
fn correct_spacing(
    flow: &Flow<'_>,
    source: &Path64,
    cleared: &Paths64,
    position: Point64,
) -> Path64 {
    let radius = flow.level.tool_radius;
    if length(source) < 2.0 * radius || source.len() < 4 {
        return source.clone();
    }
    let trial = trial(flow, cleared, position);
    let path = sampled(source);
    let aim = flow.level.max_engagement_rad;
    let target = (0.98 * aim * ANGLE_SAMPLES as f64 / std::f64::consts::PI) as usize;
    let step = flow.level.stepover.min(radius * (1.0 - aim.cos()));
    let mut correction = vec![0.0_f64; path.len()];
    for i in 1..path.len() - 1 {
        let p = mm(path[i]);
        let tangent = direction(mm(path[i - 1]), mm(path[i + 1]));
        let initial = contact(&trial.live, &flow.directions, p, tangent, radius);
        if initial.total() <= CONTACT_ON
            || initial.total() >= target
            || initial.left > initial.right
        {
            continue;
        }
        for increment in 1..=5 {
            let amount = step * increment as f64 / 12.0;
            let q = shifted(p, tangent, -amount);
            if !trial.domain.contains(q) {
                break;
            }
            let load = contact(&trial.live, &flow.directions, q, tangent, radius);
            if load.total() > target || load.left > load.right {
                break;
            }
            correction[i] = amount;
        }
    }
    for _ in 0..3 {
        correction = std::iter::once(0.0)
            .chain(
                correction
                    .windows(3)
                    .map(|a| (a[0] + 2.0 * a[1] + a[2]) / 4.0),
            )
            .chain([0.0])
            .collect();
    }
    for scale in [1.0, 0.5] {
        let mut adjusted = path.clone();
        for i in 1..path.len() - 1 {
            if correction[i] < SAG {
                continue;
            }
            let tangent = direction(mm(path[i - 1]), mm(path[i + 1]));
            let point = shifted(mm(path[i]), tangent, -scale * correction[i]);
            if trial.domain.contains(point) {
                adjusted[i] = scaled(point);
            }
        }
        if trial.fits(&adjusted)
            && band_yield(flow, std::slice::from_ref(&adjusted))
                > band_yield(flow, std::slice::from_ref(source))
        {
            return adjusted;
        }
    }
    source.clone()
}
