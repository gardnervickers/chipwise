//! Ordered offsets of the protected-side centre boundary.
use std::f64::consts::{PI, TAU};

pub(super) mod field;

use field::{DistanceGrid, WallRegion};

use crate::section::{PassFamily, Point, bounds};

use super::{
    Block, EPS, Join, MAX_PASSES, MAX_VERTICES, Notice, Planner, Shape, Stage, Trial, Work,
    contour::{Contour, tangent_runup},
    fronts_pde::area,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    motion::roll,
    pocket::{align_at_seam, contains},
    ring::LAP_LOADED_LENGTH,
    ring::round_wall_notches,
};

const WALL_MARGIN: f64 = 0.025;
const MAX_INTERVALS: usize = 64;

#[derive(Clone, Copy)]
pub(super) struct Core {
    pub(super) seed: Point,
    pub(super) radius: f64,
}

enum CoreHandoff {
    Unreached,
    Blocked,
    Complete,
}

impl Planner<'_> {
    pub(super) fn reachable_planning_cells(&self) -> usize {
        self.field
            .remaining
            .iter()
            .enumerate()
            .filter(|&(i, &stock)| {
                stock && self.field.can_reach(self.field.index_point(i), self.radius)
            })
            .count()
    }

    pub(super) fn finish_wall_distance_residue(&mut self) {
        if self.front_mode.inspect_incomplete
            && matches!(self.front_mode.solved, Some(super::Equation::Laplace))
            && !self.wall_regions.iter().any(|region| region.open)
        {
            // Field-owned exterior regions report their remaining stock
            // directly. There is no distance-ladder exterior to clean up.
            return;
        }
        if self.level.section.local_refinement
            || (!self.wall_regions.iter().any(|r| r.open)
                && !self
                    .solved_complete
                    .iter()
                    .any(|&i| WallRegion::new(self, i).open))
        {
            return;
        }
        let trigger = (self.radius / self.field.pitch).powi(2) as usize;
        let mut counts = vec![0; self.components];
        let mut open = vec![false; self.components];
        for (i, &region) in self.labels.iter().enumerate() {
            if region == usize::MAX {
                continue;
            }
            let p = self.field.index_point(i);
            if self.field.remaining[i] && self.field.can_reach(p, self.radius) {
                counts[region] += 1;
            }
            open[region] |= self.field.near_open(p, self.radius);
        }
        for region in self.stock_region_order() {
            if open[region]
                && counts[region] >= trigger
                && self
                    .material
                    .residue_points()
                    .filter(|&p| {
                        self.field.cell(p).is_some_and(|i| self.labels[i] == region)
                            && self.field.can_reach(p, self.radius)
                    })
                    .take((self.radius / self.material.pitch).powi(2) as usize)
                    .count()
                    >= (self.radius / self.material.pitch).powi(2) as usize
            {
                let first = self.path.len();
                self.fallbacks.push(Notice {
                    kind:"wall_distance_residue_fallback",
                    location:self.current().unwrap_or(self.field.origin),
                    reason:"a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder",
                });
                self.clear_component_with_budget(region, 6, 6);
                if self.path.len() > first {
                    self.record_pocket_exception(first,&[crate::section::ExceptionKind::Family],
                        "A reachable exterior patch required checked residual-stock fronts after the wall-distance family.");
                }
            }
        }
    }

    pub(super) fn wall_distance_needs_exterior_fallback(&self) -> bool {
        let region = self.wall_regions.iter().find(|r| r.open).unwrap();
        let fragmented = self.pass_tags.len() > region.rungs
            || self.fallbacks.iter().any(|n| {
                n.kind == "wall_distance_subdivision" || n.kind == "wall_distance_blocked"
            });
        fragmented
            || self
                .field
                .remaining
                .iter()
                .enumerate()
                .filter(|&(i, &stock)| {
                    stock && self.field.can_reach(self.field.index_point(i), self.radius)
                })
                .take(4)
                .count()
                == 4
    }

    pub(super) fn pocket_residue_samples(&self, index: usize, stop: usize) -> usize {
        let ring = &self.level.section.centre_domain_polylines[index];
        let (lo, hi) = bounds(std::slice::from_ref(ring)).unwrap();
        let pad = self.radius;
        self.field
            .remaining
            .iter()
            .enumerate()
            .filter(|&(i, &stock)| {
                if !stock {
                    return false;
                }
                let p = self.field.index_point(i);
                (0..2).all(|axis| p[axis] >= lo[axis] - pad && p[axis] <= hi[axis] + pad)
                    && (contains(ring, p)
                        || ring
                            .iter()
                            .copied()
                            .zip(ring.iter().copied().cycle().skip(1))
                            .any(|(a, b)| segment_distance(p, a, b) <= pad))
            })
            .take(stop)
            .count()
    }

    pub(super) fn clear_remaining_wall_regions(&mut self) {
        for (index, ring) in self
            .level
            .section
            .centre_domain_polylines
            .iter()
            .enumerate()
        {
            if area(ring) > 0.0
                && !self.wall_regions.iter().any(|r| r.region == index)
                && !self.solved_complete.contains(&index)
            {
                self.clear_wall_distance(index, None);
            }
        }
    }

    pub(super) fn clear_wall_distance(&mut self, region_index: usize, mut core: Option<Core>) {
        let region = WallRegion::new(self, region_index);
        let grid = {
            let _timer = self.profile.measure(Stage::Fields);
            DistanceGrid::new(self, &region)
        };
        let Some(grid) = grid else { return };
        let limit = self.step * 0.85;
        let width = (grid.loaded_width
            + if region.open {
                self.field.pitch * 0.20
            } else {
                0.0
            })
        .max(WALL_MARGIN);
        let count = (width / limit).ceil() as usize;
        if count > MAX_PASSES {
            self.fallbacks.push(Notice {
                kind: "wall_distance_budget",
                location: region.outer[0],
                reason: "region exceeds the distance rung budget",
            });
            return;
        }
        let step = width / count.max(1) as f64;
        self.wall_regions.push(super::WallStats {
            region: region_index,
            open: region.open,
            width_mm: width,
            stepover_mm: step,
            rungs: count + 1,
        });
        let mut previous = width + step;
        for rung in (0..=count).rev() {
            let d = (rung as f64 * step).max(WALL_MARGIN);
            if region.open {
                self.cut_open_rung(&grid, &region, previous, d, rung == 0, 3);
            } else if !self.cut_wall_rung(&grid, &region, d, rung == 0, &mut core, step) {
                break;
            }
            previous = d;
        }
    }

    fn cut_open_rung(
        &mut self,
        grid: &DistanceGrid,
        region: &WallRegion<'_>,
        previous: f64,
        d: f64,
        wall: bool,
        remaining: usize,
    ) {
        let checkpoint = (remaining > 0).then(|| RungCheckpoint::save(self));
        let stop = self.stops.len();
        self.cut_wall_rung(grid, region, d, wall, &mut None, 0.0);
        if let Some(checkpoint) = checkpoint
            && let Some(block) = self.stops[stop..].iter().find(|b| {
                matches!(
                    b.reason,
                    "engagement above normal ceiling"
                        | "engagement above finishing ceiling"
                        | "material intercepted on the left"
                )
            })
            && previous - d >= self.material.pitch * 2.0
        {
            let at = block.at;
            checkpoint.restore(self);
            let mid = 0.5 * (previous + d);
            self.fallbacks.push(Notice {
                kind: "wall_distance_subdivision",
                location: at,
                reason: "a checked intermediate level of the same field reduced advance at a blocked loaded front",
            });
            self.cut_open_rung(grid, region, previous, mid, false, remaining - 1);
            self.cut_open_rung(grid, region, mid, d, wall, remaining - 1);
        }
    }

    fn cut_wall_rung(
        &mut self,
        grid: &DistanceGrid,
        region: &WallRegion<'_>,
        d: f64,
        wall: bool,
        core: &mut Option<Core>,
        step: f64,
    ) -> bool {
        let paths = {
            let _timer = self.profile.measure(Stage::Tracing);
            self.profile.count(Work::ContourTraces);
            if d < self.field.pitch {
                region.parallel_boundary(d)
            } else {
                grid.contours(self, d)
            }
        };
        let mut routes = paths
            .into_iter()
            .filter_map(|c| self.prepare_wall_front(c, d))
            .collect::<Vec<_>>();
        if let Some(core) = &core {
            routes.sort_by_key(|(c, _)| !(c.closed && contains(&c.points, core.seed)));
        }
        for (path, fillets) in routes.into_iter().take(MAX_INTERVALS) {
            if let Some(seed) = &core {
                if path.closed && contains(&path.points, seed.seed) {
                    match self.enter_wall_core(seed, &path, step, wall) {
                        CoreHandoff::Unreached => {}
                        CoreHandoff::Blocked => return false,
                        CoreHandoff::Complete => {
                            *core = None;
                            self.record_fillets(&fillets);
                        }
                    }
                }
                continue;
            }
            self.cut_distance_front(path, wall, &fillets);
        }
        true
    }

    fn prepare_wall_front(&self, c: Contour, d: f64) -> Option<(Contour, Vec<Point>)> {
        let mut c = c.resample(self.spacing * 0.5, MAX_VERTICES)?;
        if d >= self.field.pitch {
            c.smooth(2);
        }
        if c.closed {
            let n = c.points.len();
            let seam = (0..n).min_by(|&a, &b| {
                let k = |i| {
                    super::contour::signed_curvature(
                        c.points[(i + n - 1) % n],
                        c.points[i],
                        c.points[(i + 1) % n],
                    )
                    .abs()
                };
                k(a).total_cmp(&k(b))
            })?;
            c.points.rotate_left(seam);
        }
        let fillets = round_wall_notches(&mut c.points, self.radius * 0.55, self.spacing * 0.45);
        Some((c, fillets))
    }

    fn enter_wall_core(
        &mut self,
        core: &Core,
        contour: &Contour,
        step: f64,
        wall: bool,
    ) -> CoreHandoff {
        let current = self.current().unwrap();
        let seam = unit(sub(current, core.seed));
        let near = contour
            .points
            .iter()
            .copied()
            .zip(contour.points.iter().copied().cycle().skip(1))
            .map(|(a, b)| segment_distance(core.seed, a, b))
            .fold(f64::INFINITY, f64::min);
        if near + self.material.pitch < core.radius {
            return CoreHandoff::Unreached;
        }
        let n = contour.points.len().max(144);
        let rays = (0..n)
            .map(|i| {
                let angle = TAU * i as f64 / n as f64;
                add(scale(seam, angle.cos()), scale(left(seam), angle.sin()))
            })
            .collect::<Vec<_>>();
        let outline = rays
            .iter()
            .map(|&ray| {
                let across = left(ray);
                contour
                    .points
                    .iter()
                    .zip(contour.points.iter().cycle().skip(1))
                    .filter_map(|(&a, &b)| {
                        let da = dot(sub(a, core.seed), across);
                        let db = dot(sub(b, core.seed), across);
                        ((da <= 0.0) != (db <= 0.0))
                            .then(|| dot(sub(lerp(a, b, da / (da - db)), core.seed), ray))
                            .filter(|&d| d > EPS)
                    })
                    .min_by(f64::total_cmp)
            })
            .collect::<Option<Vec<_>>>();
        let Some(mut outline) = outline else {
            return CoreHandoff::Unreached;
        };
        // A ray may see a distant tip just after it clears the side of
        // a nearer wall. Bound the change between stations on both sides
        // of that visibility transition before interpolating the spiral.
        let rise = 2.1 * self.radius * TAU / n as f64;
        for i in 1..=2 * n {
            let a = (i - 1) % n;
            let b = i % n;
            outline[b] = outline[b].min(outline[a] + rise);
        }
        for i in (0..2 * n).rev() {
            let a = (i + 1) % n;
            let b = i % n;
            outline[b] = outline[b].min(outline[a] + rise);
        }
        let transport = outline.iter().copied().fold(core.radius, f64::max) - core.radius;
        if transport <= self.material.pitch {
            return CoreHandoff::Unreached;
        }
        let pitch = (0.46 * step / transport).min(1.0);
        let first = self.path.len();
        let mut progress = 0.0;
        let mut reduced = false;
        for _ in 0..80 {
            let mut accepted = None;
            for shrink in 0..4 {
                let next = (progress + pitch * (0.5_f64).powi(shrink)).min(1.0);
                let mut chain = vec![self.current().unwrap()];
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let phase = (t / 0.5).min(1.0);
                    let k = progress + (next - progress) * phase * phase * (3.0 - 2.0 * phase);
                    let delta = (outline[i % n] - core.radius).max(0.0);
                    chain.push(add(core.seed, scale(rays[i % n], core.radius + k * delta)));
                }
                if let Ok(mut trial) = self.wall_certificate(chain, Join::Continue, false) {
                    trial.spiral = true;
                    accepted = Some((next, trial));
                    reduced |= shrink > 0;
                    break;
                }
            }
            let Some((next, trial)) = accepted else {
                break;
            };
            self.commit_as(trial, PassFamily::SpiralToOffset);
            progress = next;
            if progress >= 1.0 - EPS {
                break;
            }
        }
        if reduced {
            self.fallbacks.push(Notice {
                kind: "wall_distance_core_reduced_pitch",
                location: core.seed,
                reason: "the entry blend reduced its advance to pass the chord check",
            });
        }
        if self.path.len() == first {
            return CoreHandoff::Unreached;
        }
        let reached = progress >= 1.0 - EPS
            && align_at_seam(&contour.points, core.seed, seam).is_some_and(|mut lap| {
                lap.push(lap[0]);
                if let Some(mut trial) = self.blend_wall_lap(&lap, wall) {
                    trial.spiral = true;
                    self.commit_as(trial, PassFamily::SpiralToOffset);
                    true
                } else {
                    false
                }
            });
        self.record_pocket_exception(
            first,
            &[crate::section::ExceptionKind::Family],
            "The reused entry expands toward the first full wall-distance contour.",
        );
        if reached {
            CoreHandoff::Complete
        } else {
            self.fallbacks.push(Notice {
                kind: "wall_distance_core_blocked",
                location: self.current().unwrap(),
                reason: "the entry blend stopped before reaching a full wall-distance contour",
            });
            CoreHandoff::Blocked
        }
    }

    fn blend_wall_lap(&self, target: &[Point], wall: bool) -> Option<Trial> {
        let current = self.current()?;
        let shift = sub(current, target[0]);
        let transition = self.radius * 3.0;
        let mut length = 0.0;
        let mut chain = vec![current];
        let mut end = 0;
        for (i, pair) in target.windows(2).enumerate() {
            length += distance(pair[0], pair[1]);
            let t = (length / transition).min(1.0);
            let weight = 1.0 - t * t * (3.0 - 2.0 * t);
            chain.push(add(pair[1], scale(shift, weight)));
            if t < 1.0 {
                end = i + 1;
            }
        }
        if wall {
            chain.extend_from_slice(&target[1..=end.max(1)]);
        }
        let mut trial = self.wall_certificate(chain, Join::Continue, wall).ok()?;
        if wall {
            trial.wall_contour_start = Some(end);
        }
        Some(trial)
    }

    fn cut_distance_front(&mut self, contour: Contour, wall: bool, fillets: &[Point]) {
        self.cut_wall_family_front(contour, wall, fillets, false);
    }

    pub(super) fn cut_wall_family_front(
        &mut self,
        mut contour: Contour,
        wall: bool,
        fillets: &[Point],
        solved: bool,
    ) -> bool {
        let n = contour.points.len();
        if contour.closed
            && let Some(from) = self.current()
        {
            let phase = (0..n)
                .min_by(|&a, &b| {
                    distance(from, contour.points[a]).total_cmp(&distance(from, contour.points[b]))
                })
                .unwrap();
            contour.points.rotate_left(phase);
        }
        let mut points = contour.points;
        if contour.closed {
            points.push(points[0]);
        }
        let legal: Vec<_> = points.windows(2).map(|w| self.legal(w[0], w[1])).collect();
        let loaded: Vec<_> = points
            .windows(2)
            .zip(&legal)
            .map(|(w, &ok)| {
                if !ok {
                    return false;
                }
                if !solved || wall {
                    return !self.material.clear_capsule(w[0], w[1], self.radius);
                }
                // A tangent pixel in the conservative capsule mask is not
                // enough to start a separate cut. Find new radial stock on
                // the climb side before scheduling the loaded interval.
                let right = scale(left(unit(sub(w[1], w[0]))), -1.0);
                let depth = self.radius - self.material.pitch;
                [w[0], lerp(w[0], w[1], 0.5), w[1]]
                    .into_iter()
                    .any(|p| self.material.occupied(add(p, scale(right, depth))))
            })
            .collect();
        if !loaded.iter().any(|&v| v) {
            return false;
        }
        if contour.closed
            && !solved
            && legal.iter().all(|&v| v)
            && let Some(from) = self.current()
            && distance(from, points[0]) <= 1.3 * self.step
            && self
                .heading()
                .is_some_and(|h| dot(h, unit(sub(points[1], points[0]))) > 0.96)
            && let Some(trial) = self.blend_wall_lap(&points, wall)
        {
            self.commit_as(trial, PassFamily::OffsetRing);
            self.record_fillets(fillets);
            return false;
        }
        if contour.closed
            && let Some(break_at) = legal.iter().position(|&ok| !ok).or_else(|| {
                if loaded.iter().all(|&v| v) {
                    None
                } else {
                    (0..legal.len()).find(|&i| !loaded[i] && loaded[(i + 1) % loaded.len()])
                }
            })
        {
            points.pop();
            points.rotate_left((break_at + 1) % n);
            points.push(points[0]);
            let mut legal = legal;
            let mut loaded = loaded;
            legal.rotate_left((break_at + 1) % n);
            loaded.rotate_left((break_at + 1) % n);
            return self.cut_wall_intervals(&points, &legal, &loaded, wall, fillets, solved);
        }
        if contour.closed && loaded.iter().all(|&ok| ok) {
            if solved && let Some(trial) = self.solved_lap_from_band(&points, wall) {
                let full_loaded = trial.loaded >= LAP_LOADED_LENGTH * trial.length;
                self.commit_as(trial, PassFamily::OffsetRing);
                return full_loaded;
            }
            // Pick one headland seam before running the expensive chord checks.
            if let Some(i) = self.wall_seam(&points, 0, n, wall) {
                points.pop();
                points.rotate_left(i);
                points.push(points[0]);
            }
        }
        self.cut_wall_intervals(&points, &legal, &loaded, wall, fillets, solved)
    }

    /// Search a bounded set of seams where an approach can remain between
    /// the next front and the first committed cut on its cleared side.
    fn solved_lap_from_band(&self, points: &[Point], wall: bool) -> Option<Trial> {
        let n = points.len() - 1;
        let spacing = (n / 32).max(1);
        let mut starts = Vec::new();
        for i in (0..n).step_by(spacing) {
            let p = points[i];
            let tangent = unit(sub(points[i + 1], p));
            for angle in [0.13, 0.22, 0.34, 0.50, 0.73] {
                let lead = roll(p, tangent, self.radius, -angle, self.spacing * 0.5);
                if self.pocket_link_clear(lead[0], lead[0])
                    && lead.windows(2).all(|chord| {
                        self.legal(chord[0], chord[1])
                            && (!self.cut_chords.crosses(chord[0], chord[1], self.step)
                                || self.pocket_link_clear(chord[0], chord[1]))
                    })
                {
                    let travel = self.current().map_or(0.0, |q| distance(q, lead[0]));
                    starts.push((travel + self.radius * angle, i, lead));
                    break;
                }
            }
        }
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i, mut chain) in starts.into_iter().take(4) {
            let lead = chain.len() - 1;
            chain.extend((1..=n).map(|j| points[(i + j) % n]));
            if let Ok(mut trial) = self.wall_certificate(chain, Join::Lift(None), wall) {
                trial.wall_front_lead = Some(lead);
                if wall {
                    trial.wall_contour_start = Some(lead);
                }
                return Some(trial);
            }
        }
        None
    }

    fn wall_seam(&self, points: &[Point], begin: usize, end: usize, wall: bool) -> Option<usize> {
        (begin..end)
            .step_by(4)
            .filter_map(|i| {
                let arc = self.wall_lead(points[i], unit(sub(points[i + 1], points[i])), wall);
                self.pocket_link_clear(arc[0], arc[0]).then(|| {
                    (
                        i,
                        self.current()
                            .map_or(-points[i][1], |p| distance(p, arc[0])),
                    )
                })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn wall_lead(&self, p: Point, heading: Point, wall: bool) -> Vec<Point> {
        let angle = if wall { PI / 7.0 } else { PI / 4.0 };
        roll(p, heading, self.radius, -angle, self.spacing * 0.5)
    }

    fn cut_wall_intervals(
        &mut self,
        points: &[Point],
        legal: &[bool],
        loaded: &[bool],
        wall: bool,
        fillets: &[Point],
        solved: bool,
    ) -> bool {
        let mut start = 0;
        let mut full_loaded_lap = false;
        while start < legal.len() {
            let mut end = (start..legal.len())
                .find(|&i| !legal[i])
                .unwrap_or(legal.len());
            let mut part = start;
            while let Some(first) = (part..end).find(|&i| loaded[i]) {
                let gap = (first..end).find(|&i| !loaded[i]).unwrap_or(end);
                let restart = (gap..end).find(|&i| loaded[i]).unwrap_or(end);
                let gap_length = points[gap..=restart]
                    .windows(2)
                    .map(|w| distance(w[0], w[1]))
                    .sum::<f64>();
                if restart < end
                    && gap_length > 2.0 * self.radius
                    && points[gap..=restart]
                        .windows(2)
                        .all(|w| self.pocket_link_clear(w[0], w[1]))
                    && !self.contour_link_cheaper(
                        points,
                        gap,
                        restart,
                        self.wall_front_link_kind(points, gap, restart),
                    )
                {
                    end = gap + (restart - gap) / 2;
                    break;
                }
                part = restart;
            }
            if let Some(a) = (start..end).find(|&i| loaded[i]) {
                let b = (a..end).rfind(|&i| loaded[i]).unwrap() + 1;
                let mut trial = self.certify_wall_interval(points, start, a, b, end, wall);
                if solved && trial.is_err() {
                    trial = self
                        .retry_solved_interval(points, start, a, b, end, wall)
                        .or(trial);
                }
                match trial {
                    Ok(mut trial) => {
                        full_loaded_lap |= points.first() == points.last()
                            && b == legal.len()
                            && trial.chain.get(trial.wall_front_lead.unwrap_or(0))
                                == points.first()
                            && trial.chain.last() == points.last()
                            && trial.loaded >= LAP_LOADED_LENGTH * trial.length;
                        if wall && trial.wall_contour_start.is_none() {
                            trial.wall_contour_start = if solved {
                                trial.wall_front_lead
                            } else {
                                Some(0)
                            };
                        }
                        self.commit_as(trial, PassFamily::OffsetRing);
                        self.record_fillets(fillets);
                    }
                    Err(block) => {
                        self.stops.push(block);
                        self.fallbacks.push(Notice {
                            kind: "wall_distance_blocked",
                            location: block.at,
                            reason: block.reason,
                        });
                    }
                }
            }
            start = end + usize::from(legal.get(end) == Some(&false));
        }
        full_loaded_lap
    }

    fn retry_solved_interval(
        &self,
        points: &[Point],
        start: usize,
        a: usize,
        b: usize,
        end: usize,
        wall: bool,
    ) -> Result<Trial, Block> {
        let mut failure = Block {
            at: points[a],
            reason: "no certified tangent arrival on the solved contour",
        };
        let to = if points.first() == points.last() && b == end {
            b
        } else {
            (b + 2).min(end)
        };
        let run_up = (self.radius / self.spacing).ceil() as usize;
        let begin = a.saturating_sub(run_up).max(start);
        for i in [
            a,
            ((a + 3).min(b - 1)),
            a.saturating_sub(3).max(begin),
            begin,
        ] {
            let p = points[i];
            let tangent = unit(sub(points[i + 1], p));
            for angle in [0.13, 0.22, 0.30, 0.56, 1.08] {
                let mut chain = roll(p, tangent, self.radius, -angle, self.spacing * 0.5);
                if !self.pocket_link_clear(chain[0], chain[0])
                    || !chain.windows(2).all(|w| self.legal(w[0], w[1]))
                {
                    continue;
                }
                let lead = chain.len() - 1;
                chain.extend_from_slice(&points[i + 1..=to]);
                match self.wall_certificate(chain, Join::Lift(None), wall) {
                    Ok(mut trial) => {
                        trial.wall_front_lead = Some(lead);
                        return Ok(trial);
                    }
                    Err(block) => failure = block,
                }
            }
        }
        // Leave a swept chord in its original forward direction.
        // The first endpoint is on the predecessor, so this approach
        // does not have to roll across that chord from the far side.
        for i in [a, a.saturating_sub(3).max(begin), (a + 3).min(b - 1)] {
            let target = points[i];
            let forward = unit(sub(points[i + 1], target));
            let mut runups = Vec::new();
            for [before, start] in self.cut_chords.near(target, self.radius, self.step) {
                let d = distance(start, target);
                if !(self.spacing..self.radius).contains(&d) {
                    continue;
                }
                let tangent = unit(sub(start, before));
                let delta = sub(target, start);
                let along = dot(delta, tangent);
                let shift = -dot(delta, left(tangent));
                if along >= d * 0.78
                    && (0.015..=self.step).contains(&shift)
                    && dot(tangent, forward) >= 0.86
                {
                    runups.push((d + 2.0 * shift, d, start, tangent));
                }
            }
            runups.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, d, start, tangent) in runups.into_iter().take(5) {
                if !self.material.clear_capsule(start, start, self.radius) {
                    continue;
                }
                let n = (d / (0.55 * self.spacing)).ceil() as usize;
                let mut chain = tangent_runup(start, tangent, target, forward, n);
                if !chain.windows(2).all(|w| {
                    self.legal(w[0], w[1])
                        && (!self.cut_chords.crosses(w[0], w[1], self.step)
                            || self.pocket_link_clear(w[0], w[1]))
                }) {
                    continue;
                }
                let arrival = chain.len() - 1;
                chain.extend_from_slice(&points[i + 1..=to]);
                match self.wall_certificate(chain, Join::Lift(None), wall) {
                    Ok(mut trial) => {
                        if wall {
                            trial.wall_contour_start = Some(arrival);
                        }
                        return Ok(trial);
                    }
                    Err(block) => failure = block,
                }
            }
        }
        Err(failure)
    }

    fn certify_wall_interval(
        &self,
        points: &[Point],
        start: usize,
        a: usize,
        b: usize,
        end: usize,
        wall: bool,
    ) -> Result<Trial, Block> {
        let max_start = (a + 4).min(b - 1);
        // A fully clear tangent run-up is preferred. For a full lap,
        // the selected seam already has an outward roll in swept stock.
        let runup = (self.radius / self.spacing).ceil() as usize;
        let head = a.saturating_sub(runup).max(start);
        let mut lead = (head..=a)
            .find(|&i| self.pocket_link_clear(points[i], points[i]))
            .map(|i| (i, vec![points[i]]));
        for i in a.saturating_sub(2).max(start)..=max_start {
            if lead.is_some() {
                break;
            }
            let tangent = unit(sub(points[i + 1], points[i]));
            let arc = self.wall_lead(points[i], tangent, wall);
            if self.pocket_link_clear(arc[0], arc[0])
                && arc.windows(2).all(|w| self.legal(w[0], w[1]))
            {
                lead = Some((i, arc));
                break;
            }
            if self.pocket_link_clear(points[i], points[i]) {
                lead = Some((i, vec![points[i]]));
            }
        }
        let Some((first, mut chain)) = lead else {
            return Err(Block {
                at: points[a],
                reason: "no clear tangent start on distance front",
            });
        };
        let to = if points.first() == points.last() && b == end {
            b
        } else {
            (b + 2).min(end)
        };
        let lead_chords = chain.len() - 1;
        chain.extend_from_slice(&points[first + 1..=to]);
        let mut trial = self.wall_certificate(chain, Join::Lift(None), wall)?;
        trial.wall_front_lead = Some(lead_chords);
        Ok(trial)
    }

    pub(super) fn wall_certificate(
        &self,
        chain: Vec<Point>,
        join: Join,
        wall: bool,
    ) -> Result<Trial, Block> {
        let mut trial = self.check_wall_chain(chain.clone(), join, false)?;
        if let Some(block) = trial.blocked {
            if !wall || block.reason != "engagement above normal ceiling" {
                return Err(block);
            }
            trial = self.check_wall_chain(chain, join, true)?;
            if let Some(block) = trial.blocked {
                return Err(block);
            }
            if !self.finish_budget(&trial) {
                return Err(block);
            }
        }
        trial.front = true;
        trial.wall_front_lead = Some(0);
        Ok(trial)
    }

    fn check_wall_chain(
        &self,
        chain: Vec<Point>,
        join: Join,
        finishing: bool,
    ) -> Result<Trial, Block> {
        let trace = crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some();
        if trace {
            self.profile.last_guard.set(None);
        }
        let result = self.try_chain(chain, join, finishing, Shape::Front);
        if trace
            && let Some(block) = match &result {
                Ok(trial) => trial.blocked,
                Err(block) => Some(*block),
            }
        {
            let guard = self.profile.last_guard.get();
            eprintln!(
                "field certificate rejected at={:?} finishing={finishing} reason={} measured={:?}",
                block.at,
                block.reason,
                guard.map(|g| (g.check, g.at, g.measured, g.limit)),
            );
        }
        result
    }

    fn record_fillets(&mut self, fillets: &[Point]) {
        for &location in fillets {
            self.fallbacks.push(Notice {
                kind: "wall_distance_fillet",
                location,
                reason: "concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung",
            });
        }
    }
}

pub(super) struct RungCheckpoint {
    field: super::Field,
    material: super::Material,
    cuts: super::geometry::CutChords,
    path: usize,
    tags: usize,
    leads: usize,
    exceptions: usize,
    notices: usize,
    stops: usize,
    finishes: usize,
    spiral_revolutions: usize,
    cut_mm: f64,
    finish_mm: f64,
}

impl RungCheckpoint {
    pub(super) fn save(p: &Planner<'_>) -> Self {
        Self {
            field: p.field.clone(),
            material: p.material.clone(),
            cuts: p.cut_chords.clone(),
            path: p.path.len(),
            tags: p.pass_tags.len(),
            leads: p.lead_tags.len(),
            exceptions: p.path_exceptions.len(),
            notices: p.fallbacks.len(),
            stops: p.stops.len(),
            finishes: p.finish_stretches.len(),
            cut_mm: p.cut_mm,
            finish_mm: p.finish_mm,
            spiral_revolutions: p.spiral_revolutions,
        }
    }

    pub(super) fn restore(self, p: &mut Planner<'_>) {
        p.field = self.field;
        p.material = self.material;
        p.cut_chords = self.cuts;
        p.path.truncate(self.path);
        p.pass_tags.truncate(self.tags);
        p.lead_tags.truncate(self.leads);
        p.path_exceptions.truncate(self.exceptions);
        p.fallbacks.truncate(self.notices);
        p.stops.truncate(self.stops);
        p.finish_stretches.truncate(self.finishes);
        p.cut_mm = self.cut_mm;
        p.finish_mm = self.finish_mm;
        p.spiral_revolutions = self.spiral_revolutions;
    }
}
