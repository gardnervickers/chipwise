//! Live-stock selection of contours from elliptic centre-domain fields.
use crate::section::{PassFamily, PathPoint, Point};
use serde::Serialize;
use std::time::Instant;

use super::{
    EPS, Equation, Join, MAX_VERTICES, Planner, Stage, Trial, Work,
    contour::Contour,
    field::Polygon,
    fronts_pde::{Cell, Grid, area, boss_offsets, fit},
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    order::RegionPose,
    pocket::{ArcLength, align_at_seam, contains, ray_hit},
    wall_distance::{Core, RungCheckpoint, field::WallRegion},
};

const MAX_RUNGS: usize = 48;
const BISECTIONS: usize = 6;
const MAX_PARTIALS: usize = 8;
const WALL_MARGIN: f64 = 0.025;
const PHASE_EPS: f64 = 1.0 / 4096.0;

#[derive(Default)]
pub(super) struct Progress {
    pub(super) advanced: bool,
    pub(super) complete: bool,
    phase: f64,
    rungs: usize,
    passes: usize,
    wall_branches: usize,
    grid: Option<[usize; 2]>,
    solve_ms: f64,
    neck: Option<(Point, f64)>,
}

#[derive(Clone, Serialize)]
pub(super) struct SolvedAttempt {
    region: usize,
    open: bool,
    grid: Option<[usize; 2]>,
    solve_ms: f64,
    nearest_sub_pitch_neck: Option<(Point, f64)>,
    phase: f64,
    rungs: usize,
    passes: usize,
    wall_branches: usize,
    complete: bool,
}

struct RegionGrid {
    grid: Grid,
    equation: Equation,
    scale: f64,
    critical: Vec<(f64, Point)>,
    wall_seeds: Vec<Point>,
    neck: Option<(Point, f64)>,
}

impl RegionGrid {
    fn new(planner: &Planner<'_>, index: usize, core: Option<Core>, open: bool) -> Option<Self> {
        let rings = &planner.level.section.centre_domain_polylines;
        let outer = &rings[index];
        let bosses = boss_offsets(rings, index);
        let equation = planner.front_mode.solved?;
        let poisson = matches!(equation, Equation::Poisson);
        let coarse = planner.radius / 8.0;
        // Resolve the narrowest vector neck before tracing. Gaps narrower
        // than R/32 remain Dirichlet wall in this guide to bound the mesh.
        // The exact centre domain still owns every cutting certificate.
        let neck = narrowest_neck(&bosses)
            .filter(|(_, width)| *width < 2.0 * std::f64::consts::SQRT_2 * coarse);
        let (closed_neck, refined_neck) = if neck.is_some_and(|(_, w)| w < planner.radius / 32.0) {
            (neck, None)
        } else {
            (None, neck)
        };
        let envelope = Polygon::new(std::slice::from_ref(outer));
        let walls = Polygon::new(
            &bosses
                .iter()
                .map(|(wall, _)| wall.to_vec())
                .collect::<Vec<_>>(),
        );
        // Solve the complementary potential for Laplace to retain
        // precision in narrow necks near the u = 1 wall plateau.
        let clear_value = if poisson { 0.0 } else { 1.0 };
        let mut grid = Grid::solve_refined(
            outer,
            coarse,
            if poisson { 1.0 } else { 0.0 },
            refined_neck,
            |p| {
                if !envelope.contains(p) {
                    Cell::Boundary(if open { clear_value } else { 0.0 })
                } else if walls.contains(p)
                    || closed_neck.is_some_and(|(midpoint, _)| distance(midpoint, p) <= coarse)
                {
                    Cell::Boundary(0.0)
                } else if core.is_some_and(|entry| distance(entry.seed, p) <= entry.radius)
                    || planner.field.sample_distance(p) > planner.radius + coarse
                {
                    Cell::Boundary(clear_value)
                } else {
                    Cell::Unknown
                }
            },
        )?;
        if !poisson {
            for value in &mut grid.values {
                *value = (1.0 - *value).clamp(0.0, 1.0);
            }
        }
        if let Some((p, width)) = refined_neck
            && std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some()
        {
            let [x, y] = grid.nearest_station(p);
            let i = y * grid.width + x;
            let values = [i, i - 1, i + 1, i - grid.width, i + grid.width].map(|j| grid.values[j]);
            eprintln!(
                "region={index} wall neck={p:?} width={width:.6} field (centre, left, right, below, above)={values:?}"
            );
        }
        let scale = if poisson {
            grid.values.iter().copied().fold(0.0, f64::max)
        } else {
            1.0
        };
        if scale <= EPS || !grid.values.iter().any(|v| *v > EPS && *v < scale - EPS) {
            return None;
        }
        let critical = saddles(&grid, scale);
        let wall_seeds = bosses.iter().map(|&(_, seed)| seed).collect();
        Some(Self {
            grid,
            equation,
            scale,
            critical,
            wall_seeds,
            neck,
        })
    }

    fn contours(&self, phase: f64, open: bool, seed: Option<Point>) -> Vec<Contour> {
        self.grid
            .trace(phase * self.scale)
            .into_iter()
            .filter_map(|mut contour| {
                // Low field faces the cleared side. Cutter motion needs that
                // side on its left. The Poisson wall-side branch has the
                // opposite winding and is excluded below.
                contour.points.reverse();
                if let Some(seed) = seed {
                    if !contour.closed
                        || area(&contour.points) <= 0.0
                        || !contains(&contour.points, seed)
                    {
                        return None;
                    }
                } else if contour.closed
                    && if open {
                        area(&contour.points) >= 0.0
                            || !self
                                .wall_seeds
                                .iter()
                                .any(|&p| contains(&contour.points, p))
                    } else {
                        area(&contour.points) <= 0.0
                    }
                {
                    return None;
                }
                Some(contour)
            })
            .collect()
    }

    fn phase_cap(&self, phase: f64) -> f64 {
        let Some(&(next, _)) = self.critical.iter().find(|(c, _)| *c > phase + PHASE_EPS) else {
            return 1.0;
        };
        // The critical contour itself has no well-defined tangent. Switch
        // branches across a scalar interval less than the bisection resolution.
        (next + PHASE_EPS).min(1.0)
    }
}

fn narrowest_neck(walls: &[(&[Point], Point)]) -> Option<(Point, f64)> {
    let mut closest: Option<(Point, f64)> = None;
    for (i, &(first, _)) in walls.iter().enumerate() {
        for &(second, _) in &walls[i + 1..] {
            for (from, to) in [(first, second), (second, first)] {
                for &p in from {
                    for (&a, &b) in to.iter().zip(to.iter().cycle().skip(1)) {
                        let edge = sub(b, a);
                        let length2 = dot(edge, edge);
                        if length2 <= EPS {
                            continue;
                        }
                        let q = lerp(a, b, (dot(sub(p, a), edge) / length2).clamp(0.0, 1.0));
                        let gap = distance(p, q);
                        if closest.is_none_or(|(_, best)| gap < best) {
                            closest = Some((lerp(p, q, 0.5), gap));
                        }
                    }
                }
            }
        }
    }
    closest
}

fn saddles(grid: &Grid, scale: f64) -> Vec<(f64, Point)> {
    let mut found = Vec::new();
    for y in 1..grid.height - 1 {
        for x in 1..grid.width - 1 {
            let i = y * grid.width + x;
            let centre = grid.values[i];
            if centre <= 0.0 || centre >= scale {
                continue;
            }
            let neighbors =
                [i - 1, i - grid.width, i + 1, i + grid.width].map(|j| grid.values[j] - centre);
            if neighbors
                .iter()
                .all(|d| d.abs() > 32.0 * f64::EPSILON * scale)
                && neighbors[0].signum() == neighbors[2].signum()
                && neighbors[1].signum() == neighbors[3].signum()
                && neighbors[0].signum() != neighbors[1].signum()
            {
                found.push((centre / scale, grid.point(x, y)));
            }
        }
    }
    for y in 0..grid.height - 1 {
        for x in 0..grid.width - 1 {
            let i = y * grid.width + x;
            let [a, b, c, d] =
                [i, i + 1, i + grid.width, i + grid.width + 1].map(|j| grid.values[j] / scale);
            if [a, b, c, d].iter().any(|&v| v <= EPS || v >= 1.0 - EPS) {
                continue;
            }
            let cross = a - b - c + d;
            if cross.abs() <= EPS {
                continue;
            }
            let t = (a - c) / cross;
            let s = (a - b) / cross;
            if (0.0..1.0).contains(&t) && (0.0..1.0).contains(&s) {
                let (lo, hi) = (grid.point(x, y), grid.point(x + 1, y + 1));
                let at = [lo[0] + t * (hi[0] - lo[0]), lo[1] + s * (hi[1] - lo[1])];
                found.push((a + (b - a) * t, at));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.dedup_by(|a, b| (a.0 - b.0).abs() <= PHASE_EPS);
    found
}

fn loop_from_station(points: &[Point], station: Option<Point>) -> Vec<Point> {
    let mut loop_points = points.to_vec();
    if let Some(station) = station
        && let Some((i, _)) = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(**a, station).total_cmp(&distance(**b, station)))
    {
        loop_points.rotate_left(i);
    }
    loop_points
}

fn prepare(mut contour: Contour, spacing: f64, wall: bool) -> Option<Contour> {
    if wall {
        // Offset polygon intersections can leave nearly coincident
        // vertices at a corner. A clear micron-scale chord can otherwise
        // separate the loaded wrap from its tail at the seam.
        let mut i = 0;
        while i < contour.points.len() && contour.points.len() > 3 {
            let n = contour.points.len();
            let before = contour.points[(i + n - 1) % n];
            let at = contour.points[i];
            let after = contour.points[(i + 1) % n];
            if distance(before, at).min(distance(at, after)) < 0.1 * spacing
                && segment_distance(at, before, after) <= 0.02
            {
                contour.points.remove(i);
            } else {
                i += 1;
            }
        }
        return Some(contour);
    }
    let mut contour = contour.resample(spacing, MAX_VERTICES)?;
    if contour.closed {
        let before = *contour.points.last()?;
        let after = contour.points[0];
        let mut wrapped = Vec::with_capacity(contour.points.len() + 2);
        wrapped.push(before);
        wrapped.append(&mut contour.points);
        wrapped.push(after);
        contour.points = fit(&wrapped)[1..wrapped.len() - 1].to_vec();
    } else {
        contour.points = fit(&contour.points);
    }
    Some(contour)
}

impl Planner<'_> {
    pub(super) fn directly_finish_open_wall(&mut self, i: usize) -> bool {
        let section = &self.level.section;
        let Some((stock_lo, stock_hi)) = crate::section::bounds(&section.stock_polylines) else {
            return false;
        };
        let Some((wall_lo, wall_hi)) = crate::section::bounds(&section.wall_offset_polylines)
        else {
            return false;
        };
        let excess = (0..2)
            .flat_map(|axis| {
                [
                    wall_lo[axis] - stock_lo[axis],
                    stock_hi[axis] - wall_hi[axis],
                ]
            })
            .fold(f64::NEG_INFINITY, f64::max)
            + self.radius;
        let max_width = self.radius * (1.0 - (1.1 * self.aim).to_radians().cos());
        let region = WallRegion::new(self, i);
        if !region.open || excess > max_width {
            return false;
        }
        let checkpoint = RungCheckpoint::save(self);
        let stops = self.stops.len();
        let cuts = self.pass_tags.len();
        let walls = region.parallel_boundary(WALL_MARGIN);
        let spacing = 0.55 * self.spacing;
        for contour in walls.into_iter().filter_map(|c| prepare(c, spacing, true)) {
            self.cut_wall_family_front(contour, true, &[], true);
        }
        if self.stops.len() != stops
            || self.pass_tags.len() != cuts + 1
            || self.exterior_has_reachable_stock(i, 1)
        {
            checkpoint.restore(self);
            return false;
        }
        self.solved_regions.push(i);
        self.solved_complete.push(i);
        self.solved_attempts.push(SolvedAttempt {
            region: i,
            open: true,
            grid: None,
            solve_ms: 0.0,
            nearest_sub_pitch_neck: None,
            phase: 1.0,
            rungs: 1,
            passes: 1,
            wall_branches: 1,
            complete: true,
        });
        self.field_notice(
            "solved_field_wall",
            self.current().unwrap(),
            "the terminal Laplace contour needed no intermediate field rungs",
        );
        true
    }

    pub(super) fn solve_remaining_regions(&mut self) {
        let rings = &self.level.section.centre_domain_polylines;
        let indices: Vec<_> = rings
            .iter()
            .enumerate()
            .filter(|&(i, ring)| {
                area(ring) > 0.0
                    && !self.solved_regions.contains(&i)
                    && !self.wall_regions.iter().any(|r| r.region == i)
            })
            .map(|(i, _)| i)
            .collect();
        let stations: Vec<_> = indices
            .iter()
            .map(|&i| {
                let [x, y] = rings[i][0];
                RegionPose {
                    entry: PathPoint {
                        x,
                        y,
                        z_chart_depth: self.level.depth,
                        kind: crate::section::MoveKind::Plunge,
                    },
                    exit: [x, y],
                }
            })
            .collect();
        for j in self.region_order(&stations) {
            let i = indices[j];
            let open = WallRegion::new(self, i).open;
            let result = self.solve_region(i, None, open);
            if result.complete {
                self.solved_complete.push(i);
            }
        }
    }

    pub(super) fn solve_pocket_region(&mut self, index: usize, core: Core) -> Progress {
        self.solve_region(index, Some(core), false)
    }

    fn solve_region(&mut self, index: usize, core: Option<Core>, open: bool) -> Progress {
        self.solved_regions.push(index);
        let first_notice = self.fallbacks.len();
        let checkpoint = (!self.front_mode.inspect_incomplete).then(|| RungCheckpoint::save(self));
        let mut result = self.attempt_solved_region(index, core, open);
        if result.complete {
            result.complete = if open {
                let min_patch = (self.radius * self.step / self.material.pitch.powi(2)).ceil();
                !self.exterior_has_reachable_stock(index, min_patch as usize)
            } else {
                self.pocket_residue_samples(index, 4) < 4
            };
        }
        self.solved_attempts.push(SolvedAttempt {
            region: index,
            open,
            grid: result.grid,
            solve_ms: result.solve_ms,
            nearest_sub_pitch_neck: result.neck,
            phase: result.phase,
            rungs: result.rungs,
            passes: result.passes,
            wall_branches: result.wall_branches,
            complete: result.complete,
        });
        if let Some(checkpoint) = checkpoint
            && result.advanced
            && !result.complete
        {
            let at = self.current().unwrap();
            let saddles: Vec<_> = self.fallbacks[first_notice..]
                .iter()
                .filter(|n| n.kind == "solved_field_saddle")
                .cloned()
                .collect();
            checkpoint.restore(self);
            self.fallbacks.extend(saddles);
            self.field_notice(
                "solved_field_region_fallback",
                at,
                "the incomplete solved region rolled back before starting the existing distance ladder",
            );
            return Progress::default();
        }
        result
    }

    fn exterior_has_reachable_stock(&self, index: usize, stop: usize) -> bool {
        let rings = &self.level.section.centre_domain_polylines;
        let mut exterior = vec![rings[index].clone()];
        exterior.extend(
            boss_offsets(rings, index)
                .into_iter()
                .map(|(ring, _)| ring.to_vec()),
        );
        let domain = Polygon::new(&exterior);
        // Ignore one cell of raster uncertainty at the exact reach boundary.
        // Nested pockets cannot contribute to the exterior sweep's coverage.
        let radius = self.radius - self.material.pitch;
        self.material
            .residue_points()
            .filter(|&p| domain.contains(p) || domain.near_boundary(p, radius))
            .take(stop)
            .count()
            == stop
    }

    fn attempt_solved_region(&mut self, index: usize, core: Option<Core>, open: bool) -> Progress {
        let region = WallRegion::new(self, index);
        let at = self
            .current()
            .unwrap_or(self.level.section.centre_domain_polylines[index][0]);
        let started = Instant::now();
        let field = {
            let _timer = self.profile.measure(Stage::Fields);
            RegionGrid::new(self, index, core, open)
        };
        let solve_ms = started.elapsed().as_secs_f64() * 1000.0;
        let Some(field) = field else {
            self.field_notice(
                "solved_field_unavailable",
                at,
                "no converged nonconstant field within the deterministic solve budget",
            );
            return Progress {
                solve_ms,
                ..Progress::default()
            };
        };
        for &(critical, point) in &field.critical {
            self.field_notice(
                "solved_field_saddle",
                point,
                "discrete or bilinear gradient changes sign across the saddle",
            );
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!("region={index} critical u={critical:.9} at={point:?}");
            }
        }
        let seam = core.map(|entry| unit(sub(at, entry.seed)));
        let radial_stations = core.map_or(0, |entry| {
            let outer = &self.level.section.centre_domain_polylines[index];
            let reach = outer
                .iter()
                .map(|&p| distance(p, entry.seed))
                .fold(0.0, f64::max);
            ((std::f64::consts::TAU * reach / self.spacing).ceil() as usize).clamp(64, MAX_VERTICES)
        });
        let radial_wall = core.zip(seam).and_then(|(entry, ray)| {
            let wall = region
                .parallel_boundary(WALL_MARGIN)
                .into_iter()
                .find(|contour| contains(&contour.points, entry.seed))?;
            (1..=radial_stations)
                .map(|i| {
                    let angle = i as f64 / radial_stations as f64 * std::f64::consts::TAU;
                    let spoke = add(scale(ray, angle.cos()), scale(left(ray), angle.sin()));
                    let (_, point) = ray_hit(&wall.points, entry.seed, spoke)?;
                    Some((spoke, dot(sub(point, entry.seed), spoke)))
                })
                .collect::<Option<Vec<_>>>()
        });
        let mut previous: Option<Vec<Point>> = None;
        let mut full_predecessor = false;
        let mut phase = 0.0;
        let mut increment = 0.08;
        let mut progress = Progress {
            grid: Some([field.grid.width, field.grid.height]),
            neck: field.neck,
            solve_ms,
            ..Progress::default()
        };
        let first_pass = self.pass_tags.len();
        let mut partials = 0;
        for _ in 0..MAX_RUNGS {
            let cap = field.phase_cap(phase);
            let step: f64 = increment;
            let mut high = (phase + (step * 1.5).max(0.016)).min(cap);
            if 1.0 - high <= PHASE_EPS {
                high = 1.0;
            }
            let mut accepted = None;
            let mut partial = None;
            let mut blocked_stations: Vec<Point> = Vec::new();
            let mut lo = phase;
            let mut upper: Option<f64> = None;
            let mut offset = false;
            let trace_work = std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some();
            // Retry near the clear side on overload. A non-cutting or
            // geometrically blocked candidate can require a larger phase
            // increment before the bracket contains an admissible rung.
            let wall_first = phase == 0.0
                && open
                && matches!(field.equation, Equation::Laplace)
                && field.wall_seeds.len() == 1
                && field.critical.is_empty();
            for attempt in 0..=BISECTIONS + usize::from(wall_first) {
                let direct_wall = attempt == 0 && wall_first;
                let trial_phase = if direct_wall {
                    1.0
                } else if attempt == usize::from(wall_first) || offset {
                    high
                } else {
                    (lo + high) * 0.5
                };
                offset = false;
                if trial_phase - lo < PHASE_EPS {
                    break;
                }
                let wall = trial_phase == 1.0;
                self.profile.count(Work::ContourTraces);
                let contours = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    if wall && matches!(field.equation, Equation::Laplace) {
                        region.parallel_boundary(WALL_MARGIN)
                    } else if wall {
                        Vec::new()
                    } else {
                        field.contours(trial_phase, open, core.map(|entry| entry.seed))
                    }
                    .into_iter()
                    .filter_map(|c| prepare(c, 0.55 * self.spacing, wall))
                    .collect::<Vec<_>>()
                };
                if contours.is_empty() {
                    if direct_wall {
                        continue;
                    }
                    if trace_work {
                        eprintln!("region={index} from={phase:.6} at={trial_phase:.6} no contour");
                    }
                    high = trial_phase;
                    continue;
                }
                let single_contour = contours.len() == 1;
                let checkpoint = RungCheckpoint::save(self);
                let cuts = self.pass_tags.len();
                let stops = self.stops.len();
                let mut next_closed = None;
                let mut next_loaded = false;
                let mut blend_block = None;
                let ordered = self.solved_contour_order(&contours);
                for i in ordered {
                    let contour = &contours[i];
                    if open
                        && phase > 0.0
                        && contour.closed
                        && let Some(trial) = self.solved_tangent_arrival(contour, wall)
                    {
                        self.commit_as(trial, PassFamily::OffsetRing);
                        continue;
                    }
                    let aligned = if contour.closed && contours.len() == 1 {
                        if let Some((entry, ray)) = core.zip(seam) {
                            align_at_seam(&contour.points, entry.seed, ray)
                        } else {
                            Some(loop_from_station(&contour.points, self.current()))
                        }
                    } else {
                        None
                    };
                    if !open && let Some(ref target) = aligned {
                        let from_entry = phase == 0.0 && previous.is_none();
                        match self.solved_blend(
                            previous.as_deref(),
                            target,
                            core.zip(seam),
                            radial_wall.as_deref(),
                            from_entry,
                            wall,
                            full_predecessor,
                        ) {
                            Ok(trial) => {
                                next_loaded = true;
                                self.commit_as(trial, PassFamily::OffsetRing);
                                next_closed = aligned;
                                continue;
                            }
                            Err(block) => blend_block = Some(block),
                        }
                    }
                    if self.cut_wall_family_front(contour.clone(), wall, &[], true)
                        && contours.len() == 1
                    {
                        next_loaded = true;
                        next_closed = Some(loop_from_station(&contour.points, self.current()));
                    }
                }
                if trace_work {
                    eprintln!(
                        "region={index} from={phase:.6} at={trial_phase:.6} passes={} stops={:?}",
                        self.pass_tags.len() - cuts,
                        self.stops[stops..]
                            .iter()
                            .map(|b| (b.at, b.reason))
                            .collect::<Vec<_>>()
                    );
                }
                if self.pass_tags.len() > cuts && self.stops.len() == stops {
                    accepted = Some((trial_phase, next_closed, next_loaded, contours.len()));
                    // Stop at the first proven rung. Bisection narrows the
                    // failed upper bound before accepting, without replaying
                    // a successful rung against an already changed stock.
                    break;
                }
                let no_cut = self.pass_tags.len() == cuts && self.stops.len() == stops;
                let geometry_only = self.stops.len() > stops
                    && self.stops[stops..].iter().all(|b| {
                        matches!(
                            b.reason,
                            "candidate crosses a committed cut outside a swept-clear link"
                                | "no clear tangent start on distance front"
                        )
                    });
                if partials < MAX_PARTIALS && !wall {
                    for block in &self.stops[stops..] {
                        if blocked_stations.len() < 12
                            && blocked_stations
                                .iter()
                                .all(|&p| distance(p, block.at) > self.radius * 0.55)
                        {
                            blocked_stations.push(block.at);
                        }
                    }
                    if !blocked_stations.is_empty() {
                        partial = Some(contours);
                    }
                }
                checkpoint.restore(self);
                if direct_wall {
                    continue;
                }
                if core.is_some()
                    && single_contour
                    && !wall
                    && let Some(block) = blend_block
                {
                    if block == "insufficient loaded cutting" {
                        lo = trial_phase;
                        if let Some(bound) = upper {
                            high = bound;
                        } else {
                            high = (trial_phase + (trial_phase - phase).max(0.016)).min(cap);
                            offset = true;
                        }
                    } else {
                        upper = Some(trial_phase);
                        high = trial_phase;
                    }
                    continue;
                }
                if (no_cut || geometry_only) && attempt < 2 && (trial_phase + PHASE_EPS) < cap {
                    high = (trial_phase + (trial_phase - phase).max(0.016)).min(cap);
                    offset = true;
                } else {
                    high = trial_phase;
                }
            }
            let Some((next, closed, loaded, branches)) = accepted else {
                if let Some(contours) = partial
                    && self.try_solved_partial(contours, &blocked_stations)
                {
                    partials += 1;
                    progress.advanced = true;
                    full_predecessor = false;
                    continue;
                }
                self.field_notice(
                    "solved_field_blocked",
                    self.current().unwrap_or(at),
                    "no admissible cutting rung in the deterministic level-selection bracket",
                );
                break;
            };
            let where_cut = self.current().unwrap_or(at);
            self.field_notice(
                if next == 1.0 {
                    "solved_field_wall"
                } else {
                    "solved_field_rung"
                },
                where_cut,
                "fitted contour passed live-stock chord replay",
            );
            progress.advanced = true;
            progress.phase = next;
            progress.rungs += 1;
            if next == 1.0 {
                progress.wall_branches = branches;
                progress.complete = true;
                break;
            }
            increment = next - phase;
            phase = next;
            previous = closed;
            full_predecessor = loaded;
        }
        progress.passes = self.pass_tags.len() - first_pass;
        progress
    }

    fn solved_contour_order(&self, contours: &[Contour]) -> Vec<usize> {
        let poses = contours
            .iter()
            .map(|contour| {
                let [x, y] = contour.points[0];
                RegionPose {
                    entry: PathPoint {
                        x,
                        y,
                        z_chart_depth: self.level.depth,
                        kind: crate::section::MoveKind::Plunge,
                    },
                    exit: if contour.closed {
                        [x, y]
                    } else {
                        *contour.points.last().unwrap()
                    },
                }
            })
            .collect::<Vec<_>>();
        self.region_order(&poses)
    }

    fn try_solved_partial(&mut self, contours: Vec<Contour>, blocked: &[Point]) -> bool {
        let cuts = self.pass_tags.len();
        let before = self.cut_mm;
        let checkpoint = RungCheckpoint::save(self);
        let mut routes = Vec::new();
        for contour in contours {
            let mut points = contour.points;
            let admissible = |point| {
                blocked
                    .iter()
                    .all(|&b| distance(point, b) > self.radius * 0.4)
            };
            if contour.closed {
                if let Some(i) = points.iter().position(|&point| !admissible(point)) {
                    points.rotate_left(i);
                } else {
                    routes.push(Contour {
                        points,
                        closed: true,
                    });
                    continue;
                }
            }
            routes.extend(
                points
                    .split(|&p| !admissible(p))
                    .filter(|route| route.len() >= 3)
                    .map(|route| Contour {
                        points: route.to_vec(),
                        closed: false,
                    }),
            );
        }
        if routes.is_empty() {
            return false;
        }
        for i in self.solved_contour_order(&routes) {
            self.cut_wall_family_front(routes[i].clone(), false, &[], true);
        }
        if self.pass_tags.len() == cuts || self.cut_mm - before < self.radius {
            checkpoint.restore(self);
            return false;
        }
        self.field_notice(
            "solved_field_partial",
            blocked[0],
            "a loaded stretch of the same level was trimmed away from the rejected chord",
        );
        true
    }

    fn solved_blend(
        &self,
        previous: Option<&[Point]>,
        target: &[Point],
        core: Option<(Core, Point)>,
        radial_wall: Option<&[(Point, f64)]>,
        entry: bool,
        wall: bool,
        full_predecessor: bool,
    ) -> Result<Trial, &'static str> {
        if !full_predecessor && !entry {
            return Err("no predecessor");
        }
        let current = self.current().ok_or("missing starting point")?;
        let count = radial_wall.map_or_else(
            || previous.map_or(80, |p| p.len().max(80)).max(target.len()),
            <[_]>::len,
        );
        let to = ArcLength::new(target);
        let from = previous.map(ArcLength::new);
        let mut chain = vec![current];
        for i in 1..=count {
            let t = i as f64 / count as f64;
            let k = (t / if entry { 0.23 } else { 0.38 }).min(1.0);
            let (from, to) = if let Some((e, _)) = core {
                let (spoke, limit) = radial_wall.ok_or("missing vector wall stations")?[i - 1];
                let (_, next) = ray_hit(target, e.seed, spoke).ok_or("missing radial station")?;
                let prior_radius = if let Some(previous) = previous {
                    let (_, point) = ray_hit(previous, e.seed, spoke)
                        .ok_or("missing preceding radial station")?;
                    dot(sub(point, e.seed), spoke).max(e.radius).min(limit)
                } else {
                    e.radius
                };
                let next_radius = dot(sub(next, e.seed), spoke).max(prior_radius).min(limit);
                (
                    add(e.seed, scale(spoke, prior_radius)),
                    add(e.seed, scale(spoke, next_radius)),
                )
            } else {
                (
                    from.as_ref().ok_or("missing previous contour")?.at(t),
                    to.at(t),
                )
            };
            chain.push(lerp(from, to, k * k * (3.0 - 2.0 * k)));
        }
        let chain = if core.is_some() { chain } else { fit(&chain) };
        if self
            .heading()
            .is_some_and(|h| dot(h, unit(sub(chain[1], current))) <= 0.985)
        {
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!("entry blend blocked at={current:?}: non-tangent entry");
            }
            return Err("non-tangent entry");
        }
        let mut trial = match self.wall_certificate(chain, Join::Continue, wall) {
            Ok(trial) => trial,
            Err(block) => {
                if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                    eprintln!(
                        "entry blend blocked at={:?}: {} guard={:?}",
                        block.at,
                        block.reason,
                        self.profile
                            .last_guard
                            .get()
                            .map(|g| (g.at, g.measured, g.limit))
                    );
                }
                return Err(block.reason);
            }
        };
        let required = if entry { 0.50 } else { 0.80 };
        if trial.engaged < required * trial.length {
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!(
                    "entry blend loaded fraction={} peak={}",
                    trial.engaged / trial.length,
                    trial.peak
                );
            }
            return Err("insufficient loaded cutting");
        }
        trial.spiral = true;
        Ok(trial)
    }

    fn solved_tangent_arrival(&self, contour: &Contour, wall: bool) -> Option<Trial> {
        let current = self.current()?;
        let heading = self.heading()?;
        let points = loop_from_station(&contour.points, Some(current));
        let offset = sub(current, points[0]);
        let tangent = unit(sub(points[1], points[0]));
        if distance(current, points[0]) > self.step * 1.5
            || dot(heading, tangent) < 0.96
            || dot(offset, left(tangent)) < -self.material.pitch
        {
            return None;
        }
        for length in [self.radius, 2.0 * self.radius] {
            let mut chain = vec![current];
            let mut s = 0.0;
            for i in 1..=points.len() {
                let point = points[i % points.len()];
                s += distance(points[i - 1], point);
                let u = (s / length).min(1.0);
                // Cubic Hermite displacement. It starts tangent to the
                // actual cut and reaches the new level set with zero drift.
                let position = (1.0 - u).powi(2) * (1.0 + 2.0 * u);
                let slope = s * (1.0 - u).powi(2);
                chain.push(add(
                    point,
                    add(scale(offset, position), scale(sub(heading, tangent), slope)),
                ));
            }
            if let Ok(mut trial) = self.wall_certificate(chain, Join::Continue, wall) {
                trial.spiral = true;
                if wall {
                    trial.wall_contour_start = Some(0);
                }
                return Some(trial);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annular_poisson_has_two_raw_loops_at_one_low_level() {
        let ring = [[-8.0, -8.0], [8.0, -8.0], [8.0, 8.0], [-8.0, 8.0]];
        let field = Grid::solve(&ring, 0.5, 1.0, |p| {
            if (2.5..7.0).contains(&distance(p, [0.0; 2])) {
                Cell::Unknown
            } else {
                Cell::Boundary(0.0)
            }
        })
        .unwrap();
        let contours = field.trace(0.75);
        assert_eq!(contours.len(), 2);
        assert!(
            contours
                .iter()
                .all(|c| c.closed && contains(&c.points, [0.0; 2]))
        );
        assert!(area(&contours[0].points) * area(&contours[1].points) < 0.0);
    }

    #[test]
    fn discrete_saddle_can_separate_two_wall_contours() {
        let ring = [[-8.0, -8.0], [8.0, -8.0], [8.0, 8.0], [-8.0, 8.0]];
        let seeds = [[-2.0, 0.0], [2.0, 0.0]];
        let field = Grid::solve(&ring, 0.5, 0.0, |p| {
            if seeds.iter().any(|&s| distance(s, p) <= 1.0) {
                Cell::Boundary(1.0)
            } else if contains(&ring, p) {
                Cell::Unknown
            } else {
                Cell::Boundary(0.0)
            }
        })
        .unwrap();
        let found = saddles(&field, 1.0);
        let &(critical, _) = found
            .iter()
            .find(|(_, p)| distance(*p, [0.0; 2]) < 0.51)
            .unwrap();
        let wall_loops = |phase| {
            field
                .trace(phase)
                .into_iter()
                .filter(|c| c.closed && seeds.iter().any(|&p| contains(&c.points, p)))
                .count()
        };
        assert_eq!(wall_loops(critical - 0.02), 1);
        assert_eq!(wall_loops(critical + 0.02), 2);
    }
}
