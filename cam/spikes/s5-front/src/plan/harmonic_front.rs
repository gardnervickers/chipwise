//! Stock-loaded intervals and gradient-based spacing for harmonic fronts.

use crate::section::{PassFamily, Point};

use super::{
    ArcLength, Core, Join, Neck, Planner, Progress, RegionGrid, Stage, WALL_MARGIN, WallRegion,
    Work, add, align_at_seam, area, distance, dot, left, lerp, prepare, scale, sub, unit,
};
use crate::plan::{
    Block, EPS, Shape, Trial,
    contour::{Contour, tangent_runup},
    fallback,
    geometry::CutChords,
    motion::roll,
};

const MAX_FRONT_LEVELS: usize = 64;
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
    trials: usize,
    checks: usize,
    accepted: usize,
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
        let exact_wall = WallRegion::new(self, index).parallel_boundary(WALL_MARGIN);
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
        let mut phase = 0.0;
        let mut previous: Vec<Contour> = Vec::new();
        let mut previous_lap: Option<Vec<Point>> = None;
        let mut recent_step: f64 = 0.12;
        let mut history = FrontHistory {
            loaded: self.cut_chords.clone(),
            ..FrontHistory::default()
        };
        let first_pass = self.pass_tags.len();
        if open && field.channel.is_some() {
            progress.advanced = self.clear_thin_wall(&exact_wall, &mut history);
        }
        let trace = std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some();
        for _ in 0..MAX_FRONT_LEVELS {
            let mut increment = if phase == 0.0 && core.is_some() {
                0.12
            } else {
                self.harmonic_increment(field, &previous, phase)
                    .min(2.2 * recent_step)
            };
            let mut advanced = false;
            for attempt in 0..MAX_LEVEL_TRIALS {
                let next = if attempt + 1 == MAX_LEVEL_TRIALS && phase > 0.90 {
                    field.wall_limit
                } else {
                    (phase + increment).min(field.wall_limit)
                };
                if next <= phase {
                    break;
                }
                let wall = next == field.wall_limit;
                progress.rung_trials += 1;
                progress.contour_values += 1;
                self.profile.count(Work::ContourTraces);
                let contours = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    let paths = if wall {
                        exact_wall.clone()
                    } else {
                        field.contours(next, open, core.map(|entry| entry.seed))
                    };
                    paths
                        .into_iter()
                        .filter_map(|c| prepare(c, 0.55 * self.spacing, wall))
                        .collect::<Vec<_>>()
                };
                let before = self.pass_tags.len();
                let mut lap = None;
                let mut trimmed = 0.0;
                let mut refusal = None;
                for i in self.solved_contour_order(&contours) {
                    let contour = &contours[i];
                    let (intervals, skipped) =
                        self.harmonic_intervals(contour, wall, field.channel);
                    let coarse = self.harmonic_coarse_width(&intervals);
                    if attempt == 0 && !wall && coarse > 1.35 * self.step {
                        refusal = Some(Block {
                            at: contour.points[0],
                            reason: "coarse radial sample exceeded the target step",
                        });
                        continue;
                    }
                    trimmed += skipped;
                    let full = contour.closed
                        && intervals.len() == 1
                        && intervals[0].first() == intervals[0].last();
                    if !wall
                        && let Some(entry) = core
                        && (full || self.pass_tags.len() == first_pass)
                    {
                        let circle = (progress.rungs == 0)
                            .then(|| self.entry_circle(entry))
                            .flatten();
                        if let Some(prior) = previous_lap.as_ref().or(circle.as_ref())
                            && let Some((chain, aligned)) =
                                self.harmonic_blend(prior, &contour.points, entry)
                        {
                            match self.certify_harmonic(
                                chain,
                                Join::Continue,
                                next > 0.95,
                                false,
                                &mut history,
                            ) {
                                Ok(mut front) => {
                                    front.trial.spiral = front.stopped.is_none();
                                    if front.trial.spiral {
                                        lap = Some(aligned);
                                    }
                                    refusal = front.stopped;
                                    self.commit_harmonic(front, &mut history);
                                    continue;
                                }
                                Err(block) => refusal = Some(block),
                            }
                        }
                    }
                    if trace && let Some(block) = refusal {
                        eprintln!(
                            "harmonic spiral refused near {:?}: {}",
                            block.at, block.reason
                        );
                    }
                    for points in intervals {
                        match self.cut_harmonic_interval(
                            &points,
                            wall,
                            wall || next > 0.72,
                            wall,
                            &mut history,
                        ) {
                            Ok(stopped) => {
                                refusal = stopped.or(refusal);
                                if full && stopped.is_none() {
                                    lap = Some(points[..points.len() - 1].to_vec());
                                }
                            }
                            Err(block) => refusal = Some(block),
                        }
                    }
                }
                let passes = self.pass_tags.len() - before;
                if trace {
                    eprintln!(
                        "harmonic region={index} phase={phase:.8}->{next:.8} attempt={attempt} contours={} passes={passes} trimmed={trimmed:.2} refusal={:?}",
                        contours.len(),
                        refusal.map(|b| (b.at, b.reason))
                    );
                }
                if passes > 0 || (wall && refusal.is_none()) {
                    progress.advanced |= passes > 0;
                    progress.rungs += 1;
                    progress.trimmed_mm += trimmed;
                    recent_step = next - phase;
                    phase = next;
                    progress.phase = 1.0 - field.complement(next);
                    progress.complement = Some(field.complement(next));
                    if wall {
                        progress.wall_branches += passes;
                        progress.complete = refusal.is_none();
                    }
                    previous = contours;
                    previous_lap = lap;
                    advanced = true;
                    break;
                }
                if refusal.is_some() || contours.is_empty() {
                    let reroute = refusal.is_some_and(|block| block.reason.contains("crosses"));
                    increment = (next - phase) * if reroute && attempt == 1 { 1.5 } else { 0.55 };
                } else {
                    // The predicted front is still in air or inside the entry
                    // footprint. Advance without spending a chord replay.
                    increment *= if core.is_some() { 1.35 } else { 2.0 };
                    if attempt + 1 == MAX_LEVEL_TRIALS && !wall {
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
        if !progress.complete {
            self.field_notice(
                "solved_field_blocked",
                self.current().unwrap_or(at),
                "bounded harmonic front selection stopped before completing the wall",
            );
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

    fn clear_thin_wall(&mut self, walls: &[Contour], history: &mut FrontHistory) -> bool {
        let mut candidates = Vec::new();
        for wall in walls {
            let mut points = Vec::new();
            for (&a, &b) in wall.points.iter().zip(wall.points.iter().cycle().skip(1)) {
                let n = (distance(a, b) / (0.55 * self.spacing)).ceil() as usize;
                points.extend((0..n).map(|i| lerp(a, b, i as f64 / n as f64)));
            }
            if points.len() < 3 {
                continue;
            }
            let mut narrow: Vec<_> = points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .map(|(&a, &b)| {
                    let right = scale(left(unit(sub(b, a))), -1.0);
                    let mid = lerp(a, b, 0.5);
                    let max_step = self.step;
                    !self
                        .material
                        .occupied(add(mid, scale(right, self.radius - max_step)))
                })
                .collect();
            let Some(wide) = narrow.iter().position(|&fits| !fits) else {
                continue;
            };
            let shift = (wide + 1) % points.len();
            points.rotate_left(shift);
            narrow.rotate_left(shift);
            points.push(points[0]);
            let mut cursor = 0;
            while let Some(start) = (cursor..narrow.len()).find(|&i| narrow[i]) {
                let end = (start..narrow.len())
                    .find(|&i| !narrow[i])
                    .unwrap_or(narrow.len());
                cursor = end;
                let length: f64 = points[start..=end]
                    .windows(2)
                    .map(|w| distance(w[0], w[1]))
                    .sum();
                if length > 4.0 * self.radius {
                    candidates.push((length, points[start..=end].to_vec()));
                }
            }
        }
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, points) in candidates.into_iter().take(2) {
            if self
                .cut_harmonic_interval(&points, true, true, false, history)
                .is_ok()
            {
                self.field_notice(
                    "solved_field_thin_wall",
                    points[0],
                    "one wall sweep cleared the one-step side corridor before opening the bay",
                );
                return true;
            }
        }
        false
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
        self.field_notice(
            "solved_field_neck_gap",
            mid,
            if orbit < 2.0 * self.material.pitch {
                "no certified climb slot from a swept shoulder; the neck is narrower than the minimum trochoid"
            } else {
                "no certified climb slot from a swept shoulder"
            },
        );
    }

    fn harmonic_increment(&self, field: &RegionGrid, previous: &[Contour], phase: f64) -> f64 {
        let clear_here = |p: Point| self.field.sample_distance(p) > self.radius + self.step;
        let mut gradient = f64::INFINITY;
        for contour in previous {
            for pair in contour.points.windows(2).step_by(4) {
                let p = pair[0];
                let heading = unit(sub(pair[1], p));
                let ahead = add(p, scale(left(heading), -self.step));
                if clear_here(ahead) {
                    continue;
                }
                let g = field.grid.gradient(p);
                let length = g[0].hypot(g[1]);
                if length > MIN_PHASE_STEP {
                    gradient = gradient.min(length);
                }
            }
        }
        if !gradient.is_finite() {
            return 0.06;
        }
        let du = 0.90 * self.step * gradient;
        let next = if field.stretch_neck {
            super::neck_search_phase((field.complement(phase) - du).max(super::MIN_COMPLEMENT))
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

    fn harmonic_intervals(
        &self,
        contour: &Contour,
        wall: bool,
        channel: Option<Neck>,
    ) -> (Vec<Vec<Point>>, f64) {
        let mut points = contour.points.clone();
        if points.len() < 3 {
            return (Vec::new(), 0.0);
        }
        if contour.closed {
            points.push(points[0]);
        }
        let floor = if wall {
            self.material.pitch * 0.35
        } else {
            GAP_FLOOR_SHARE * self.step
        };
        let chords: Vec<_> = points
            .windows(2)
            .map(|w| {
                let length = distance(w[0], w[1]);
                let right = scale(left(unit(sub(w[1], w[0]))), -1.0);
                let mid = lerp(w[0], w[1], 0.5);
                let probe = add(mid, scale(right, self.radius - floor));
                let loaded = self.material.occupied(probe);
                let outside_channel = channel.is_none_or(|neck| {
                    ![w[0], mid, w[1]]
                        .into_iter()
                        .any(|p| neck.blocks(p, self.spacing))
                });
                (length, loaded, outside_channel && self.legal(w[0], w[1]))
            })
            .collect();
        let total: f64 = chords.iter().map(|c| c.0).sum();
        let loaded_len: f64 = chords.iter().filter(|c| c.1 && c.2).map(|c| c.0).sum();
        if contour.closed && loaded_len >= LAP_LOADED_SHARE * total && chords.iter().all(|c| c.2) {
            return (vec![points], 0.0);
        }

        // Merge interruptions shorter than two tangent extensions, then
        // rotate a loop into the deepest air span before extracting arcs.
        let mut keep: Vec<_> = chords.iter().map(|c| c.1 && c.2).collect();
        let count = keep.len();
        let feed_through = 0.30 * self.radius;
        for i in 0..count {
            if !keep[i] || (i + 1 == count && !contour.closed) {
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
                if keep[k] {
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
            if arc_mm < self.spacing {
                continue;
            }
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
        (intervals, (total - kept_mm).max(0.0))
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

    fn harmonic_blend(
        &self,
        prior: &[Point],
        target: &[Point],
        core: Core,
    ) -> Option<(Vec<Point>, Vec<Point>)> {
        let current = self.current()?;
        let seam = unit(sub(current, core.seed));
        let next = align_at_seam(target, core.seed, seam)?;
        let mut from = prior.to_vec();
        let i = (0..from.len())
            .min_by(|&a, &b| distance(from[a], current).total_cmp(&distance(from[b], current)))?;
        from.rotate_left(i);
        if area(&from) * area(&next) <= 0.0 {
            return None;
        }
        let stations = from.len().max(next.len());
        let from = ArcLength::new(&from);
        let to = ArcLength::new(&next);
        let mut chain = vec![current];
        for i in 1..=stations {
            let t = i as f64 / stations as f64;
            let k = (t / 0.38).min(1.0);
            chain.push(lerp(from.at(t), to.at(t), k * k * (3.0 - 2.0 * k)));
        }
        (dot(self.heading()?, unit(sub(chain[1], current))) > 0.98).then_some((chain, next))
    }

    fn cut_harmonic_interval(
        &mut self,
        points: &[Point],
        wall: bool,
        finishing: bool,
        allow_prefix: bool,
        history: &mut FrontHistory,
    ) -> Result<Option<Block>, Block> {
        let profile = std::rc::Rc::clone(&self.profile);
        let timer = profile.measure(Stage::Checks);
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
            if !full && self.pocket_link_clear(p, p) {
                starts.push((i, vec![p], Join::Lift(None)));
                break;
            }
            if !full {
                if let Some(runup) = self.harmonic_tangent_runup(p, tangent) {
                    starts.push((i, runup, Join::Lift(None)));
                    continue;
                }
                if let Some(runup) = self.harmonic_predecessor_runup(p, tangent) {
                    starts.push((i, runup, Join::Lift(None)));
                    continue;
                }
                for width in [0.22, 0.45, 0.75] {
                    let from = add(
                        add(p, scale(tangent, -0.7 * self.radius)),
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
        if full {
            starts.sort_by(|a, b| {
                let current = self.current().unwrap_or(points[0]);
                distance(a.1[0], current).total_cmp(&distance(b.1[0], current))
            });
        }
        let mut failure = Block {
            at: points[0],
            reason: "no clear tangent start on trimmed harmonic front",
        };
        for (start, mut chain, join) in starts.into_iter().take(4) {
            let lead = chain.len() - 1;
            if full {
                chain.extend((1..=end).map(|j| points[(start + j) % end]));
            } else {
                chain.extend_from_slice(&points[start + 1..]);
            }
            match self.certify_harmonic(chain, join, finishing, allow_prefix, history) {
                Ok(mut front) => {
                    front.trial.wall_front_lead = Some(lead);
                    if wall {
                        front.trial.wall_contour_start = Some(lead);
                    }
                    let stopped = front.stopped;
                    drop(timer);
                    self.commit_harmonic(front, history);
                    return Ok(stopped);
                }
                Err(block) => {
                    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!(
                            "harmonic interval start={:?} refusal={:?} reason={}",
                            points[start], block.at, block.reason,
                        );
                    }
                    failure = block;
                }
            }
        }
        Err(failure)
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

    fn harmonic_predecessor_runup(&self, target: Point, tangent: Point) -> Option<Vec<Point>> {
        let mut candidates = Vec::new();
        for [a, b] in self.cut_chords.near(target, self.radius, self.step) {
            let direction = unit(sub(b, a));
            let ahead = sub(target, b);
            let length = distance(b, target);
            if length >= 1.5 * self.spacing
                && length <= self.radius
                && dot(direction, tangent) > 0.83
                && dot(direction, ahead) >= 0.75 * length
                && dot(left(direction), ahead) <= 0.04
            {
                candidates.push((length, b, direction));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (length, from, direction) in candidates.into_iter().take(12) {
            for shift in [0.12, 0.30, 0.0] {
                let start = add(from, scale(left(direction), shift));
                if !self.pocket_link_clear(start, start) {
                    continue;
                }
                let n = (length / (0.55 * self.spacing)).ceil() as usize;
                let lead = tangent_runup(start, direction, target, tangent, n);
                if lead.windows(2).all(|w| self.legal(w[0], w[1])) {
                    return Some(lead);
                }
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
        // Reuse the ordinary live-stock advance for geometry, climb and
        // engagement. Give it the committed loaded-chord index for this
        // region. The ordinary index still serves linking and fallback.
        history.trials += 1;
        std::mem::swap(&mut self.cut_chords, &mut history.loaded);
        let result =
            self.replay_harmonic(&chain, join, finishing, allow_prefix, &mut history.checks);
        std::mem::swap(&mut self.cut_chords, &mut history.loaded);
        result
    }

    fn replay_harmonic(
        &mut self,
        chain: &[Point],
        join: Join,
        finishing: bool,
        allow_prefix: bool,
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
            if let Err(reason) = self.advance(&mut trial, to, prior, finishing) {
                let mut failure = Some(reason);
                if reason == "candidate crosses a committed cut outside a swept-clear link" {
                    // Replay just this chord to measure the load. Preserve a
                    // prefix only if it still ends before the rejected chord.
                    let saved = std::mem::take(&mut self.cut_chords);
                    *checks += 1;
                    failure = match self.advance(&mut trial, to, prior, finishing) {
                        Ok(()) if trial.peak <= CROSSING_LOAD_DEG => None,
                        Ok(()) => {
                            self.cut_chords = saved;
                            return Err(Block {
                                at: to,
                                reason: "loaded harmonic chord crosses a committed loaded cut",
                            });
                        }
                        Err(reason) => Some(reason),
                    };
                    self.cut_chords = saved;
                }
                if let Some(reason) = failure {
                    let block = Block { at: to, reason };
                    if !allow_prefix
                        || trial.engaged < self.radius
                        || trial.length < 2.0 * self.radius
                    {
                        return Err(block);
                    }
                    stopped = Some(block);
                    break;
                }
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

    fn commit_harmonic(&mut self, front: CertifiedFront, history: &mut FrontHistory) {
        self.commit_as(front.trial, PassFamily::OffsetRing);
        history.accepted += 1;
        for [a, b] in front.loaded_chords {
            history.loaded.insert(a, b, self.step);
        }
    }
}
