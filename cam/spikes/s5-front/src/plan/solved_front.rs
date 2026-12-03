//! Live-stock selection of contours from elliptic centre-domain fields.
use crate::section::{PassFamily, PathPoint, Point};

#[path = "harmonic_front.rs"]
mod harmonic_front;
pub(super) use harmonic_front::LeftoverRegion;
use serde::Serialize;
use std::{collections::BTreeMap, time::Instant};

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
const MAX_RUNG_TRIALS: usize = 100;
const BISECTIONS: usize = 6;
const MAX_PARTIALS: usize = 8;
const WALL_MARGIN: f64 = 0.025;
const PHASE_EPS: f64 = 1.0 / 4096.0;
const LINEAR_COMPLEMENT: f64 = 0.03;
const MIN_COMPLEMENT: f64 = 1e-26;
const NECK_RADIUS_FRACTION: f64 = 1.0 / 8.0;

#[derive(Default)]
pub(super) struct Progress {
    pub(super) advanced: bool,
    pub(super) complete: bool,
    field_owned: bool,
    phase: f64,
    complement: Option<f64>,
    rungs: usize,
    passes: usize,
    wall_branches: usize,
    grid: Option<[usize; 2]>,
    solve_ms: f64,
    neck: Option<(Point, f64)>,
    contour_values: usize,
    rung_trials: usize,
    active_nodes: usize,
    active_components: usize,
    solve_iterations: usize,
    neck_updates: usize,
    neck_complement: Option<[f64; 5]>,
    exact_front_trials: usize,
    harmonic_chord_checks: usize,
    accepted_front_chains: usize,
    trimmed_mm: f64,
    pocket_recovery: Option<PocketRecovery>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum PocketRecovery {
    Ineligible,
    Unneeded,
    Refused,
    Committed,
}

#[derive(Clone, Serialize)]
pub(super) struct SolvedAttempt {
    region: usize,
    open: bool,
    grid: Option<[usize; 2]>,
    solve_ms: f64,
    nearest_sub_pitch_neck: Option<(Point, f64)>,
    phase: f64,
    complement: Option<f64>,
    rungs: usize,
    passes: usize,
    wall_branches: usize,
    complete: bool,
    field_owned: bool,
    contour_values: usize,
    rung_trials: usize,
    active_nodes: usize,
    active_components: usize,
    solve_iterations: usize,
    neck_updates: usize,
    neck_complement: Option<[f64; 5]>,
    exact_front_trials: usize,
    harmonic_chord_checks: usize,
    accepted_front_chains: usize,
    trimmed_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pocket_recovery: Option<PocketRecovery>,
}

impl SolvedAttempt {
    pub(super) fn restore_chart(&mut self, chart: super::Chart) {
        if let Some((point, width)) = &mut self.nearest_sub_pitch_neck {
            *point = chart.world(*point);
            *width *= chart.mm_per_unit;
        }
        self.trimmed_mm *= chart.mm_per_unit;
    }
}

struct RegionGrid {
    grid: Grid,
    equation: Equation,
    scale: f64,
    critical: Vec<(f64, Point)>,
    wall_limit: f64,
    stretch_neck: bool,
    wall_seeds: Vec<Point>,
    neck: Option<(Point, f64)>,
    neck_complement: Option<[f64; 5]>,
    channel: Option<Neck>,
}

#[derive(Clone, Copy)]
struct Neck {
    sides: [Point; 2],
    width: f64,
}

impl Neck {
    fn midpoint(self) -> Point {
        lerp(self.sides[0], self.sides[1], 0.5)
    }

    fn axis(self) -> Point {
        left(unit(sub(self.sides[1], self.sides[0])))
    }

    fn blocks(self, at: Point, collar: f64) -> bool {
        segment_distance(at, self.sides[0], self.sides[1]) <= collar
    }
}

impl RegionGrid {
    fn new(
        planner: &Planner<'_>,
        index: usize,
        core: Option<Core>,
        open: bool,
        use_swept_boundary: bool,
    ) -> Option<Self> {
        let rings = &planner.level.section.centre_domain_polylines;
        let outer = &rings[index];
        let bosses = boss_offsets(rings, index);
        let equation = planner.front_mode.solved?;
        let poisson = matches!(equation, Equation::Poisson);
        let trimmed = !poisson && planner.front_mode.inspect_incomplete;
        let coarse = planner.radius / if trimmed && core.is_some() { 16.0 } else { 8.0 };
        // Resolve the narrowest vector neck before tracing. Gaps narrower
        // than the classification threshold become a separate channel.
        // The exact centre domain still owns every cutting certificate.
        let classified = narrowest_neck(&bosses)
            .filter(|neck| neck.width < 2.0 * std::f64::consts::SQRT_2 * coarse);
        let neck = classified.map(|neck| (neck.midpoint(), neck.width));
        let channel = classified.filter(|neck| {
            neck.width
                < planner.radius
                    * if trimmed {
                        NECK_RADIUS_FRACTION
                    } else {
                        1.0 / 32.0
                    }
        });
        let refined_neck = if channel.is_none() { neck } else { None };
        let envelope = Polygon::new(std::slice::from_ref(outer));
        let wall_rings = bosses
            .iter()
            .map(|(wall, _)| wall.to_vec())
            .collect::<Vec<_>>();
        let walls = Polygon::new(&wall_rings);
        let neck_walls = refined_neck.map(|_| {
            wall_rings
                .iter()
                .map(|ring| Polygon::new(std::slice::from_ref(ring)))
                .collect::<Vec<_>>()
        });
        // Solve the complementary potential for Laplace to retain
        // precision in narrow necks near the u = 1 wall plateau.
        let clear_value = if poisson { 0.0 } else { 1.0 };
        let source = if poisson { 1.0 } else { 0.0 };
        let mask = |p| {
            let between_walls = || {
                neck_walls.as_ref().is_some_and(|walls| {
                    walls
                        .iter()
                        .filter(|wall| wall.near_boundary(p, 2.0 * coarse))
                        .take(2)
                        .count()
                        == 2
                })
            };
            let guard = 0.55 * coarse;
            if !envelope.contains(p) {
                Cell::Boundary(if open { clear_value } else { 0.0 })
            } else if walls.contains(p)
                || (open && walls.near_boundary(p, guard) && !between_walls())
                || (!open && envelope.near_boundary(p, guard))
                || channel.is_some_and(|neck| neck.blocks(p, coarse))
            {
                Cell::Boundary(0.0)
            } else if core.is_some_and(|entry| distance(entry.seed, p) <= entry.radius)
                || ((open || core.is_none() || !trimmed) && {
                    let clearance = planner.field.sample_distance(p);
                    clearance > planner.radius + coarse
                        || (use_swept_boundary
                            && clearance > planner.radius - coarse
                            && planner.material.clear_capsule(p, p, planner.radius))
                })
            {
                Cell::Boundary(clear_value)
            } else {
                Cell::Unknown
            }
        };
        let split = trimmed && channel.is_some();
        let mut grid = Grid::solve_region(
            outer,
            coarse,
            source,
            if split { neck } else { refined_neck },
            split,
            planner.geometry_chart,
            mask,
        )?;
        let neck_complement = neck.and_then(|(p, width)| {
            let [x, y] = grid.nearest_station(p);
            if x == 0 || x + 1 >= grid.width || y == 0 || y + 1 >= grid.height {
                return None;
            }
            let i = y * grid.width + x;
            let values = [i, i - 1, i + 1, i - grid.width, i + grid.width].map(|j| grid.values[j]);
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!(
                    "region={index} wall neck={p:?} width={width:.6} complement (centre, left, right, below, above)={values:?}"
                );
            }
            Some(values)
        });
        if !poisson {
            for value in &mut grid.values {
                *value = -value.clamp(0.0, 1.0);
            }
        }
        let scale = if poisson {
            grid.values.iter().copied().fold(0.0, f64::max)
        } else {
            1.0
        };
        let base = if poisson { 0.0 } else { -1.0 };
        if scale <= EPS
            || !grid
                .values
                .iter()
                .any(|v| *v > base + EPS && *v < base + scale - EPS)
        {
            return None;
        }
        let stretch_neck = !poisson && neck.is_some();
        let wall_limit = if stretch_neck {
            neck_search_phase(MIN_COMPLEMENT)
        } else {
            1.0
        };
        let mut critical: Vec<_> = saddles(&grid, base, scale)
            .into_iter()
            .map(|(value, p)| {
                let phase = if stretch_neck {
                    neck_search_phase(-value)
                } else {
                    (value - base) / scale
                };
                (phase, p)
            })
            .filter(|(phase, _)| *phase < wall_limit)
            .collect();
        critical.dedup_by(|a, b| (a.0 - b.0).abs() <= PHASE_EPS);
        let wall_seeds = bosses.iter().map(|&(_, seed)| seed).collect();
        Some(Self {
            grid,
            equation,
            scale,
            critical,
            wall_limit,
            stretch_neck,
            wall_seeds,
            neck,
            neck_complement,
            channel,
        })
    }

    fn contours(&self, phase: f64, open: bool, seed: Option<Point>) -> Vec<Contour> {
        let iso = match self.equation {
            Equation::Laplace => -self.complement(phase),
            Equation::Poisson => phase * self.scale,
        };
        let raw = self.grid.trace(iso);
        super::orientation_trace::fronts("traced isolines", iso, &raw);
        let contours: Vec<_> = raw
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
            .collect();
        super::orientation_trace::fronts("eligible isolines", iso, &contours);
        contours
    }

    fn complement(&self, phase: f64) -> f64 {
        let transition = 1.0 - LINEAR_COMPLEMENT;
        if !self.stretch_neck || phase <= transition {
            1.0 - phase
        } else {
            LINEAR_COMPLEMENT * (-(phase - transition) / LINEAR_COMPLEMENT).exp()
        }
    }

    fn phase_cap(&self, phase: f64) -> f64 {
        let Some(&(next, _)) = self.critical.iter().find(|(c, _)| *c > phase + PHASE_EPS) else {
            return self.wall_limit;
        };
        // The critical contour itself has no well-defined tangent. Switch
        // branches across a scalar interval less than the bisection resolution.
        (next + PHASE_EPS).min(self.wall_limit)
    }
}

// Bisection stays linear through the ordinary phase range. Close to
// the wall it brackets the same scalar values in complementary log space.
fn neck_search_phase(complement: f64) -> f64 {
    if complement >= LINEAR_COMPLEMENT {
        1.0 - complement
    } else {
        1.0 - LINEAR_COMPLEMENT + LINEAR_COMPLEMENT * (LINEAR_COMPLEMENT / complement).ln()
    }
}

fn narrowest_neck(walls: &[(&[Point], Point)]) -> Option<Neck> {
    let mut closest: Option<Neck> = None;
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
                        let width = distance(p, q);
                        if width > EPS && closest.is_none_or(|best| width < best.width) {
                            closest = Some(Neck {
                                sides: [p, q],
                                width,
                            });
                        }
                    }
                }
            }
        }
    }
    closest
}

fn saddles(grid: &Grid, base: f64, scale: f64) -> Vec<(f64, Point)> {
    let mut found = Vec::new();
    for y in 1..grid.height - 1 {
        for x in 1..grid.width - 1 {
            let i = y * grid.width + x;
            let centre = grid.values[i];
            if centre <= base || centre >= base + scale {
                continue;
            }
            let neighbors =
                [i - 1, i - grid.width, i + 1, i + grid.width].map(|j| grid.values[j] - centre);
            let tolerance =
                neighbors.iter().map(|v| v.abs()).fold(0.0, f64::max) * 32.0 * f64::EPSILON;
            if neighbors.iter().all(|d| d.abs() > tolerance)
                && neighbors[0].signum() == neighbors[2].signum()
                && neighbors[1].signum() == neighbors[3].signum()
                && neighbors[0].signum() != neighbors[1].signum()
            {
                found.push((centre, grid.point(x, y)));
            }
        }
    }
    for y in 0..grid.height - 1 {
        for x in 0..grid.width - 1 {
            let i = y * grid.width + x;
            let [a, b, c, d] =
                [i, i + 1, i + grid.width, i + grid.width + 1].map(|j| grid.values[j]);
            let cross = (d - c) - (b - a);
            let spread = (d - a).abs().max((c - b).abs()).max((b - a).abs());
            if cross.abs() <= 32.0 * f64::EPSILON * spread {
                continue;
            }
            let t = (a - c) / cross;
            let s = (a - b) / cross;
            if (0.0..1.0).contains(&t) && (0.0..1.0).contains(&s) {
                let (lo, hi) = (grid.point(x, y), grid.point(x + 1, y + 1));
                let at = [lo[0] + t * (hi[0] - lo[0]), lo[1] + s * (hi[1] - lo[1])];
                let value = a + (b - a) * t;
                if value > base && value < base + scale {
                    found.push((value, at));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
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
            complement: Some(0.0),
            rungs: 1,
            passes: 1,
            wall_branches: 1,
            complete: true,
            field_owned: true,
            contour_values: 0,
            rung_trials: 0,
            active_nodes: 0,
            active_components: 0,
            solve_iterations: 0,
            neck_updates: 0,
            neck_complement: None,
            exact_front_trials: 0,
            harmonic_chord_checks: 0,
            accepted_front_chains: 0,
            trimmed_mm: 0.0,
            pocket_recovery: None,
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
            if result.complete || result.field_owned {
                self.solved_complete.push(i);
            }
        }
    }

    pub(super) fn solve_pocket_region(&mut self, index: usize, core: Core) -> Progress {
        let mut result = self.solve_region(index, Some(core), false);
        // Entry owns the old fallback dispatch. A field-owned pocket has
        // already attempted its exact wall and recorded any remaining gaps.
        result.complete |= result.field_owned;
        result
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
            complement: result.complement,
            rungs: result.rungs,
            passes: result.passes,
            wall_branches: result.wall_branches,
            complete: result.complete,
            field_owned: result.field_owned,
            contour_values: result.contour_values,
            rung_trials: result.rung_trials,
            active_nodes: result.active_nodes,
            active_components: result.active_components,
            solve_iterations: result.solve_iterations,
            neck_updates: result.neck_updates,
            neck_complement: result.neck_complement,
            exact_front_trials: result.exact_front_trials,
            harmonic_chord_checks: result.harmonic_chord_checks,
            accepted_front_chains: result.accepted_front_chains,
            trimmed_mm: result.trimmed_mm,
            pocket_recovery: result.pocket_recovery,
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
            RegionGrid::new(self, index, core, open, false)
        };
        super::orientation_trace::harmonic(field.as_ref().map(|field| &field.grid));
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
        if matches!(field.equation, Equation::Laplace) && self.front_mode.inspect_incomplete {
            return self.follow_harmonic_fronts(index, core, open, at, solve_ms, &field);
        }
        for &(critical, point) in &field.critical {
            self.field_notice(
                "solved_field_saddle",
                point,
                "discrete or bilinear gradient changes sign across the saddle",
            );
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                let v = field.complement(critical);
                eprintln!(
                    "region={index} critical phase={critical:.9} complement={v:.6e} at={point:?}"
                );
                if field.stretch_neck {
                    let branches = [critical - PHASE_EPS, critical + PHASE_EPS].map(|phase| {
                        field
                            .contours(phase, open, core.map(|entry| entry.seed))
                            .len()
                    });
                    eprintln!("region={index} critical branches before/after={branches:?}");
                }
            }
        }
        let exact_wall = region.parallel_boundary(WALL_MARGIN);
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
            let wall = exact_wall
                .iter()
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
            active_nodes: field.grid.active_nodes,
            active_components: field.grid.active_components,
            solve_iterations: field.grid.iterations,
            neck_updates: field.grid.neck_updates,
            neck_complement: field.neck_complement,
            solve_ms,
            ..Progress::default()
        };
        let first_pass = self.pass_tags.len();
        let mut partials = 0;
        let mut traced = BTreeMap::new();
        let trace_work = std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some();
        for _ in 0..MAX_RUNGS {
            let cap = field.phase_cap(phase);
            let step: f64 = increment;
            let mut high = (phase + (step * 1.5).max(0.016)).min(cap);
            if field.wall_limit - high <= PHASE_EPS {
                high = field.wall_limit;
            }
            let mut accepted = None;
            let mut partial = None;
            let mut blocked_stations: Vec<Point> = Vec::new();
            let mut lo = phase;
            let mut upper: Option<f64> = None;
            let mut offset = false;
            let mut tried = Vec::new();
            // Retry near the clear side on overload. A non-cutting or
            // geometrically blocked candidate can require a larger phase
            // increment before the bracket contains an admissible rung.
            let wall_first = phase == 0.0
                && open
                && matches!(field.equation, Equation::Laplace)
                && field.wall_seeds.len() == 1
                && field.critical.is_empty();
            for attempt in 0..=BISECTIONS + usize::from(wall_first) {
                if progress.rung_trials == MAX_RUNG_TRIALS {
                    break;
                }
                let direct_wall = attempt == 0 && wall_first;
                let trial_phase = if direct_wall {
                    field.wall_limit
                } else if attempt == usize::from(wall_first) || offset {
                    high
                } else {
                    (lo + high) * 0.5
                };
                offset = false;
                if trial_phase - lo < PHASE_EPS {
                    break;
                }
                let wall = trial_phase == field.wall_limit;
                let phase_key = trial_phase.to_bits();
                if tried.contains(&phase_key) {
                    high = trial_phase;
                    continue;
                }
                tried.push(phase_key);
                let contours = traced.entry(phase_key).or_insert_with(|| {
                    progress.contour_values += 1;
                    self.profile.count(Work::ContourTraces);
                    let _timer = self.profile.measure(Stage::Tracing);
                    if wall && matches!(field.equation, Equation::Laplace) {
                        exact_wall.clone()
                    } else if wall {
                        Vec::new()
                    } else {
                        field.contours(trial_phase, open, core.map(|entry| entry.seed))
                    }
                    .into_iter()
                    .filter_map(|c| prepare(c, 0.55 * self.spacing, wall))
                    .collect::<Vec<_>>()
                });
                progress.rung_trials += 1;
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
                let mut checkpoint = (!single_contour).then(|| RungCheckpoint::save(self));
                let cuts = self.pass_tags.len();
                let stops = self.stops.len();
                let mut next_closed = None;
                let mut next_loaded = false;
                let mut wall_branches = 0;
                let mut blend_block = None;
                let ordered = self.solved_contour_order(contours);
                for i in ordered {
                    let contour = &contours[i];
                    if open
                        && phase > 0.0
                        && contour.closed
                        && let Some(trial) = self.solved_tangent_arrival(contour, wall)
                    {
                        self.commit_as(trial, PassFamily::OffsetRing);
                        wall_branches += usize::from(wall);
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
                    if !open
                        && !wall
                        && let Some(ref target) = aligned
                    {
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
                    if checkpoint.is_none() {
                        checkpoint = Some(RungCheckpoint::save(self));
                    }
                    let before_branch = self.pass_tags.len();
                    if self.cut_wall_family_front(contour.clone(), wall, &[], true)
                        && contours.len() == 1
                    {
                        next_loaded = true;
                        next_closed = Some(loop_from_station(&contour.points, self.current()));
                    }
                    wall_branches += usize::from(wall && self.pass_tags.len() > before_branch);
                }
                if trace_work {
                    eprintln!(
                        "region={index} from={phase:.6} at={trial_phase:.6} contours={:?} passes={} stops={:?}",
                        contours
                            .iter()
                            .map(|c| (c.closed, c.points.len()))
                            .collect::<Vec<_>>(),
                        self.pass_tags.len() - cuts,
                        self.stops[stops..]
                            .iter()
                            .map(|b| (b.at, b.reason))
                            .collect::<Vec<_>>()
                    );
                }
                if self.pass_tags.len() > cuts && self.stops.len() == stops {
                    accepted = Some((trial_phase, next_closed, next_loaded, wall_branches));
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
                        partial = Some(contours.clone());
                    }
                }
                if let Some(checkpoint) = checkpoint {
                    checkpoint.restore(self);
                }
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
                if next == field.wall_limit {
                    "solved_field_wall"
                } else {
                    "solved_field_rung"
                },
                where_cut,
                "fitted contour passed live-stock chord replay",
            );
            progress.advanced = true;
            let wall = next == field.wall_limit;
            progress.phase = if wall {
                1.0
            } else if field.stretch_neck {
                1.0 - field.complement(next)
            } else {
                next
            };
            if matches!(field.equation, Equation::Laplace) {
                progress.complement = Some(if wall { 0.0 } else { field.complement(next) });
            }
            progress.rungs += 1;
            if wall {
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
        let points = &contour.points;
        let n = points.len();
        let mut stations = Vec::new();
        for (i, (&a, &b)) in points.iter().zip(points.iter().cycle().skip(1)).enumerate() {
            let edge = sub(b, a);
            let len = distance(a, b);
            if len <= EPS {
                continue;
            }
            let tangent = scale(edge, len.recip());
            let f = (dot(sub(current, a), tangent) / len).clamp(0.0, 1.0);
            let station = lerp(a, b, f);
            let offset = sub(current, station);
            if distance(current, station) <= self.step * 1.5
                && dot(heading, tangent) >= 0.85
                && dot(offset, left(tangent)) >= -0.04
            {
                stations.push((i, station, tangent));
            }
        }
        stations.sort_by(|a, b| distance(current, a.1).total_cmp(&distance(current, b.1)));
        for (i, seam, tangent) in stations.into_iter().take(3) {
            let offset = sub(current, seam);
            for length in [self.radius, 2.0 * self.radius, 0.5 * self.radius] {
                let mut chain = vec![current];
                let mut s = 0.0;
                let route = (1..=n).map(|j| points[(i + j) % n]).chain([seam]);
                let mut last = seam;
                let mut wall_start = None;
                let mut skipped_wall = Vec::new();
                for point in route {
                    let ds = distance(last, point);
                    last = point;
                    if ds < 0.12 * self.spacing {
                        continue;
                    }
                    s += ds;
                    let u = (s / length).min(1.0);
                    // The displacement starts on the actual predecessor,
                    // tangent to its outgoing chord, then decays to zero.
                    let position = (1.0 - u).powi(2) * (1.0 + 2.0 * u);
                    let slope = s * (1.0 - u).powi(2);
                    if u == 1.0 {
                        wall_start.get_or_insert(chain.len());
                    } else if wall {
                        skipped_wall.push(point);
                    }
                    chain.push(add(
                        point,
                        add(scale(offset, position), scale(sub(heading, tangent), slope)),
                    ));
                }
                chain.extend(skipped_wall);
                if let Ok(mut trial) = self.wall_certificate(chain, Join::Continue, wall) {
                    trial.spiral = true;
                    if wall {
                        trial.wall_contour_start = wall_start.map(|j| j.saturating_sub(1));
                    }
                    return Some(trial);
                }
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
    fn a_dirichlet_neck_cut_solves_disconnected_stencils_independently() {
        let ring = [[-3.0, -3.0], [3.0, -3.0], [3.0, 3.0], [-3.0, 3.0]];
        let grid = Grid::solve_partitioned(&ring, 0.5, 0.0, None, |[x, y]| {
            if x.abs() < 3.0 && y.abs() < 3.0 && x.abs() > 0.1 {
                Cell::Unknown
            } else {
                Cell::Boundary(if x > 0.0 { 1.0 } else { 0.0 })
            }
        })
        .unwrap();
        let at = |p| {
            let [x, y] = grid.nearest_station(p);
            grid.values[y * grid.width + x]
        };
        assert_eq!(grid.active_components, 2);
        assert_eq!(at([-1.0, 0.0]), 0.0);
        assert!(at([2.0, 0.0]) > at([0.5, 0.0]));
    }

    #[test]
    fn discrete_saddle_can_separate_two_wall_contours() {
        let ring = [[-8.0, -8.0], [8.0, -8.0], [8.0, 8.0], [-8.0, 8.0]];
        let seeds = [[-2.0, 0.0], [2.0, 0.0]];
        let mut field = Grid::solve(&ring, 0.5, 0.0, |p| {
            if seeds.iter().any(|&s| distance(s, p) <= 1.0) {
                Cell::Boundary(1.0)
            } else if contains(&ring, p) {
                Cell::Unknown
            } else {
                Cell::Boundary(0.0)
            }
        })
        .unwrap();
        let found = saddles(&field, 0.0, 1.0);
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

        let complement = 1e-21;
        for value in &mut field.values {
            *value = (*value - 1.0) * complement;
        }
        let found = saddles(&field, -complement, complement);
        let &(tiny_saddle, _) = found
            .iter()
            .find(|(_, p)| distance(*p, [0.0; 2]) < 0.51)
            .unwrap();
        assert!((tiny_saddle / complement + 1.0 - critical).abs() < 1e-12);
        assert_eq!(1.0 + tiny_saddle, 1.0);
        let before = neck_search_phase(-tiny_saddle * 1.10);
        let after = neck_search_phase(-tiny_saddle * 0.90);
        assert!(after - before > PHASE_EPS);
    }
}
