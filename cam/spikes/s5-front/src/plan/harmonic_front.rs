//! Stock-loaded intervals and gradient-based spacing for harmonic fronts.

#[path = "harmonic_front/corridor.rs"]
mod corridor;
#[path = "harmonic_front/interval.rs"]
mod interval;
#[path = "harmonic_front/leftovers.rs"]
mod leftovers;
#[path = "harmonic_front/pocket.rs"]
mod pocket;
#[path = "harmonic_front/pocket_start.rs"]
mod pocket_start;
#[path = "harmonic_front/simple_pocket.rs"]
mod simple_pocket;
pub(in crate::plan) use leftovers::LeftoverRegion;

use crate::section::{PassFamily, Point};

use super::{
    Core, Join, Neck, Planner, Progress, RegionGrid, Stage, WALL_MARGIN, WallRegion, Work, add,
    align_at_seam, distance, dot, left, lerp, prepare, scale, sub, unit,
};
use crate::plan::{
    Block, EPS, Shape, Trial,
    contour::{Contour, tangent_runup},
    fallback,
    geometry::CutChords,
    motion::roll,
    wall_distance::RungCheckpoint,
};

const MAX_FRONT_LEVELS: usize = 64;
const MAX_SHOULDER_LEVELS: usize = 12;
const MAX_LEVEL_TRIALS: usize = 3;
const LAP_LOADED_SHARE: f64 = 0.90;
const GAP_FLOOR_SHARE: f64 = 0.18;
const MIN_PHASE_STEP: f64 = 1e-7;
const CROSSING_LOAD_DEG: f64 = 5.0;

struct CertifiedFront {
    trial: Trial,
    loaded_chords: Vec<[Point; 2]>,
    stopped: Option<Block>,
}

#[derive(Default)]
struct FrontHistory {
    loaded: CutChords,
    accepted_prefixes: Vec<Vec<Point>>,
    trials: usize,
    checks: usize,
    accepted: usize,
    finishing_leftovers: bool,
    probe: Option<leftovers::LeftoverProbe>,
    cutting_leftover: bool,
    schedule_arrivals: bool,
    wall_bands: bool,
    cleanup_return: Vec<Point>,
    clearance: Option<(usize, crate::clearance::ClearedColumns)>,
}

#[derive(Clone, Copy, Default)]
struct FrontTrim<'a> {
    channel: Option<Neck>,
    corridor: &'a [[Point; 2]],
    shoulder: Option<(Point, Point)>,
    keep_light_stock: bool,
    shoulder_wall: Option<[Point; 2]>,
    terminal_walls: &'a [Contour],
    consolidate: bool,
}

impl FrontTrim<'_> {
    fn on_shoulder(&self, p: Point) -> bool {
        self.shoulder
            .is_none_or(|(at, axis)| dot(sub(p, at), axis) >= 0.0)
    }
}

impl Planner<'_> {
    pub(super) fn follow_harmonic_fronts(
        &mut self,
        index: usize,
        core: Option<Core>,
        open: bool,
        at: Point,
        solve_ms: f64,
        field: &RegionGrid,
    ) -> Progress {
        if let Some(entry) = core {
            return self.follow_pocket_with_start_repair(index, entry, at, solve_ms, field);
        }
        let region = WallRegion::new(self, index);
        let shoulder = field
            .channel
            .and_then(|neck| self.shoulder_wall(&region, neck));
        let walls: Vec<_> = region
            .parallel_boundary(WALL_MARGIN)
            .into_iter()
            .filter_map(|wall| prepare(wall, 0.55 * self.spacing, true))
            .map(|wall| self.station_harmonic_wall(wall))
            .collect();
        let corridor = if open {
            self.single_step_corridor(&walls)
        } else {
            Vec::new()
        };
        let mut progress = Progress {
            grid: Some([field.grid.width, field.grid.height]),
            neck: field.neck,
            active_nodes: field.grid.active_nodes,
            active_components: field.grid.active_components,
            solve_iterations: field.grid.iterations,
            neck_updates: field.grid.neck_updates,
            neck_complement: field.neck_complement,
            solve_ms,
            ..Progress::default()
        };
        if let Some(neck) = field.channel {
            self.field_notice(
                "solved_field_neck",
                neck.midpoint(),
                "sub-threshold centre neck removed from the area guide",
            );
        }
        let mut history = FrontHistory {
            schedule_arrivals: open && self.front_mode.schedule_arrivals,
            ..FrontHistory::default()
        };
        let first_pass = self.pass_tags.len();
        let trim = FrontTrim {
            channel: field.channel,
            corridor: &corridor,
            shoulder: None,
            keep_light_stock: false,
            shoulder_wall: shoulder,
            terminal_walls: if self.structural_leftovers() {
                &walls
            } else {
                &[]
            },
            consolidate: false,
        };
        self.cut_exterior_rungs(index, open, field, trim, false, &mut progress, &mut history);
        if history.schedule_arrivals && progress.advanced {
            self.field_notice(
                "scheduled_harmonic_arrival",
                at,
                "the schedule must certify arrival to the open harmonic fronts on committed stock",
            );
        }
        history.schedule_arrivals = false;
        // An open domain with no terminal vector wall has no wall pass
        // to fall back on. Retain live-stock recovery for that case if
        // the harmonic rungs left the stock untouched.
        if open && walls.is_empty() && !progress.advanced && self.structural_leftovers() {
            let (block, wall_branches) =
                self.finish_leftovers(index, field.channel, &walls, &mut history);
            progress.wall_branches = wall_branches;
            progress.advanced = history.accepted > 0;
            progress.complete = progress.advanced && block.is_none();
            progress.field_owned = progress.advanced;
            progress.passes = self.pass_tags.len() - first_pass;
            progress.exact_front_trials = history.trials;
            progress.harmonic_chord_checks = history.checks;
            progress.accepted_front_chains = history.accepted;
            return progress;
        }
        if shoulder.is_none()
            && open
            && progress.advanced
            && walls.iter().any(|wall| {
                let (spans, _) = self.harmonic_intervals(wall, true, None, 0.0);
                self.harmonic_coarse_width(&spans) > 1.35 * self.step
            })
        {
            // Reapply the cleared-side boundary to committed sweeps when a
            // loaded shoulder remains wider than a final wall pass can take.
            let started = std::time::Instant::now();
            let refreshed = {
                let _timer = self.profile.measure(Stage::Fields);
                RegionGrid::new(self, index, None, open, true)
            };
            progress.solve_ms += started.elapsed().as_secs_f64() * 1000.0;
            if let Some(refreshed) = refreshed {
                progress.solve_iterations += refreshed.grid.iterations;
                progress.neck_updates += refreshed.grid.neck_updates;
                let shoulders = field.channel.map_or([None, None], |neck| {
                    [-1.0, 1.0].map(|sign| Some((neck.midpoint(), scale(neck.axis(), sign))))
                });
                for shoulder in
                    shoulders
                        .into_iter()
                        .take(if field.channel.is_some() { 2 } else { 1 })
                {
                    self.cut_exterior_rungs(
                        index,
                        open,
                        &refreshed,
                        FrontTrim { shoulder, ..trim },
                        true,
                        &mut progress,
                        &mut history,
                    );
                }
            }
        }
        let wall_start = self.pass_tags.len();
        // Solving can stop at a critical contour or a failed start. The
        // vector wall has independent geometry and is always attempted.
        // Keep the exact wall last, including the one-pass corridor.
        if let (Some(neck), Some(shoulder)) = (field.channel, shoulder) {
            self.cut_shoulder_corridor(neck, shoulder, &mut history);
        }
        self.cut_harmonic_corridor(&corridor, &mut history);
        let wall_block = self.finish_harmonic_wall(&walls, &mut history);
        progress.wall_branches = self.pass_tags.len() - wall_start;
        progress.field_owned = progress.advanced && progress.wall_branches > 0;
        progress.advanced |= progress.wall_branches > 0;
        progress.complete = wall_block.is_none() && !walls.is_empty();
        if progress.complete {
            progress.phase = 1.0;
            progress.complement = Some(0.0);
        }
        if !walls.is_empty() {
            progress.rungs += 1;
        }
        if let Some(block) = wall_block {
            self.stops.push(block);
            self.field_notice("solved_field_wall_gap", block.at, block.reason);
        } else if walls.is_empty() {
            self.field_notice("solved_field_wall_gap", at, "no exact wall contour");
        }
        if let Some(neck) = field.channel {
            self.clear_neck(neck, &mut history);
        }
        progress.passes = self.pass_tags.len() - first_pass;
        progress.exact_front_trials = history.trials;
        progress.harmonic_chord_checks = history.checks;
        progress.accepted_front_chains = history.accepted;
        progress
    }

    fn cut_exterior_rungs(
        &mut self,
        index: usize,
        open: bool,
        field: &RegionGrid,
        trim: FrontTrim<'_>,
        finishing_shoulder: bool,
        progress: &mut Progress,
        history: &mut FrontHistory,
    ) {
        let mut phase = 0.0;
        let mut previous: Vec<Contour> = Vec::new();
        let station = self.current();
        let mut recent_step: f64 = 0.12;
        let trace = crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some();
        let level_budget = if finishing_shoulder {
            MAX_SHOULDER_LEVELS
        } else {
            MAX_FRONT_LEVELS
        };
        for _ in 0..level_budget {
            let trim = FrontTrim {
                keep_light_stock: finishing_shoulder || phase >= 0.85,
                consolidate: trim.channel.is_some() && (finishing_shoulder || phase >= 0.955),
                ..trim
            };
            let correct_locally = finishing_shoulder || phase >= 0.80;
            let mut increment = self
                .harmonic_increment(field, &previous, phase, trim)
                .min(2.2 * recent_step);
            let mut advanced = false;
            for attempt in 0..MAX_LEVEL_TRIALS {
                let next = (phase + increment).min(field.wall_limit);
                if next <= phase || next == field.wall_limit {
                    break;
                }
                progress.rung_trials += 1;
                progress.contour_values += 1;
                self.profile.count(Work::ContourTraces);
                let contours = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    field
                        .contours(next, open, None)
                        .into_iter()
                        .filter_map(|mut c| {
                            if let Some(station) = station {
                                c.station_from(station);
                            }
                            prepare(c, 0.55 * self.spacing, false)
                        })
                        .collect::<Vec<_>>()
                };
                let before = self.pass_tags.len();
                let checkpoint =
                    (correct_locally && attempt + 1 < MAX_LEVEL_TRIALS && !contours.is_empty())
                        .then(|| {
                            (
                                RungCheckpoint::save(self),
                                history.loaded.clone(),
                                history.accepted,
                                history.accepted_prefixes.len(),
                            )
                        });
                let mut trimmed = 0.0;
                let mut refusal = None;
                for i in self.solved_contour_order(&contours) {
                    let original = &contours[i];
                    let fitted =
                        correct_locally.then(|| self.respace_harmonic_shoulder(original, trim));
                    let contour = fitted.as_ref().unwrap_or(original);
                    let floor = GAP_FLOOR_SHARE * self.step;
                    let (intervals, skipped) =
                        self.harmonic_intervals_except(contour, false, trim, floor);
                    trimmed += skipped;
                    for points in intervals {
                        if self.short_stretch_fits_wall(&points, trim.terminal_walls) {
                            continue;
                        }
                        if self.harmonic_coarse_width(std::slice::from_ref(&points))
                            > 1.35 * self.step
                        {
                            refusal = Some(Block {
                                at: points[0],
                                reason: "coarse radial sample exceeded the target step",
                            });
                            continue;
                        }
                        match self.cut_harmonic_interval(
                            &points,
                            false,
                            next > 0.72,
                            correct_locally && attempt + 1 == MAX_LEVEL_TRIALS,
                            history,
                        ) {
                            Ok(stopped) => refusal = stopped.or(refusal),
                            Err(block) => refusal = Some(block),
                        }
                    }
                }
                let mut passes = self.pass_tags.len() - before;
                if passes > 0
                    && refusal.is_some()
                    && !trim.consolidate
                    && let Some((checkpoint, loaded, accepted, prefixes)) = checkpoint
                {
                    // The predictor needs a swept predecessor on both bay
                    // shoulders. Correct this rung before moving its phase.
                    checkpoint.restore(self);
                    history.loaded = loaded;
                    history.accepted = accepted;
                    history.accepted_prefixes.truncate(prefixes);
                    history.clearance = None;
                    passes = 0;
                }
                if trace {
                    eprintln!(
                        "harmonic region={index} phase={phase:.8}->{next:.8} attempt={attempt} contours={} passes={passes} trimmed={trimmed:.2} refusal={:?}",
                        contours.len(),
                        refusal.map(|b| (b.at, b.reason))
                    );
                }
                if passes > 0 {
                    progress.advanced = true;
                    progress.rungs += 1;
                    progress.trimmed_mm += trimmed;
                    recent_step = next - phase;
                    phase = next;
                    let complement = field.complement(next);
                    if progress.complement.is_none_or(|before| complement < before) {
                        progress.phase = 1.0 - complement;
                        progress.complement = Some(complement);
                    }
                    previous = contours;
                    advanced = true;
                    break;
                }
                if refusal.is_some() || contours.is_empty() {
                    let reroute = refusal.is_some_and(|block| block.reason.contains("crosses"));
                    increment = (next - phase) * if reroute && attempt == 1 { 1.5 } else { 0.55 };
                } else {
                    // Skip the predicted field contour in air.
                    increment *= 2.0;
                    if attempt + 1 == MAX_LEVEL_TRIALS {
                        phase = next;
                        previous = contours;
                        advanced = true;
                    }
                }
            }
            if !advanced || phase >= field.wall_limit {
                break;
            }
        }
    }

    fn station_harmonic_wall(&self, wall: Contour) -> Contour {
        // Subdivide vector chords without moving any wall vertices.
        let points = wall
            .points
            .iter()
            .zip(wall.points.iter().cycle().skip(1))
            .flat_map(|(&a, &b)| {
                let n = (distance(a, b) / (0.55 * self.spacing)).ceil() as usize;
                (0..n).map(move |i| lerp(a, b, i as f64 / n as f64))
            })
            .collect();
        Contour {
            points,
            closed: true,
        }
    }

    fn short_stretch_fits_wall(&self, points: &[Point], walls: &[Contour]) -> bool {
        if walls.is_empty()
            || points.windows(2).map(|w| distance(w[0], w[1])).sum::<f64>() >= 0.8 * self.radius
        {
            return false;
        }
        let mut nearby = Vec::new();
        for wall in walls {
            nearby.extend(
                wall.points
                    .iter()
                    .zip(wall.points.iter().cycle().skip(1))
                    .filter(|&(&a, &b)| {
                        super::segment_distance(points[0], a, b) <= 1.5 * self.radius
                            && self.coarse_harmonic_arrival(&[a], b, 0.85 * self.aim, None) == 0
                    }),
            );
        }
        if nearby.is_empty() {
            return false;
        }

        // Defer only if the wall reaches every stock site in the short
        // sweep. Use normal cutting as the bound here so this decision
        // cannot spend the level's shared finishing allowance in advance.
        for w in points.windows(2) {
            let reach = self.radius + distance(w[0], w[1]);
            for p in self
                .material
                .residue_near(w[0], reach)
                .filter(|&p| super::segment_distance(p, w[0], w[1]) <= self.radius)
            {
                if !nearby.iter().any(|&(&a, &b)| {
                    super::segment_distance(p, a, b) <= self.radius - 0.1 * self.material.pitch
                }) {
                    return false;
                }
            }
        }
        true
    }

    fn single_step_corridor(&self, walls: &[Contour]) -> Vec<[Point; 2]> {
        let mut corridor = Vec::new();
        for wall in walls {
            let chords: Vec<_> = wall
                .points
                .iter()
                .zip(wall.points.iter().cycle().skip(1))
                .map(|(&a, &b)| {
                    let lift = scale(left(unit(sub(b, a))), self.step);
                    let clear =
                        self.material
                            .clear_capsule(add(a, lift), add(b, lift), self.radius);
                    ([a, b], clear)
                })
                .collect();
            let first = chords
                .iter()
                .position(|&(_, clear)| !clear)
                .map_or(0, |i| i + 1);
            let mut band = Vec::new();
            let mut length = 0.0;
            for &([a, b], clear) in chords.iter().cycle().skip(first).take(chords.len()) {
                if clear {
                    band.push([a, b]);
                    length += distance(a, b);
                } else {
                    if length >= 2.0 * self.radius {
                        corridor.append(&mut band);
                    }
                    band.clear();
                    length = 0.0;
                }
            }
            if length >= 2.0 * self.radius {
                corridor.append(&mut band);
            }
        }
        corridor
    }

    fn finish_harmonic_wall(
        &mut self,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let mut refusal = None;
        for _ in 0..2 {
            let before = history.accepted;
            refusal = None;
            for i in self.solved_contour_order(walls) {
                let (intervals, _) = self.harmonic_intervals(&walls[i], true, None, 0.0);
                for points in intervals {
                    if history.finishing_leftovers {
                        refusal = self.finish_exact_wall_stretch(&points, history).or(refusal);
                        continue;
                    }
                    match self.cut_harmonic_interval(&points, true, false, true, history) {
                        Ok(stopped) => refusal = stopped.or(refusal),
                        Err(block) => refusal = Some(block),
                    }
                }
            }
            if before == history.accepted {
                break;
            }
        }
        // A tangent start can skip part of an interval, and a wall chord
        // can be illegal even when its swept disc would still touch stock.
        // Check the residual on the original wall, including those spans.
        let remaining = walls.iter().find_map(|wall| {
            wall.points
                .iter()
                .zip(wall.points.iter().cycle().skip(1))
                .find_map(|(&a, &b)| {
                    (!self.material.clear_capsule(a, b, self.radius)).then_some(Block {
                        at: lerp(a, b, 0.5),
                        reason: "stock remains on the exact wall after bounded tangent approaches",
                    })
                })
        });
        remaining.map(|block| refusal.unwrap_or(block))
    }

    fn cut_harmonic_corridor(&mut self, chords: &[[Point; 2]], history: &mut FrontHistory) {
        let mut rest = chords;
        while let Some(&[start, _]) = rest.first() {
            let end = rest
                .windows(2)
                .position(|pair| pair[0][1] != pair[1][0])
                .map_or(rest.len(), |i| i + 1);
            let band = &rest[..end];
            rest = &rest[end..];
            if band
                .iter()
                .all(|&[a, b]| self.material.clear_capsule(a, b, self.radius))
            {
                continue;
            }
            let tangent = unit(sub(band[0][1], start));
            for width in [1.1, 1.4] {
                let from = add(
                    add(start, scale(tangent, -1.5 * self.radius)),
                    scale(left(tangent), width * self.step),
                );
                if !self.pocket_link_clear(from, from) {
                    continue;
                }
                let lead = (distance(from, start) / (0.55 * self.spacing)).ceil() as usize;
                let mut chain = tangent_runup(from, tangent, start, tangent, lead);
                chain.extend(band.iter().map(|&[_, b]| b));
                let profile = std::rc::Rc::clone(&self.profile);
                let timer = profile.measure(Stage::Checks);
                let result = self.certify_harmonic(chain, Join::Lift(None), true, false, history);
                drop(timer);
                if let Ok(mut front) = result {
                    front.trial.wall_front_lead = Some(lead);
                    front.trial.wall_contour_start = Some(lead);
                    self.commit_harmonic(front, history);
                    break;
                }
            }
        }
    }

    fn clear_neck(&mut self, neck: Neck, history: &mut FrontHistory) {
        let mid = neck.midpoint();
        let axis = neck.axis();
        if self.material.clear_capsule(mid, mid, self.radius) {
            return;
        }
        // A loop needs at least two material cells of orbit radius.
        // A sub-threshold channel that cannot hold one receives a
        // straight ridge attempt from each already swept shoulder.
        let orbit = 0.5 * neck.width - WALL_MARGIN;
        for sign in [-1.0, 1.0] {
            let direction = scale(axis, sign);
            let from = add(mid, scale(direction, -1.5 * self.radius));
            let to = add(mid, scale(direction, self.spacing));
            if !self.pocket_link_clear(from, from) || !self.legal(from, to) {
                continue;
            }
            let n = (distance(from, to) / self.spacing).ceil() as usize;
            let chain = (0..=n)
                .map(|i| lerp(from, to, i as f64 / n as f64))
                .collect();
            if let Ok(front) = self.certify_harmonic(chain, Join::Lift(None), false, false, history)
            {
                self.commit_harmonic(front, history);
                return;
            }
        }
        if orbit >= 2.0 * self.material.pitch {
            for sign in [-1.0, 1.0] {
                let direction = scale(axis, sign);
                let shoulder = add(mid, scale(direction, -self.spacing));
                if !self.pocket_link_clear(shoulder, shoulder) {
                    continue;
                }
                let drift = (0.28 * self.step).min(orbit);
                if let Some(points) = fallback::trochoid(
                    &self.field,
                    shoulder,
                    direction,
                    orbit,
                    drift,
                    (self.spacing / drift).ceil() as usize + 1,
                    0.22 * orbit,
                    super::MAX_VERTICES,
                    sign,
                ) && let Ok(front) =
                    self.certify_harmonic(points, Join::Lift(None), false, false, history)
                {
                    self.commit_harmonic(front, history);
                    return;
                }
            }
        }
        let reason = if orbit < 2.0 * self.material.pitch {
            "no certified climb slot from a swept shoulder; the neck is narrower than the minimum trochoid"
        } else {
            "no certified climb slot from a swept shoulder"
        };
        self.field_notice("solved_field_neck_gap", mid, reason);
        if self.structural_leftovers() {
            self.stops.push(Block { at: mid, reason });
        }
    }

    fn harmonic_increment(
        &self,
        field: &RegionGrid,
        previous: &[Contour],
        phase: f64,
        trim: FrontTrim<'_>,
    ) -> f64 {
        let clear_here = |p: Point| self.field.sample_distance(p) > self.radius + self.step;
        let complement = field.complement(phase);
        let mut du = f64::INFINITY;
        for contour in previous {
            for pair in contour.points.windows(2).step_by(4) {
                let p = lerp(pair[0], pair[1], 0.5);
                let heading = unit(sub(pair[1], p));
                let ahead = add(p, scale(left(heading), -0.90 * self.step));
                if !trim.on_shoulder(p) || clear_here(ahead) {
                    continue;
                }
                // Integrate the field change across the target width. The
                // gradient at the predecessor alone overpredicts near a
                // converging shoulder where the potential flattens.
                let change = field.grid.sample_value(ahead) - field.grid.sample_value(p);
                if change > complement * MIN_PHASE_STEP {
                    du = du.min(change);
                }
            }
        }
        if !du.is_finite() {
            return 0.06;
        }
        let next = if field.stretch_neck {
            super::neck_search_phase((complement - du).max(super::MIN_COMPLEMENT))
        } else {
            phase + du
        };
        (next - phase).max(MIN_PHASE_STEP)
    }

    fn harmonic_coarse_width(&self, intervals: &[Vec<Point>]) -> f64 {
        intervals
            .iter()
            .flat_map(|points| points.windows(3).step_by(6))
            .map(|w| {
                let across = scale(left(unit(sub(w[2], w[0]))), -1.0);
                [1.6, 1.35, 1.1, 0.85, 0.60]
                    .into_iter()
                    .map(|fraction| self.step * fraction)
                    .find(|&width| {
                        self.material
                            .occupied(add(w[1], scale(across, self.radius - width)))
                    })
                    .unwrap_or(0.0)
            })
            .fold(0.0, f64::max)
    }

    fn respace_harmonic_shoulder(&self, contour: &Contour, trim: FrontTrim<'_>) -> Contour {
        let points = &contour.points;
        let n = points.len();
        let neighbor = |i: usize, d: isize| {
            if contour.closed {
                (i as isize + d).rem_euclid(n as isize) as usize
            } else {
                (i as isize + d).clamp(0, n as isize - 1) as usize
            }
        };
        let normals: Vec<_> = (0..n)
            .map(|i| left(unit(sub(points[neighbor(i, 2)], points[neighbor(i, -2)]))))
            .collect();
        let shifts: Vec<_> = points
            .iter()
            .zip(&normals)
            .map(|(&p, &normal)| {
                if !trim.on_shoulder(p)
                    || !self
                        .material
                        .occupied(add(p, scale(normal, 0.90 * self.step - self.radius)))
                {
                    return 0.0;
                }
                let heading = [normal[1], -normal[0]];
                let aim_bins = (self.aim / 6.0).ceil() as usize;
                [0.0, 0.18, 0.36, 0.60, 0.85, 1.15, 1.50]
                    .into_iter()
                    .map(|width| width * self.step)
                    .find(|&shift| {
                        let centre = add(p, scale(normal, shift));
                        self.angles[..self.angles.len() / 2]
                            .iter()
                            .skip(6)
                            .step_by(12)
                            .filter(|&&[cos, sin]| {
                                let radial = add(scale(heading, cos), scale(normal, sin));
                                self.material
                                    .occupied(add(centre, scale(radial, self.radius)))
                            })
                            .take(aim_bins + 1)
                            .count()
                            <= aim_bins
                    })
                    .unwrap_or(1.8 * self.step)
            })
            .collect();
        let points = points
            .iter()
            .zip(&normals)
            .enumerate()
            .map(|(i, (&p, &normal))| {
                let shift = (-8_isize..=8)
                    .map(|d| {
                        (shifts[neighbor(i, d)] - self.spacing * 0.27 * d.abs() as f64).max(0.0)
                    })
                    .fold(0.0, f64::max);
                add(p, scale(normal, shift))
            })
            .collect();
        Contour {
            points,
            closed: contour.closed,
        }
    }

    fn harmonic_intervals(
        &self,
        contour: &Contour,
        wall: bool,
        channel: Option<Neck>,
        floor: f64,
    ) -> (Vec<Vec<Point>>, f64) {
        self.harmonic_intervals_except(
            contour,
            wall,
            FrontTrim {
                channel,
                ..FrontTrim::default()
            },
            floor,
        )
    }

    fn harmonic_intervals_except(
        &self,
        contour: &Contour,
        wall: bool,
        trim: FrontTrim<'_>,
        floor: f64,
    ) -> (Vec<Vec<Point>>, f64) {
        let mut points = contour.points.clone();
        if points.len() < 3 {
            crate::plan::orientation_trace::trims(0.0, &[]);
            return (Vec::new(), 0.0);
        }
        if contour.closed {
            points.push(points[0]);
        }
        let chords: Vec<_> = points
            .windows(2)
            .map(|w| {
                let length = distance(w[0], w[1]);
                let heading = unit(sub(w[1], w[0]));
                let right = scale(left(heading), -1.0);
                let mid = lerp(w[0], w[1], 0.5);
                let probe = add(mid, scale(right, self.radius - floor));
                let above_floor = if wall {
                    !self.material.clear_capsule(w[0], w[1], self.radius)
                } else {
                    self.material.occupied(probe)
                };
                let loaded = above_floor
                    || (trim.keep_light_stock
                        && trim.channel.is_some_and(|neck| {
                            distance(neck.midpoint(), mid) < 4.0 * self.radius
                        })
                        && self.material.occupied(add(
                            mid,
                            scale(right, self.radius - 0.3 * self.material.pitch),
                        )));
                let outside_channel = trim.channel.is_none_or(|neck| {
                    ![w[0], mid, w[1]]
                        .into_iter()
                        .any(|p| neck.blocks(p, self.spacing))
                });
                let deferred = trim.corridor.iter().any(|&[a, b]| {
                    super::segment_distance(mid, a, b) <= self.step
                        && dot(unit(sub(b, a)), heading) > 0.9
                }) || trim.shoulder_wall.is_some_and(|[a, b]| {
                    let tangent = unit(sub(b, a));
                    let station = dot(sub(mid, a), tangent);
                    let width = dot(sub(mid, a), left(tangent));
                    (0.0..=distance(a, b)).contains(&station)
                        && (0.0..=self.step).contains(&width)
                        && dot(tangent, heading) > 0.85
                });
                (
                    length,
                    loaded,
                    outside_channel && trim.on_shoulder(mid) && !deferred && self.legal(w[0], w[1]),
                    above_floor,
                    if wall {
                        above_floor
                    } else {
                        self.material
                            .occupied(add(mid, scale(right, self.radius - 0.5 * floor)))
                    },
                )
            })
            .collect();
        let total: f64 = chords.iter().map(|c| c.0).sum();
        let loaded_len: f64 = chords.iter().filter(|c| c.3 && c.2).map(|c| c.0).sum();
        if contour.closed && loaded_len >= LAP_LOADED_SHARE * total && chords.iter().all(|c| c.2) {
            let intervals = vec![points];
            crate::plan::orientation_trace::trims(0.0, &intervals);
            return (intervals, 0.0);
        }

        // Group stock on the climb side before choosing an approach. Keep
        // each connected low-floor span with a loaded chord, including
        // spans across a closed seam.
        let count = chords.len();
        let mut keep = vec![false; count];
        let sweep = count * (1 + usize::from(contour.closed));
        for reverse in [false, true] {
            let mut cutting = false;
            for k in 0..sweep {
                let i = if reverse {
                    count - 1 - k % count
                } else {
                    k % count
                };
                let chord = chords[i];
                cutting = chord.2 && (chord.1 || (cutting && chord.4));
                keep[i] |= cutting;
            }
        }
        // Bridge short dropouts at the neck shoulders. Keep the broader
        // air breaks, and never bridge an illegal centre chord.
        let shoulder = trim.consolidate;
        let bay_trim = self.structural_leftovers() && trim.shoulder_wall.is_some();
        let feed_through = if shoulder {
            4.0 * self.radius
        } else if bay_trim || (wall && self.structural_leftovers()) {
            1.10 * self.radius
        } else {
            0.30 * self.radius
        };
        let major = keep.clone();
        for i in 0..count {
            if !major[i] || (i + 1 == count && !contour.closed) {
                continue;
            }
            let mut gap = Vec::new();
            let mut length = 0.0;
            for j in 1..count {
                if i + j >= count && !contour.closed {
                    break;
                }
                let k = (i + j) % count;
                if !chords[k].2 || length >= feed_through {
                    break;
                }
                if major[k] {
                    for k in gap {
                        keep[k] = true;
                    }
                    break;
                }
                gap.push(k);
                length += chords[k].0;
            }
        }
        let shift = if contour.closed {
            keep.iter().position(|&keep| !keep).unwrap_or(0)
        } else {
            0
        };
        if contour.closed {
            points.pop();
            points.rotate_left(shift);
            points.push(points[0]);
        }
        keep.rotate_left(shift);
        let mut intervals = Vec::new();
        let mut kept_mm = 0.0;
        let mut cursor = 0;
        while let Some(start) = (cursor..count).find(|&i| keep[i]) {
            let end = (start..count).find(|&i| !keep[i]).unwrap_or(count);
            cursor = end;
            let arc_mm: f64 = (start..end).map(|i| chords[(i + shift) % count].0).sum();
            let minimum = if shoulder {
                6.0 * self.radius
            } else if bay_trim {
                3.0 * self.spacing
            } else {
                self.spacing
            };
            if !wall && arc_mm < minimum {
                continue;
            }
            // The oriented contour puts material on the right. The longer
            // approach provides tangent landing room at its climb start.
            let mut a = start;
            let mut b = end;
            let runout = self.spacing;
            while a > 0
                && chords[(a - 1 + shift) % count].2
                && distance(points[a], points[start]) < 0.60 * self.radius
                && (a == start || !keep[a - 1])
            {
                a -= 1;
            }
            while b < count
                && chords[(b + shift) % count].2
                && distance(points[b], points[end]) < runout
                && !keep[b]
            {
                b += 1;
            }
            kept_mm += arc_mm;
            intervals.push(points[a..=b].to_vec());
        }
        let skipped = (total - kept_mm).max(0.0);
        crate::plan::orientation_trace::trims(skipped, &intervals);
        (intervals, skipped)
    }

    fn entry_circle(&self, core: Core) -> Option<Vec<Point>> {
        let current = self.current()?;
        let radial = sub(current, core.seed);
        if distance(current, core.seed) <= EPS {
            return None;
        }
        Some(
            (0..64)
                .map(|i| {
                    let (sin, cos) = (i as f64 * std::f64::consts::TAU / 64.0).sin_cos();
                    add(core.seed, add(scale(radial, cos), scale(left(radial), sin)))
                })
                .collect(),
        )
    }

    fn cut_harmonic_interval(
        &mut self,
        points: &[Point],
        wall: bool,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Result<Option<Block>, Block> {
        if self.structural_leftovers() && !self.front_removes_stock(points) {
            return Ok(None);
        }
        let (front, lead) =
            self.try_harmonic_interval(points, wall, finishing, allow_prefix, history)?;
        let stopped = front.stopped;
        self.probe_leftover_accept(front.contour_after(lead, points[0])?, history);
        self.commit_harmonic(front, history);
        Ok(stopped)
    }

    fn try_harmonic_interval(
        &mut self,
        points: &[Point],
        wall: bool,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Result<(CertifiedFront, usize), Block> {
        if points.len() < 2 {
            return Err(Block {
                at: points
                    .first()
                    .copied()
                    .or_else(|| self.current())
                    .unwrap_or_default(),
                reason: "harmonic contour has no chord",
            });
        }
        let structural = self.structural_leftovers() && !history.schedule_arrivals;
        let profile = std::rc::Rc::clone(&self.profile);
        let _timer = profile.measure(Stage::Checks);
        let end = points.len() - 1;
        let full = points.first() == points.last();
        let mut starts = Vec::new();
        if let (Some(from), Some(heading)) = (self.current(), self.heading()) {
            let target = points[0];
            let tangent = unit(sub(points[1], target));
            let shift = sub(target, from);
            let length = distance(from, target);
            if length >= self.spacing
                && length <= 2.0 * self.radius
                && dot(heading, unit(shift)) > 0.65
                && dot(heading, tangent) > 0.75
            {
                let chain = tangent_runup(
                    from,
                    heading,
                    target,
                    tangent,
                    (length / (self.spacing * 0.5)).ceil() as usize,
                );
                starts.push((0, chain, Join::Continue));
            }
        }
        let samples = if full {
            (end / 20).max(1)
        } else {
            (0.27 * self.radius / (0.55 * self.spacing)).ceil() as usize
        };
        let stop = if full {
            end
        } else {
            end.min((0.92 * self.radius / (0.55 * self.spacing)).ceil() as usize)
        };
        for i in (0..stop).step_by(samples) {
            let p = points[i];
            let tangent = unit(sub(points[i + 1], p));
            if history.finishing_leftovers {
                starts.extend(
                    self.leftover_tangent_starts(p, tangent)
                        .into_iter()
                        .map(|chain| (i, chain, Join::Lift(None))),
                );
            }
            if !full && self.pocket_link_clear(p, p) {
                starts.push((i, vec![p], Join::Lift(None)));
                if self.harmonic_arrival_known(p) {
                    break;
                }
            }
            if i == 0
                && !full
                && !wall
                && let Some((end, runup)) = self.harmonic_curved_runup(points)
            {
                starts.push((end, runup, Join::Lift(None)));
            }
            if !full || wall {
                if let Some(runup) = self.harmonic_predecessor_runup(p, tangent) {
                    starts.push((i, runup, Join::Lift(None)));
                    continue;
                }
                if let Some(runup) = self.harmonic_tangent_runup(p, tangent) {
                    starts.push((i, runup, Join::Lift(None)));
                    continue;
                }
                for width in [0.22, 0.45, 0.75, 1.1] {
                    let from = add(
                        add(p, scale(tangent, -self.radius)),
                        scale(left(tangent), width * self.step),
                    );
                    if !self.pocket_link_clear(from, from) {
                        continue;
                    }
                    let chain = tangent_runup(from, tangent, p, tangent, 12);
                    if chain.windows(2).all(|w| self.legal(w[0], w[1])) {
                        starts.push((i, chain, Join::Lift(None)));
                        break;
                    }
                }
            }
            for angle in [0.24, 0.42, 0.65, 0.92] {
                let lead = roll(p, tangent, self.radius, -angle, self.spacing * 0.55);
                if self.pocket_link_clear(lead[0], lead[0])
                    && lead.windows(2).all(|w| self.legal(w[0], w[1]))
                {
                    starts.push((i, lead, Join::Lift(None)));
                    break;
                }
            }
        }
        let current = self.current().unwrap_or(points[0]);
        let limit = self.aim * if finishing { 1.25 } else { 1.10 };
        if history.cutting_leftover {
            self.sync_leftover_clearance(history);
        }
        let mut starts: Vec<_> = starts
            .into_iter()
            .filter_map(|start| {
                let (i, lead, join) = &start;
                if history.cutting_leftover
                    && !matches!(join, Join::Continue)
                    && history
                        .clearance
                        .as_ref()
                        .is_some_and(|(_, stock)| !stock.clear_arrival(lead[0], self.level.depth))
                {
                    self.probe_leftover_refuse(
                        points,
                        Block {
                            at: lead[0],
                            reason: "arrival lacked a swept-stock certificate",
                        },
                        history,
                    );
                    return None;
                }
                let quality = self.coarse_harmonic_arrival(
                    lead,
                    points[*i + 1],
                    limit,
                    (!structural).then_some(&history.loaded),
                );
                let unproven_start =
                    !matches!(join, Join::Continue) && !self.harmonic_arrival_known(lead[0]);
                let unproven = usize::from(unproven_start);
                let rank = if structural {
                    (unproven, quality)
                } else {
                    (quality, unproven)
                };
                Some((rank, start))
            })
            .collect();
        starts.sort_by(|(quality_a, (i, a, _)), (quality_b, (j, b, _))| {
            quality_a.cmp(quality_b).then_with(|| {
                if full {
                    distance(a[0], current).total_cmp(&distance(b[0], current))
                } else {
                    i.cmp(j)
                }
            })
        });
        let mut failure = Block {
            at: points[0],
            reason: "no clear tangent start on trimmed harmonic front",
        };
        let mut attempts_left = if history.finishing_leftovers && !full {
            6
        } else {
            3
        };
        let mut respaced = false;
        for (_, (start, mut chain, join)) in starts {
            if attempts_left == 0 {
                break;
            }
            let lead = chain.len() - 1;
            if full {
                chain.extend((1..=end).map(|j| points[(start + j) % end]));
            } else {
                chain.extend_from_slice(&points[start + 1..]);
            }
            let mut correction = (attempts_left > 1
                && !respaced
                && !history.cutting_leftover
                && (finishing || history.finishing_leftovers)
                && !wall
                && !full)
                .then(|| chain.clone());
            attempts_left -= 1;
            let mut result = self.certify_harmonic(chain, join, finishing, allow_prefix, history);
            if let Err(block) = result
                && block.reason.contains("ceiling")
                && let Some(corrected) = correction.as_mut()
            {
                // Re-space only the cutting span, keeping the end of the
                // certified-entry candidate at the same station.
                let first = lead + 1;
                if corrected[first..]
                    .iter()
                    .any(|&p| distance(p, block.at) < 0.45 * self.radius)
                {
                    self.respace_harmonic_peak(&mut corrected[first..], block.at);
                    attempts_left -= 1;
                    respaced = true;
                    result = self.certify_harmonic(
                        std::mem::take(corrected),
                        join,
                        finishing,
                        allow_prefix,
                        history,
                    );
                }
            }
            match result {
                Ok(mut front) => {
                    let arc = match front.contour_after(lead, points[start]) {
                        Ok(arc) => arc,
                        Err(block) => {
                            failure = block;
                            continue;
                        }
                    };
                    if history.finishing_leftovers && !wall {
                        let arc_mm: f64 = arc.windows(2).map(|w| distance(w[0], w[1])).sum();
                        let requested_mm: f64 = points[start..]
                            .windows(2)
                            .map(|w| distance(w[0], w[1]))
                            .sum();
                        let short_prefix = front.stopped.is_some()
                            && arc_mm < (0.3 * self.radius).min(0.40 * requested_mm);
                        let core_loaded = front
                            .loaded_chords
                            .iter()
                            .any(|&[a, b]| arc.windows(2).any(|w| w == [a, b]));
                        if short_prefix || !core_loaded {
                            failure = front.stopped.unwrap_or(Block {
                                at: points[start],
                                reason: "lead reached no sustained loaded wall-to-wall arc",
                            });
                            continue;
                        }
                    }
                    front.trial.wall_front_lead = Some(lead);
                    if wall {
                        front.trial.wall_contour_start = Some(lead);
                    }
                    let stopped = front.stopped;
                    if let Some(block) = stopped {
                        self.probe_leftover_refuse(&points[start..], block, history);
                    }
                    return Ok((front, lead));
                }
                Err(block) => {
                    if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!(
                            "harmonic interval start={:?} refusal={:?} reason={}",
                            points[start], block.at, block.reason,
                        );
                    }
                    failure = block;
                }
            }
        }
        self.probe_leftover_refuse(points, failure, history);
        Err(failure)
    }

    fn respace_harmonic_peak(&self, points: &mut [Point], at: Point) {
        let original = points.to_vec();
        let collar = 0.45 * self.radius;
        let shift = self
            .profile
            .last_guard
            .get()
            .filter(|guard| guard.check == "engagement_deg")
            .map_or(0.10 * self.step, |guard| {
                let measured = guard.measured.to_radians().cos();
                let limit = guard.limit.to_radians().cos();
                (self.radius * (limit - measured) + 0.35 * self.material.pitch)
                    .clamp(0.035 * self.step, 0.16 * self.step)
            });
        for (i, p) in points.iter_mut().enumerate() {
            let t = (1.0 - distance(*p, at) / collar).max(0.0);
            let weight = t * t * (3.0 - 2.0 * t);
            let before = original[i.saturating_sub(1)];
            let after = original[(i + 1).min(original.len() - 1)];
            let inward = left(unit(sub(after, before)));
            *p = add(*p, scale(inward, weight * shift));
        }
    }

    fn harmonic_curved_runup(&self, points: &[Point]) -> Option<(usize, Vec<Point>)> {
        let mut lengths = vec![0.0];
        for w in points.windows(2) {
            lengths.push(lengths.last()? + distance(w[0], w[1]));
            if *lengths.last()? >= 1.35 * self.radius {
                break;
            }
        }
        let end = lengths.len() - 1;
        if end + 1 >= points.len() || lengths[end] < self.radius {
            return None;
        }
        let normal = |i: usize| left(unit(sub(points[i + 1], points[i.saturating_sub(1)])));
        for width in [0.33, 0.60, 0.90, 1.25] {
            let offset = width * self.step;
            let start = add(points[0], scale(normal(0), offset));
            if !self.pocket_link_clear(start, start) {
                continue;
            }
            let lead: Vec<_> = lengths
                .iter()
                .enumerate()
                .map(|(i, &length)| {
                    let t = length / lengths[end];
                    add(
                        points[i],
                        scale(normal(i), offset * (1.0 - t * t * (3.0 - 2.0 * t))),
                    )
                })
                .collect();
            if lead.windows(2).all(|w| self.legal(w[0], w[1])) {
                return Some((end, lead));
            }
        }
        None
    }

    fn coarse_harmonic_arrival(
        &self,
        lead: &[Point],
        first_cut: Point,
        limit: f64,
        loaded: Option<&CutChords>,
    ) -> usize {
        // Rank starts with six-degree samples. The ordinary chord replay
        // still evaluates every accepted start and its complete cut.
        lead.iter()
            .zip(lead.iter().skip(1).chain([&first_cut]))
            .step_by(2)
            .map(|(&a, &b)| {
                let heading = unit(sub(b, a));
                let p = lerp(a, b, 0.5);
                let mut sides = [0usize; 2];
                for (i, &[cos, sin]) in self.angles.iter().enumerate().skip(6).step_by(12) {
                    let radial = [
                        heading[0] * cos - heading[1] * sin,
                        heading[1] * cos + heading[0] * sin,
                    ];
                    if self.material.occupied(add(p, scale(radial, self.radius))) {
                        sides[usize::from(i >= self.angles.len() / 2)] += 1;
                    }
                }
                let crossing =
                    sides[0] > 0 && loaded.is_some_and(|cuts| cuts.crosses(a, b, self.step));
                let overload = (sides[0] * 6).saturating_sub(limit.ceil() as usize);
                usize::from(crossing) * 6 + sides[1] * 6 + overload
            })
            .max()
            .unwrap_or(0)
    }

    fn harmonic_tangent_runup(&self, target: Point, tangent: Point) -> Option<Vec<Point>> {
        for length in [
            self.spacing,
            self.radius * 0.35,
            self.radius * 0.65,
            self.radius,
        ] {
            let start = add(target, scale(tangent, -length));
            if self.pocket_link_clear(start, start) && self.legal(start, target) {
                let n = (length / (0.55 * self.spacing)).ceil() as usize;
                return Some(
                    (0..=n)
                        .map(|i| lerp(start, target, i as f64 / n as f64))
                        .collect(),
                );
            }
        }
        None
    }

    fn harmonic_arrival_known(&self, point: Point) -> bool {
        let Some(model) = crate::eval::posted_model() else {
            return false;
        };
        let depth = self.level.depth;
        let [x, y] = std::array::from_fn(|axis| {
            (model.blank_min[axis] - point[axis])
                .max(point[axis] - model.blank_max[axis])
                .max(0.0)
        });
        if x.hypot(y) >= self.radius + 0.0001 {
            return true;
        }
        depth + model.flute_length_mm > model.blank_max[2] + 0.0001
            && (self
                .cut_chords
                .near(point, 0.0, self.step)
                .any(|chord| chord.contains(&point))
                || (self.structural_leftovers()
                    && self.path.iter().enumerate().any(|(i, p)| {
                        p.kind.is_entry()
                            && p.xy() == point
                            && (p.z_chart_depth - depth).abs() < EPS
                            && self
                                .path
                                .get(i + 1)
                                .is_none_or(|next| !next.kind.is_entry())
                    })))
    }

    fn harmonic_predecessor_runup(&self, target: Point, tangent: Point) -> Option<Vec<Point>> {
        let mut candidates = Vec::new();
        for [a, b] in self.cut_chords.near(target, 2.0 * self.radius, self.step) {
            let direction = unit(sub(b, a));
            let ahead = sub(target, b);
            let length = distance(b, target);
            if length >= 0.55 * self.radius
                && length <= 2.0 * self.radius
                && dot(direction, tangent) > 0.75
                && dot(direction, ahead) >= 0.83 * length
                && dot(left(direction), ahead) <= 0.04
            {
                candidates.push((length, b, direction));
            }
        }
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (length, from, direction) in candidates.into_iter().take(12) {
            if !self.legal(from, from) {
                continue;
            }
            let n = (length / (0.55 * self.spacing)).ceil() as usize;
            let lead = tangent_runup(from, direction, target, tangent, n);
            if lead.windows(2).all(|w| self.legal(w[0], w[1])) {
                return Some(lead);
            }
        }
        None
    }

    fn certify_harmonic(
        &mut self,
        chain: Vec<Point>,
        join: Join,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Result<CertifiedFront, Block> {
        history.trials += 1;
        let saved = std::mem::take(&mut self.cut_chords);
        let result = self.replay_harmonic(
            &chain,
            join,
            finishing,
            allow_prefix,
            (!self.structural_leftovers() || history.schedule_arrivals).then_some(&history.loaded),
            &mut history.checks,
        );
        self.cut_chords = saved;
        result.and_then(|front| {
            if self.structural_leftovers()
                && !history.schedule_arrivals
                && !self.leftover_arrival_clear(&front.trial, history)
            {
                return Err(Block {
                    at: front.trial.chain[0],
                    reason: "arrival or initial clear link lacked a swept-stock certificate",
                });
            }
            if let Some(stopped) = front.stopped
                && history.accepted_prefixes.contains(&front.trial.chain)
            {
                return Err(stopped);
            }
            Ok(front)
        })
    }

    fn replay_harmonic(
        &mut self,
        chain: &[Point],
        join: Join,
        finishing: bool,
        allow_prefix: bool,
        loaded: Option<&CutChords>,
        checks: &mut usize,
    ) -> Result<CertifiedFront, Block> {
        self.profile.count(Work::CandidateTrials);
        let mut trial = Trial {
            chain: vec![chain[0]],
            lead: Vec::new(),
            return_link: Vec::new(),
            chord_bounds: Vec::new(),
            clear_chords: Vec::new(),
            join,
            material: self.material.clone(),
            engaged: 0.0,
            loaded: 0.0,
            work: 0.0,
            length: 0.0,
            finish: Vec::new(),
            blocked: None,
            corner: None,
            spiral: false,
            wall_contour_start: None,
            shape: Shape::Front,
            peak: 0.0,
            front: true,
            wall_front_lead: Some(0),
        };
        let prior = if matches!(join, Join::Continue) {
            self.path
                .iter()
                .rev()
                .find(|p| distance(p.xy(), chain[0]) > EPS)
                .map(|p| p.xy())
        } else {
            None
        };
        let mut loaded_chords = Vec::new();
        let mut stopped = None;
        for &to in &chain[1..] {
            let from = *trial.chain.last().unwrap();
            let previous_peak = std::mem::take(&mut trial.peak);
            *checks += 1;
            let crosses = loaded.is_some_and(|cuts| cuts.crosses(from, to, self.step));
            let prefix = (crosses && allow_prefix).then(|| trial.clone());
            let failure = match self.advance(&mut trial, to, prior, finishing) {
                Ok(()) if crosses && trial.peak > CROSSING_LOAD_DEG => {
                    let reason = "loaded harmonic chord crosses a committed loaded cut";
                    if let Some(prefix) = prefix {
                        trial = prefix;
                    } else {
                        return Err(Block { at: to, reason });
                    }
                    Some(reason)
                }
                Ok(()) => None,
                Err(reason) => Some(reason),
            };
            if let Some(reason) = failure {
                let block = Block { at: to, reason };
                let [engaged, travelled] =
                    if self.structural_leftovers() || self.field.enclosed_at(trial.chain[0]) {
                        [0.20 * self.radius, 0.35 * self.radius]
                    } else {
                        [self.radius, 2.0 * self.radius]
                    };
                if !allow_prefix || trial.engaged < engaged || trial.length < travelled {
                    return Err(block);
                }
                stopped = Some(block);
                break;
            }
            if trial.peak > CROSSING_LOAD_DEG {
                loaded_chords.push([from, to]);
            }
            trial.peak = trial.peak.max(previous_peak);
        }
        if trial.engaged < self.material.pitch || trial.length < 2.0 * self.material.pitch {
            return Err(Block {
                at: chain[0],
                reason: "harmonic interval had no sustained cutting",
            });
        }
        let added_finish: f64 = trial.finish.iter().map(|span| span.length_mm).sum();
        let added_cut: f64 = trial
            .chain
            .windows(2)
            .zip(&trial.clear_chords)
            .filter(|&(_, &clear)| !clear)
            .map(|(w, _)| distance(w[0], w[1]))
            .sum();
        if added_finish > 0.0 && self.finish_mm + added_finish >= 0.01 * (self.cut_mm + added_cut) {
            return Err(Block {
                at: trial.finish.last().unwrap().to,
                reason: "recorded finishing length would reach one percent",
            });
        }
        Ok(CertifiedFront {
            trial,
            loaded_chords,
            stopped,
        })
    }

    fn extend_cleanup_runout(&mut self, front: &mut CertifiedFront) {
        let chain = &front.trial.chain;
        let end = chain[chain.len() - 1];
        let heading = unit(sub(end, chain[chain.len() - 2]));
        for radius in [0.35 * self.radius, 0.60 * self.radius] {
            let turn = roll(
                end,
                heading,
                radius,
                std::f64::consts::FRAC_PI_2,
                self.spacing,
            );
            let clear = *turn.last().unwrap();
            if !self.pocket_link_clear(clear, clear)
                || !turn.windows(2).all(|w| self.legal(w[0], w[1]))
            {
                continue;
            }
            let mut trial = front.trial.clone();
            let committed = std::mem::take(&mut self.cut_chords);
            let safe = turn[1..]
                .iter()
                .all(|&p| self.advance(&mut trial, p, None, false).is_ok());
            self.cut_chords = committed;
            if safe {
                front.trial = trial;
                break;
            }
        }
    }

    fn commit_harmonic(&mut self, mut front: CertifiedFront, history: &mut FrontHistory) {
        if front.stopped.is_some() {
            history.accepted_prefixes.push(front.trial.chain.clone());
        }
        let family = if front.trial.wall_contour_start.is_some() || history.wall_bands {
            PassFamily::WallOffset
        } else if front.trial.spiral {
            PassFamily::SpiralToOffset
        } else if history.cutting_leftover {
            PassFamily::LeftoverArc
        } else {
            PassFamily::OffsetRing
        };
        if history.cutting_leftover {
            self.extend_cleanup_runout(&mut front);
            if !history.cleanup_return.is_empty() && matches!(front.trial.join, Join::Lift(None)) {
                self.sync_leftover_clearance(history);
                if let Some(mut route) =
                    self.leftover_return(front.trial.chain[0], front.trial.chain[1], history)
                {
                    self.probe_leftover_return(self.current().unwrap(), &route, history);
                    route.pop();
                    front.trial.return_link = route;
                    front.trial.join = Join::Down;
                }
            }
            history.cleanup_return.clone_from(&front.trial.chain);
        }
        self.commit_as(front.trial, family);
        history.accepted += 1;
        if !self.structural_leftovers() || history.schedule_arrivals {
            for [a, b] in front.loaded_chords {
                history.loaded.insert(a, b, self.step);
            }
        }
    }
}
