//! Live-stock selection of contours from elliptic centre-domain fields.
use crate::section::{PassFamily, PathPoint, Point};

use super::{
    EPS, Equation, Join, MAX_VERTICES, Planner, Stage, Trial, Work,
    contour::Contour,
    fronts_pde::{Cell, Grid, area, boss_offsets, fit},
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    order::RegionPose,
    pocket::{ArcLength, align_at_seam, contains},
    ring::LAP_LOADED_LENGTH,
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
}

struct RegionGrid {
    grid: Grid,
    equation: Equation,
    scale: f64,
    critical: Vec<(f64, Point)>,
    wall_seeds: Vec<Point>,
}

impl RegionGrid {
    fn new(planner: &Planner<'_>, index: usize, core: Option<Core>, open: bool) -> Option<Self> {
        let rings = &planner.level.section.centre_domain_polylines;
        let outer = &rings[index];
        let bosses = boss_offsets(rings, index);
        let equation = planner.front_mode.solved?;
        let poisson = matches!(equation, Equation::Poisson);
        let coarse = planner.radius / 8.0;
        // A narrow legal neck can disappear when both banks round to
        // adjacent wall nodes. Anchor a lattice station inside the
        // narrowest vector neck when its width is below one coarse pitch.
        let neck = narrowest_neck(&bosses).filter(|(_, width)| *width < coarse);
        // Solve the complementary potential for Laplace to retain
        // precision in narrow necks near the u = 1 wall plateau.
        let clear_value = if poisson { 0.0 } else { 1.0 };
        let mut grid = Grid::solve_aligned(
            outer,
            coarse,
            if poisson { 1.0 } else { 0.0 },
            neck.map(|(p, _)| p),
            |p| {
                if open && !contains(outer, p) {
                    return Cell::Boundary(clear_value);
                }
                let protected = if open {
                    planner.field.sample_clearance(p) < coarse
                        && bosses.iter().any(|(wall, _)| contains(wall, p))
                } else {
                    !contains(outer, p) || bosses.iter().any(|(wall, _)| contains(wall, p))
                };
                if protected {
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
        if let Some((p, width)) = neck
            && std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some()
        {
            let origin = grid.point(0, 0);
            let [x, y] =
                [0, 1].map(|axis| ((p[axis] - origin[axis]) / grid.pitch).round() as usize);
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
                let at = add(grid.point(x, y), [t * grid.pitch, s * grid.pitch]);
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

fn prepare(contour: Contour, spacing: f64, wall: bool) -> Option<Contour> {
    if wall {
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
        if !open && result.complete {
            result.complete = self.pocket_residue_samples(index, 4) < 4;
        }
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

    fn attempt_solved_region(&mut self, index: usize, core: Option<Core>, open: bool) -> Progress {
        let region = WallRegion::new(self, index);
        let at = self
            .current()
            .unwrap_or(self.level.section.centre_domain_polylines[index][0]);
        let field = {
            let _timer = self.profile.measure(Stage::Fields);
            RegionGrid::new(self, index, core, open)
        };
        let Some(field) = field else {
            self.field_notice(
                "solved_field_unavailable",
                at,
                "no converged nonconstant field at the coarse pitch",
            );
            return Progress::default();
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
        let mut previous: Option<Vec<Point>> = None;
        let mut full_predecessor = false;
        let mut phase = 0.0;
        let mut increment = 0.08;
        let mut progress = Progress::default();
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
            let lo = phase;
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
                let checkpoint = RungCheckpoint::save(self);
                let cuts = self.pass_tags.len();
                let stops = self.stops.len();
                let mut next_closed = None;
                let mut next_loaded = false;
                let ordered = self.solved_contour_order(&contours);
                for i in ordered {
                    let contour = &contours[i];
                    let aligned = if contour.closed && contours.len() == 1 {
                        if let Some((entry, ray)) = core.zip(seam).filter(|_| previous.is_none()) {
                            align_at_seam(&contour.points, entry.seed, ray)
                        } else {
                            Some(loop_from_station(&contour.points, self.current()))
                        }
                    } else {
                        None
                    };
                    if let Some(ref target) = aligned {
                        let from_entry = core.filter(|_| phase == 0.0 && previous.is_none());
                        if let Some(trial) = self.solved_blend(
                            previous.as_deref(),
                            target,
                            from_entry,
                            wall,
                            full_predecessor,
                        ) {
                            next_loaded = true;
                            self.commit_as(trial, PassFamily::OffsetRing);
                            next_closed = aligned;
                            continue;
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
                    accepted = Some((trial_phase, next_closed, next_loaded));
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
                if (no_cut || geometry_only) && attempt < 2 && (trial_phase + PHASE_EPS) < cap {
                    high = (trial_phase + (trial_phase - phase).max(0.016)).min(cap);
                    offset = true;
                } else {
                    high = trial_phase;
                }
            }
            let Some((next, closed, loaded)) = accepted else {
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
            if next == 1.0 {
                progress.complete = true;
                break;
            }
            increment = next - phase;
            phase = next;
            previous = closed;
            full_predecessor = loaded;
        }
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
        entry: Option<Core>,
        wall: bool,
        full_predecessor: bool,
    ) -> Option<Trial> {
        if wall || (!full_predecessor && entry.is_none()) {
            return None;
        }
        let current = self.current()?;
        let count = previous.map_or(64, |p| p.len()).max(target.len());
        let target = ArcLength::new(target);
        let from = previous.map(ArcLength::new);
        let entry_ray = entry.map(|e| unit(sub(current, e.seed)));
        let mut chain = vec![current];
        for i in 1..=count {
            let t = i as f64 / count as f64;
            let k = (t / 0.38).min(1.0);
            let from = if let Some(from) = &from {
                from.at(t)
            } else {
                let e = entry?;
                let ray = entry_ray?;
                let angle = t * std::f64::consts::TAU;
                add(
                    e.seed,
                    scale(
                        add(scale(ray, angle.cos()), scale(left(ray), angle.sin())),
                        e.radius,
                    ),
                )
            };
            chain.push(lerp(from, target.at(t), k * k * (3.0 - 2.0 * k)));
        }
        let chain = fit(&chain);
        if self
            .heading()
            .is_some_and(|h| dot(h, unit(sub(chain[1], current))) <= 0.985)
        {
            return None;
        }
        let mut trial = self.wall_certificate(chain, Join::Continue, false).ok()?;
        if trial.loaded < LAP_LOADED_LENGTH * trial.length {
            return None;
        }
        trial.spiral = full_predecessor;
        Some(trial)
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
