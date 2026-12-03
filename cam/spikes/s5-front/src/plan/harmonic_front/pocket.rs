//! Follow the engaged lobes of the potential contours from an entry to the wall.

use super::{
    Block, Contour, Core, EPS, FrontHistory, GAP_FLOOR_SHARE, Join, Planner, Point, Progress,
    RegionGrid, Stage, WALL_MARGIN, WallRegion, Work, add, align_at_seam, distance, dot, left,
    lerp, prepare, scale, sub, tangent_runup, unit,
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
        let trace = std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some();

        for _ in 0..MAX_LEVELS {
            let remaining = field.wall_limit - phase;
            let mut advance = self.pocket_phase_step(field, &previous).min(remaining);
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
                            self.fit_pocket_entry(&mut c, entry, lap.as_deref());
                            c
                        })
                        .collect()
                };
                let mut cut = CutResult::default();
                if wall || !contours.is_empty() {
                    cut = self.cut_pocket_fronts(
                        &contours,
                        &walls,
                        &previous,
                        entry,
                        lap.as_deref(),
                        wall,
                        next >= 0.95,
                        attempt + 1 == LEVEL_ATTEMPTS,
                        &mut history,
                    );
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
                if (cut.accepted > 0 && (wall || blocked.is_none()))
                    || (wall && blocked.is_none() && !walls.is_empty())
                {
                    if blocked.is_none() {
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
                advance = if attempt == 0
                    && !committed_prefix
                    && blocked.is_some_and(|b| {
                        b.reason.contains("crosses") || b.reason.contains("no clear tangent start")
                    }) {
                    (advance * 1.35).min(remaining)
                } else if blocked.is_some() {
                    advance * 0.67
                } else {
                    (advance * 1.45).min(remaining)
                };
            }
            if (!advanced && !committed_prefix) || wall_attempted {
                break;
            }
        }

        if !wall_attempted && !walls.is_empty() {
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
        progress.field_owned = progress.advanced && !walls.is_empty();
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

    fn pocket_phase_step(&self, field: &RegionGrid, previous: &[Contour]) -> f64 {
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
                        minimum = minimum.min(magnitude * width.clamp(0.24 * self.step, self.step));
                    }
                }
            }
        }
        if minimum.is_finite() {
            (0.78 * minimum).clamp(1e-6, 0.25)
        } else {
            0.12
        }
    }

    fn cut_pocket_fronts(
        &mut self,
        contours: &[Contour],
        walls: &[Contour],
        previous: &[Contour],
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
            if !wall && !is_lap(&intervals) && (lap.is_some() || intervals.is_empty()) {
                // A tight wrap reaches the angular floor with less radial
                // intrusion than a nearly flat arc. Keep the regular floor
                // when that correction still does not give a loaded lap.
                let (tight, trim) =
                    self.harmonic_intervals(contour, false, None, self.material.pitch);
                if is_lap(&tight) || intervals.is_empty() {
                    intervals = tight;
                    skipped = trim;
                }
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
                && let Some((chain, aligned)) = self.pocket_spiral(prior, &contour.points, entry)
            {
                let profile = std::rc::Rc::clone(&self.profile);
                let timer = profile.measure(Stage::Checks);
                let checked = self.certify_harmonic(chain, Join::Continue, false, false, history);
                drop(timer);
                match checked {
                    Ok(mut front) => {
                        front.trial.spiral = true;
                        self.commit_harmonic(front, history);
                        result.accepted += 1;
                        result.lap = Some(aligned);
                        continue;
                    }
                    Err(block) if !correction => {
                        result.blocked = Some(block);
                        continue;
                    }
                    Err(_) => {}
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
                        previous, &points, entry, finishing, correction, history,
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
                    wall || correction,
                    history,
                ) {
                    Ok(stopped) => {
                        result.accepted += 1;
                        result.blocked = stopped.or(result.blocked);
                        if full && stopped.is_none() && !wall {
                            result.lap = Some(contour.points.clone());
                        }
                    }
                    Err(block) => result.blocked = Some(block),
                }
            }
        }
        result
    }

    fn cut_pocket_predecessor_arc(
        &mut self,
        prior: &[Contour],
        points: &[Point],
        entry: Core,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Option<Result<Option<Block>, Block>> {
        let predecessor = prior.iter().find(|c| c.closed)?;
        // Start on the swept side of the predecessor. Match the two
        // contours in polar order until the cubic blend has zero slope at
        // the target end; an approach straight across the old contour can
        // still carry stock where its chord intersects the old path.
        let station = |p: Point, shift: f64| {
            let ray = unit(sub(p, entry.seed));
            ray_hit(&predecessor.points, entry.seed, ray).map(|(_, at)| add(at, scale(ray, -shift)))
        };
        let shift = [0.15, 0.30, 0.50, 0.72]
            .into_iter()
            .map(|width| self.step * width)
            .find(|&shift| {
                station(points[0], shift).is_some_and(|p| self.pocket_link_clear(p, p))
            })?;
        let mut chain = Vec::with_capacity(points.len());
        let mut span = 0.0;
        let mut lead = 0;
        for (i, &p) in points.iter().enumerate() {
            if i > 0 {
                span += distance(points[i - 1], p);
            }
            let k = (span / (0.34 * self.radius)).min(1.0);
            let at = if k < 1.0 {
                let from = station(p, shift)?;
                lead = chain.len();
                lerp(from, p, k * k * (3.0 - 2.0 * k))
            } else {
                p
            };
            if chain.last().is_none_or(|&last| distance(last, at) > EPS) {
                chain.push(at);
            }
        }
        if lead + 2 >= chain.len() {
            return None;
        }
        let profile = std::rc::Rc::clone(&self.profile);
        let timer = profile.measure(Stage::Checks);
        let retry = allow_prefix.then(|| chain.clone());
        let checked =
            self.certify_harmonic(chain, Join::Lift(None), finishing, allow_prefix, history);
        drop(timer);
        Some(checked.map(|mut front| {
            let stopped = front.stopped;
            let traversed = front.trial.chain.len();
            front.trial.wall_front_lead = Some(lead);
            self.commit_harmonic(front, history);
            if let (Some(block), Some(candidate)) = (stopped, retry)
                && block.reason.contains("engagement above")
                && self.current() == Some(candidate[traversed - 1])
                && traversed + 2 < candidate.len()
            {
                return self.resume_pocket_nose(
                    candidate[traversed..].to_vec(),
                    block,
                    finishing,
                    history,
                );
            }
            stopped
        }))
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

    fn merge_pocket_runout(&self, points: &mut Vec<Point>, walls: &[Contour]) {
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
