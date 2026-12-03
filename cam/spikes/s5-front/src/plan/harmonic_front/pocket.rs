//! Follow the engaged lobes of the potential contours from an entry to the wall.

use super::leftovers::MIN_REMOVAL_MM2;
use super::{
    Block, Contour, Core, EPS, FrontHistory, FrontTrim, GAP_FLOOR_SHARE, Join, Planner, Point,
    Progress, RegionGrid, Stage, WALL_MARGIN, WallRegion, Work, add, align_at_seam, distance, dot,
    left, lerp, prepare, scale, sub, tangent_runup, unit,
};
use crate::plan::{contour::signed_curvature, pocket::ray_hit};

const MAX_LEVELS: usize = 32;
const LEVEL_ATTEMPTS: usize = 3;

#[derive(Default)]
struct CutResult {
    accepted: usize,
    trimmed_mm: f64,
    blocked: Option<Block>,
    lap: Option<Vec<Point>>,
    handoff: bool,
}

impl Planner<'_> {
    pub(super) fn follow_harmonic_pocket(
        &mut self,
        index: usize,
        entry: Core,
        at: Point,
        solve_ms: f64,
        field: &RegionGrid,
    ) -> Progress {
        let mut progress = Progress {
            grid: Some([field.grid.width, field.grid.height]),
            active_nodes: field.grid.active_nodes,
            active_components: field.grid.active_components,
            solve_iterations: field.grid.iterations,
            solve_ms,
            ..Progress::default()
        };
        let walls = WallRegion::new(self, index)
            .parallel_boundary(WALL_MARGIN)
            .into_iter()
            .filter_map(|c| prepare(c, self.spacing, true))
            .map(|c| self.station_harmonic_wall(c))
            .collect::<Vec<_>>();
        let Some(circle) = self.entry_circle(entry) else {
            return progress;
        };
        let mut previous = vec![Contour {
            points: circle.clone(),
            closed: true,
        }];
        let mut lap = Some(circle);
        let mut history = FrontHistory::default();
        let first_pass = self.pass_tags.len();
        let mut phase = 0.0_f64;
        let mut blocked = None;
        let mut wall_attempted = false;
        let structural = self.structural_leftovers();
        let trace = std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some();

        'bulk: for _ in 0..MAX_LEVELS {
            let remaining = field.wall_limit - phase;
            let mut advance = self
                .pocket_phase_step(field, &previous, lap.is_some())
                .min(remaining);
            if remaining <= EPS {
                break;
            }
            let mut advanced = false;
            let mut committed_prefix = false;
            for attempt in 0..LEVEL_ATTEMPTS {
                let next = (phase + advance).min(field.wall_limit);
                if next <= phase + EPS {
                    break;
                }
                let wall = next == field.wall_limit;
                if wall && structural {
                    break 'bulk;
                }
                progress.rung_trials += 1;
                progress.contour_values += 1;
                let contours = if wall {
                    walls.clone()
                } else {
                    self.profile.count(Work::ContourTraces);
                    let _timer = self.profile.measure(Stage::Tracing);
                    field
                        .contours(next, false, Some(entry.seed))
                        .into_iter()
                        .filter_map(|c| prepare(c, 0.75 * self.spacing, false))
                        .map(|mut c| {
                            if lap.is_some() {
                                self.fit_pocket_entry(&mut c, entry, lap.as_deref());
                            }
                            c
                        })
                        .collect()
                };
                let mut cut = CutResult::default();
                if wall || !contours.is_empty() {
                    cut = self.cut_pocket_fronts(
                        &contours,
                        &walls,
                        entry,
                        lap.as_deref(),
                        wall,
                        next >= 0.95,
                        attempt + 1 == LEVEL_ATTEMPTS,
                        &mut history,
                    );
                }
                if structural && cut.handoff {
                    if phase == 0.0 && attempt + 1 < LEVEL_ATTEMPTS {
                        advance = (1.45 * advance).min(remaining);
                        continue;
                    }
                    break 'bulk;
                }
                if trace {
                    eprintln!(
                        "harmonic pocket={index} phase={phase:.8}->{next:.8} attempt={attempt} contours={} passes={} trim={:.2} refusal={:?}",
                        contours.len(),
                        cut.accepted,
                        cut.trimmed_mm,
                        cut.blocked.map(|b| (b.at, b.reason)),
                    );
                }
                blocked = cut.blocked;
                if cut.accepted > 0 {
                    progress.trimmed_mm += cut.trimmed_mm;
                    if let Some(block) = blocked {
                        self.stops.push(block);
                    }
                }
                if (cut.accepted > 0 && (wall || blocked.is_none() || lap.is_none()))
                    || (wall && blocked.is_none() && !walls.is_empty())
                {
                    if !wall || blocked.is_none() {
                        phase = next;
                    }
                    previous = contours;
                    lap = cut.lap;
                    progress.rungs += 1;
                    advanced = true;
                    if wall {
                        wall_attempted = true;
                        progress.complete = blocked.is_none();
                        progress.wall_branches = cut.accepted;
                    }
                    break;
                }
                if cut.accepted > 0 {
                    // A short certified prefix has changed the stock. The
                    // rest of this level is still too far ahead at the
                    // blocked nose, so keep the last completed potential.
                    committed_prefix = true;
                    lap = None;
                }
                advance = if lap.is_some()
                    && attempt == 0
                    && !committed_prefix
                    && blocked.is_some_and(|b| {
                        b.reason.contains("no clear tangent start")
                            || (!structural && b.reason.contains("crosses"))
                    }) {
                    (advance * 1.35).min(remaining)
                } else if blocked.is_some() {
                    advance * if lap.is_some() { 0.67 } else { 0.50 }
                } else {
                    (advance * 1.45).min(remaining)
                };
            }
            if (!advanced && !committed_prefix) || wall_attempted {
                break;
            }
        }

        if structural {
            (blocked, progress.wall_branches) = self.finish_leftovers(
                index,
                None,
                None,
                &walls,
                lap.as_deref().map(|lap| (entry, lap)),
                &mut history,
            );
            progress.complete = blocked.is_none();
        } else if !wall_attempted && !walls.is_empty() {
            // Scalar contours end at the raster's first wall samples. The
            // vector wall still needs its own checked pass, even when no
            // earlier scalar value can be accepted.
            progress.rung_trials += 1;
            let before = history.accepted;
            let wall_block = self.finish_harmonic_wall(&walls, &mut history);
            blocked = wall_block.or(blocked.filter(|_| history.accepted == before));
            progress.wall_branches = history.accepted - before;
            progress.complete = wall_block.is_none();
            if progress.complete {
                phase = field.wall_limit;
            }
        }

        progress.phase = 1.0 - field.complement(phase);
        progress.complement = Some(field.complement(phase));
        progress.passes = self.pass_tags.len() - first_pass;
        progress.advanced = progress.passes > 0;
        progress.field_owned = structural || progress.advanced && !walls.is_empty();
        progress.exact_front_trials = history.trials;
        progress.harmonic_chord_checks = history.checks;
        progress.accepted_front_chains = history.accepted;
        if !progress.complete {
            let block = blocked.unwrap_or(Block {
                at: self.current().unwrap_or(at),
                reason: "no admissible terminal wall stretch on the enclosed harmonic field",
            });
            self.stops.push(block);
            self.field_notice("solved_field_blocked", block.at, block.reason);
        }
        progress
    }

    fn fit_pocket_entry(&self, contour: &mut Contour, entry: Core, lap: Option<&[Point]>) {
        // Match the vector entry orbit rather than the last zero-valued
        // raster node. The seed collar remains nested after smoothing and
        // stationing, where the first contour has already cut it.
        let launch = entry.radius + 1.5 * self.material.pitch;
        for p in &mut contour.points {
            let from_seed = distance(*p, entry.seed);
            if from_seed > entry.radius + self.step {
                continue;
            }
            let direction = unit(sub(*p, entry.seed));
            let previous = lap
                .and_then(|points| ray_hit(points, entry.seed, direction))
                .map_or(launch, |(_, at)| {
                    (distance(at, entry.seed) + 0.02).max(launch)
                });
            if from_seed < previous {
                *p = add(entry.seed, scale(direction, previous));
            }
        }
    }

    fn pocket_spiral(
        &self,
        prior: &[Point],
        target: &[Point],
        entry: Core,
    ) -> Option<(Vec<Point>, Vec<Point>)> {
        let start = self.current()?;
        let seam = unit(sub(start, entry.seed));
        let next = align_at_seam(target, entry.seed, seam)?;
        let count = prior.len().max(next.len());
        let mut chain = vec![start];
        for i in 1..=count {
            let t = i as f64 / count as f64;
            let (sine, cosine) = (t * std::f64::consts::TAU).sin_cos();
            let ray = add(scale(seam, cosine), scale(left(seam), sine));
            let (_, to) = ray_hit(target, entry.seed, ray)?;
            let k = (t / 0.45).min(1.0);
            let point = if k < 1.0 {
                let (_, from) = ray_hit(prior, entry.seed, ray)?;
                lerp(from, to, k * k * (3.0 - 2.0 * k))
            } else {
                to
            };
            chain.push(point);
        }
        (dot(self.heading()?, unit(sub(chain[1], start))) > 0.94).then_some((chain, next))
    }

    pub(super) fn cut_pocket_wall_bands(
        &mut self,
        entry: Core,
        first: &[Point],
        wall: &Contour,
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let start = self.current()?;
        let seam = unit(sub(start, entry.seed));
        let n = wall.points.len();
        let directions: Vec<_> = (0..n)
            .map(|i| {
                let (sine, cosine) = (i as f64 * std::f64::consts::TAU / n as f64).sin_cos();
                add(scale(seam, cosine), scale(left(seam), sine))
            })
            .collect();
        let outer: Vec<_> = directions
            .iter()
            .filter_map(|&ray| ray_hit(&wall.points, entry.seed, ray).map(|(_, p)| p))
            .collect();
        let mut prior: Vec<_> = directions
            .iter()
            .filter_map(|&ray| ray_hit(first, entry.seed, ray).map(|(_, p)| p))
            .collect();
        if outer.len() != n || prior.len() != n {
            return Some(Block {
                at: entry.seed,
                reason: "the cleared lap did not span the wall band",
            });
        }
        prior[0] = start;
        let mut refused = None;
        for _ in 0..MAX_LEVELS {
            // Parameterize the inset by rays to the exact wall. Each
            // station starts on the last swept lap. Different portions
            // can approach the wall at different rates without passing
            // through a still-loaded shoulder on the same revolution.
            let rails: Vec<_> = prior.iter().copied().zip(outer.iter().copied()).collect();
            let min_inset = 0.2 * self.material.pitch;
            let fitted: Vec<_> = rails
                .iter()
                .enumerate()
                .map(|(i, &(inner, outer))| {
                    let tangent = unit(sub(rails[(i + 3) % n].0, rails[(i + n - 3) % n].0));
                    let ray = unit(sub(outer, entry.seed));
                    let width = dot(sub(outer, inner), ray);
                    let mut low = 0.0;
                    let mut high = (width - min_inset).clamp(0.0, 1.05 * self.step);
                    for _ in 0..6 {
                        let offset = 0.5 * (low + high);
                        let p = add(inner, scale(ray, offset));
                        let q = add(p, scale(tangent, self.material.pitch));
                        if self.coarse_harmonic_arrival(&[p], q, 0.86 * self.aim, None) == 0 {
                            low = offset;
                        } else {
                            high = offset;
                        }
                    }
                    (ray, low)
                })
                .collect();
            // Lower the neighbouring advances around sharp changes in
            // load so the direction certificate sees a smooth ramp.
            let mut advances: Vec<_> = fitted.iter().map(|&(_, d)| d).collect();
            for i in (1..=2 * n).map(|i| i % n) {
                let j = (i + n - 1) % n;
                advances[i] =
                    advances[i].min(advances[j] + 0.26 * distance(rails[i].0, rails[j].0));
            }
            for i in (0..2 * n).rev().map(|i| i % n) {
                let j = (i + 1) % n;
                advances[i] =
                    advances[i].min(advances[j] + 0.26 * distance(rails[i].0, rails[j].0));
            }
            let limit = advances.clone();
            for (i, advance) in advances.iter_mut().enumerate() {
                *advance = (-4_isize..=4)
                    .map(|j| limit[(i as isize + j).rem_euclid(n as isize) as usize])
                    .sum::<f64>()
                    / 9.0;
                let (inner, outer) = rails[i];
                *advance = advance.min((dot(sub(outer, inner), fitted[i].0) - min_inset).max(0.0));
            }
            let mut accepted = None;
            let mut setbacks = vec![1.0_f64; n];
            for attempt in 0..10 {
                let contour: Vec<_> = rails
                    .iter()
                    .zip(&fitted)
                    .enumerate()
                    .map(|(i, (&(inner, outer), &(ray, _)))| {
                        if dot(sub(outer, inner), ray) <= min_inset {
                            add(outer, scale(ray, -min_inset))
                        } else {
                            add(inner, scale(ray, advances[i] * setbacks[i]))
                        }
                    })
                    .collect();
                let chain: Vec<_> = std::iter::once(prior[0])
                    .chain((1..=n).map(|i| {
                        let t = (i as f64 / n as f64 / 0.18).min(1.0);
                        lerp(prior[i % n], contour[i % n], t * t * (3.0 - 2.0 * t))
                    }))
                    .collect();
                let removal = self.arc_removal(&chain);
                if removal < MIN_REMOVAL_MM2 {
                    break;
                }
                match self.certify_harmonic(
                    chain.clone(),
                    Join::Continue,
                    attempt == 9,
                    false,
                    history,
                ) {
                    Ok(front) => {
                        accepted = Some((contour, front));
                        break;
                    }
                    Err(block) => {
                        self.probe_leftover_refuse(&chain, block, history);
                        refused = Some(block);
                        // Bisect the advance where the live replay found
                        // overload, leaving room to advance elsewhere.
                        let ray = unit(sub(block.at, entry.seed));
                        for (i, &(direction, _)) in fitted.iter().enumerate() {
                            let share = ((dot(direction, ray) - 0.73) / 0.27).clamp(0.0, 1.0);
                            setbacks[i] *= 1.0 - 0.5 * share * share;
                        }
                    }
                }
            }
            let Some((aligned, front)) = accepted else {
                break;
            };
            prior = aligned;
            self.probe_leftover_accept(&front.trial.chain, history);
            self.commit_harmonic(front, history);
        }
        refused
    }

    fn pocket_phase_step(&self, field: &RegionGrid, previous: &[Contour], lap: bool) -> f64 {
        let mut minimum = f64::INFINITY;
        let q = self.radius * self.aim.to_radians().cos();
        for trace in previous {
            let points = &trace.points;
            let n = points.len();
            for i in (0..points.len()).step_by(3) {
                let p = points[i];
                let inward = left(unit(sub(points[(i + 1) % n], points[(i + n - 1) % n])));
                let probe = add(p, scale(inward, -0.27 * self.step));
                let stock = add(probe, scale(inward, -self.radius));
                if self.material.occupied(stock) {
                    let gradient = field.grid.gradient(probe);
                    let magnitude = gradient[0].hypot(gradient[1]);
                    if magnitude > 1e-6 {
                        // On a convex lap the previous cut clears to R + rho.
                        // Solve the cutter-circle intersection at the aim to
                        // predict its radial advance. This becomes the normal
                        // flat-wall stepover as rho tends to infinity.
                        let turn =
                            signed_curvature(points[(i + n - 3) % n], p, points[(i + 3) % n]);
                        let width = if turn > 1e-4 {
                            let rho = turn.recip();
                            (q * q + rho * (rho + 2.0 * self.radius)).sqrt() - q - rho
                        } else {
                            self.step
                        };
                        let step = if lap {
                            0.78 * width.clamp(0.24 * self.step, self.step)
                        } else {
                            self.step
                        };
                        minimum = minimum.min(magnitude * step);
                    }
                }
            }
        }
        if minimum.is_finite() {
            minimum.clamp(1e-6, 0.25)
        } else {
            0.12
        }
    }

    fn cut_pocket_fronts(
        &mut self,
        contours: &[Contour],
        walls: &[Contour],
        entry: Core,
        lap: Option<&[Point]>,
        wall: bool,
        finishing: bool,
        correction: bool,
        history: &mut FrontHistory,
    ) -> CutResult {
        let mut result = CutResult::default();
        for contour in contours {
            let normal_floor = GAP_FLOOR_SHARE * self.step;
            let (mut intervals, mut skipped) =
                self.harmonic_intervals(contour, wall, None, normal_floor);
            let is_lap = |arcs: &[Vec<Point>]| arcs.len() == 1 && arcs[0].first() == arcs[0].last();
            if !wall && lap.is_some() && !is_lap(&intervals) {
                let (tight, trim) =
                    self.harmonic_intervals(contour, false, None, self.material.pitch);
                if is_lap(&tight) || intervals.is_empty() {
                    intervals = tight;
                    skipped = trim;
                }
            }
            if self.structural_leftovers() && !is_lap(&intervals) {
                result.handoff = true;
                return result;
            }
            if !wall
                && lap.is_none()
                && let Some(mut arc) = self.pocket_advance_arc(contour, walls, entry)
            {
                if correction {
                    arc = self.respace_harmonic_shoulder(&arc, FrontTrim::default());
                }
                (intervals, skipped) = self.harmonic_intervals(&arc, false, None, normal_floor);
            }
            result.trimmed_mm += skipped;
            let full = is_lap(&intervals);
            if full && !wall && self.harmonic_coarse_width(&intervals) > 1.35 * self.step {
                result.blocked = Some(Block {
                    at: contour.points[0],
                    reason: "coarse radial sample exceeded the target step",
                });
                continue;
            }
            if full
                && !wall
                && let Some(prior) = lap
            {
                let profile = std::rc::Rc::clone(&self.profile);
                let timer = profile.measure(Stage::Checks);
                let mut checked =
                    self.pocket_spiral(prior, &contour.points, entry)
                        .map(|(chain, aligned)| {
                            self.certify_harmonic(chain, Join::Continue, false, false, history)
                                .map(|front| (front, aligned))
                        });
                if checked.as_ref().is_none_or(Result::is_err)
                    && let Some(start) = self.try_entry_front(entry, &contour.points, history)
                {
                    checked = Some(Ok(start));
                }
                drop(timer);
                match checked {
                    Some(Ok((mut front, aligned))) => {
                        front.trial.spiral = true;
                        self.commit_harmonic(front, history);
                        result.accepted += 1;
                        result.lap = Some(aligned);
                        continue;
                    }
                    Some(Err(block)) if !correction => {
                        result.blocked = Some(block);
                        continue;
                    }
                    _ => {}
                }
            }
            for mut points in intervals {
                if !wall && !full {
                    if !correction
                        && self.harmonic_coarse_width(std::slice::from_ref(&points))
                            > 1.35 * self.step
                    {
                        result.blocked = Some(Block {
                            at: points[0],
                            reason: "coarse radial sample exceeded the target step on this arc",
                        });
                        continue;
                    }
                    self.merge_pocket_runout(&mut points, walls);
                    match self.cut_pocket_predecessor_arc(
                        &points,
                        contour,
                        entry,
                        finishing,
                        correction && lap.is_some(),
                        history,
                    ) {
                        Some(Ok(stopped)) => {
                            result.accepted += 1;
                            result.blocked = stopped.or(result.blocked);
                            continue;
                        }
                        Some(Err(block)) if correction && block.reason.contains("ceiling") => {
                            self.respace_harmonic_peak(&mut points, block.at);
                        }
                        _ => {}
                    }
                }
                match self.cut_harmonic_interval(
                    &points,
                    wall,
                    wall || finishing,
                    wall || correction && lap.is_some(),
                    history,
                ) {
                    Ok(stopped) => {
                        result.accepted += 1;
                        result.blocked = stopped.or(result.blocked);
                        if lap.is_some() && full && stopped.is_none() && !wall {
                            result.lap = Some(contour.points.clone());
                        }
                    }
                    Err(block) => result.blocked = Some(block),
                }
            }
        }
        result
    }

    fn pocket_advance_arc(
        &self,
        contour: &Contour,
        walls: &[Contour],
        entry: Core,
    ) -> Option<Contour> {
        let wall_tip = walls
            .iter()
            .flat_map(|wall| wall.points.iter().copied())
            .max_by(|&a, &b| distance(a, entry.seed).total_cmp(&distance(b, entry.seed)))?;
        let axis = unit(sub(wall_tip, entry.seed));
        let points = &contour.points;
        let n = points.len();
        let tip = (0..n).max_by(|&a, &b| dot(points[a], axis).total_cmp(&dot(points[b], axis)))?;
        let outward = |i: usize| {
            let tangent = unit(sub(points[(i + 1) % n], points[(i + n - 1) % n]));
            -dot(left(tangent), axis)
        };
        let mut before = 0;
        while before < n / 2 && outward((tip + n - before - 1) % n) > -0.10 {
            before += 1;
        }
        let mut after = 0;
        while after + before + 2 < n && outward((tip + after + 1) % n) > -0.10 {
            after += 1;
        }
        (before + after > 2).then(|| Contour {
            points: (0..=before + after)
                .map(|i| points[(tip + n - before + i) % n])
                .collect(),
            closed: false,
        })
    }

    fn cut_pocket_predecessor_arc(
        &mut self,
        points: &[Point],
        contour: &Contour,
        entry: Core,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Option<Result<Option<Block>, Block>> {
        // Start from a station that was actually swept on this lobe. A
        // nominal predecessor can be outside its fitted spiral or light
        // enough to have been trimmed away at the bundle.
        let target = points[0];
        let tangent = unit(sub(points[1], target));
        let inward = left(tangent);
        let limit = self.aim * if finishing { 1.25 } else { 1.10 };
        let nearby = self
            .cut_chords
            .near(target, 1.75 * self.radius, self.step)
            .collect::<Vec<_>>();
        let mut stations = nearby
            .iter()
            .copied()
            .filter_map(|[a, station]| {
                let direction = unit(sub(station, a));
                let delta = sub(target, station);
                let length = distance(target, station);
                if !(0.25 * self.radius..=1.35 * self.radius).contains(&length)
                    || dot(tangent, direction) < 0.75
                    || dot(tangent, delta) < 0.80 * length
                    || dot(inward, delta) > self.material.pitch
                {
                    return None;
                }
                let preference = dot(tangent, direction) + dot(tangent, delta) / length
                    - (length / self.radius - 0.75).abs();
                Some((preference, station, direction, length))
            })
            .collect::<Vec<_>>();
        stations.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut candidates = Vec::new();
        for (_, station, direction, length) in stations.into_iter().take(8) {
            let count = (length / (self.spacing * 0.60)).ceil() as usize;
            let polar = self.pocket_tangent_launch(
                station,
                target,
                &contour.points,
                &nearby,
                entry.seed,
                count.max(3),
            );
            let cubic = tangent_runup(station, direction, target, tangent, count.max(3));
            for lead in polar.into_iter().chain([cubic]) {
                if lead.windows(2).all(|w| self.legal(w[0], w[1])) {
                    let score = self.coarse_harmonic_arrival(
                        &lead,
                        points[1],
                        limit,
                        (!self.structural_leftovers()).then_some(&history.loaded),
                    );
                    candidates.push((score, length, lead));
                }
            }
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let profile = std::rc::Rc::clone(&self.profile);
        let mut failure = None;
        for (_, _, mut chain) in candidates.into_iter().take(3) {
            let lead = chain.len() - 1;
            chain.extend_from_slice(&points[1..]);
            let retry = allow_prefix.then(|| chain.clone());
            let timer = profile.measure(Stage::Checks);
            let checked =
                self.certify_harmonic(chain, Join::Lift(None), finishing, allow_prefix, history);
            drop(timer);
            let mut front = match checked {
                Ok(front) => front,
                Err(block) => {
                    failure = Some(Err(block));
                    continue;
                }
            };
            let stopped = front.stopped;
            let traversed = front.trial.chain.len();
            front.trial.wall_front_lead = Some(lead);
            self.commit_harmonic(front, history);
            if let (Some(block), Some(candidate)) = (stopped, retry)
                && block.reason.contains("engagement above")
                && self.current() == Some(candidate[traversed - 1])
                && traversed + 2 < candidate.len()
            {
                return Some(Ok(self.resume_pocket_nose(
                    candidate[traversed..].to_vec(),
                    block,
                    finishing,
                    history,
                )));
            }
            return Some(Ok(stopped));
        }
        failure
    }

    fn pocket_tangent_launch(
        &self,
        station: Point,
        target: Point,
        guide: &[Point],
        previous: &[[Point; 2]],
        seed: Point,
        count: usize,
    ) -> Option<Vec<Point>> {
        let from = unit(sub(station, seed));
        let to = unit(sub(target, seed));
        if dot(left(from), to) <= 0.0 {
            return None;
        }
        let mut lead = vec![station];
        for i in 1..count {
            let t = i as f64 / count as f64;
            let ray = unit(lerp(from, to, t));
            let axis = left(ray);
            let outer = distance(ray_hit(guide, seed, ray)?.1, seed);
            let swept = previous
                .iter()
                .filter_map(|&[a, b]| {
                    let a = sub(a, seed);
                    let b = sub(b, seed);
                    let da = dot(a, axis);
                    let db = dot(b, axis);
                    if da > 0.0 || db <= 0.0 {
                        return None;
                    }
                    let offset = dot(lerp(a, b, da / (da - db)), ray);
                    (offset > 0.0 && offset <= outer + self.material.pitch).then_some(offset)
                })
                .max_by(f64::total_cmp)?;
            let blend = t * t * (3.0 - 2.0 * t);
            let radius = swept + (outer - swept) * blend;
            lead.push(add(seed, scale(ray, radius)));
        }
        lead.push(target);
        Some(lead)
    }

    fn resume_pocket_nose(
        &mut self,
        mut tail: Vec<Point>,
        block: Block,
        finishing: bool,
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let (Some(start), Some(depart)) = (self.current(), self.heading()) else {
            return Some(block);
        };
        self.respace_harmonic_peak(&mut tail, block.at);
        let arrival = unit(sub(tail[2], tail[0]));
        if dot(depart, arrival) < 0.75 || dot(depart, unit(sub(tail[1], start))) < 0.65 {
            return Some(block);
        }
        // Preserve the certified departure tangent and rejoin the locally
        // narrowed arc. One exact correction can recover the nose without
        // cutting another shoulder or lifting back to a previous lane.
        let count = (distance(start, tail[1]) / (0.50 * self.spacing)).ceil() as usize;
        let mut chain = tangent_runup(start, depart, tail[1], arrival, count.max(3));
        chain.extend_from_slice(&tail[2..]);
        let profile = std::rc::Rc::clone(&self.profile);
        let timer = profile.measure(Stage::Checks);
        let checked = self.certify_harmonic(chain, Join::Continue, finishing, false, history);
        drop(timer);
        match checked {
            Ok(front) => {
                self.commit_harmonic(front, history);
                None
            }
            Err(refusal) => Some(refusal),
        }
    }

    pub(super) fn merge_pocket_runout(&self, points: &mut Vec<Point>, walls: &[Contour]) {
        let end = *points.last().unwrap();
        let heading = unit(sub(end, points[points.len() - 2]));
        let target = walls
            .iter()
            .flat_map(|wall| {
                let points = &wall.points;
                points.iter().zip(points.iter().cycle().skip(1))
            })
            .filter_map(|(&a, &b)| {
                let tangent = unit(sub(b, a));
                if dot(heading, tangent) < 0.90 {
                    return None;
                }
                let projected = add(end, scale(heading, 0.45 * self.radius));
                let station = dot(sub(projected, a), tangent).clamp(0.0, distance(a, b));
                let p = add(
                    add(a, scale(tangent, station)),
                    scale(left(tangent), 0.14 * self.step),
                );
                let offset = sub(p, end);
                let length = distance(end, p);
                let along = dot(offset, heading);
                if !(self.spacing..=0.65 * self.radius).contains(&length)
                    || along < 0.90 * length
                    || !self.pocket_link_clear(p, p)
                {
                    return None;
                }
                Some((p, tangent, length))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((target, tangent, length)) = target {
            let count = (length / self.spacing).ceil() as usize;
            let runout = tangent_runup(end, heading, target, tangent, count);
            if runout
                .windows(2)
                .all(|w| self.pocket_link_clear(w[0], w[1]))
            {
                points.extend_from_slice(&runout[1..]);
            }
        }
    }
}
