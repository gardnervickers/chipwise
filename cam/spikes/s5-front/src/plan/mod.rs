//! Deterministic front following for independently dumped planar sections.
mod contour;
mod fallback;
mod field;
mod front;
mod geometry;
mod material;
mod motion;
mod profile;
mod ring;
#[cfg(test)]
mod tests;

use std::{collections::HashMap, rc::Rc, time::Instant};

use serde::Serialize;

use crate::{
    eval::{EngagementAngles, engagement_angles, engagement_degrees},
    section::{Level, MoveKind, Path, PathPoint, Point},
};

use contour::Contour;
use field::Field;
use geometry::{add, distance, lerp, segment_distance, sub, unit};
use material::Material;
use profile::{Profile, Stage};

const LINK_MARGIN: f64 = 0.05;
const MAX_PASSES: usize = 120;
const MAX_VERTICES: usize = 3200;
const MAX_STARTS: usize = 80;
const EPS: f64 = 1e-8;
const MAX_ENTRY_AXIAL_FINISH: f64 = 0.05;

#[derive(Serialize)]
pub(crate) struct Planned {
    after_path: Path,
    fallbacks: Vec<Notice>,
    gaps: Vec<Gap>,
    finish_stretches: Vec<Finish>,
    finish_stretch_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
    #[serde(flatten)]
    ring_stats: RingStats,
    plan_wall_ms: f64,
    plan_threads: usize,
    plan_profile: &'static str,
    stage_ms: profile::StageMs,
}

#[derive(Default, Serialize)]
struct RingStats {
    open_strip_passes: usize,
    open_strip_down_returns: usize,
    notch_cleanup_passes: usize,
}

#[derive(Serialize)]
struct Notice {
    kind: &'static str,
    location: Point,
    reason: &'static str,
}

#[derive(Serialize)]
struct Gap {
    kind: &'static str,
    location: Point,
    reason: &'static str,
    area_mm2: f64,
}

#[derive(Clone, Serialize)]
struct Finish {
    from: Point,
    to: Point,
    length_mm: f64,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    at: Point,
    reason: &'static str,
}

struct Planner<'a> {
    level: &'a Level,
    profile: Rc<Profile>,
    field: Field,
    material: Material,
    path: Path,
    angles: EngagementAngles,
    aim: f64,
    radius: f64,
    step: f64,
    spacing: f64,
    safe_z: f64,
    labels: Vec<usize>,
    components: usize,
    fallbacks: Vec<Notice>,
    stops: Vec<Block>,
    finish_stretches: Vec<Finish>,
    cut_mm: f64,
    finish_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
    ring_stats: RingStats,
}

pub(crate) fn plan(level: &Level) -> Result<Planned, String> {
    let started = Instant::now();
    let profile = Rc::new(Profile::default());
    let fields = profile.measure(Stage::Fields);
    level.validate(&level.before_path)?;
    let field = Field::new(level)?;
    let components = field.components();
    let spacing = (level.tool_radius / 8.0).max(1.5 * field.pitch);
    let mut labels = vec![usize::MAX; field.remaining.len()];
    for (i, component) in components.iter().enumerate() {
        for &cell in &component.cells {
            labels[cell] = i;
        }
    }
    let mut planner = Planner {
        field,
        level,
        profile: Rc::clone(&profile),
        material: Material::new(level)?,
        path: Vec::new(),
        angles: engagement_angles(),
        aim: level.max_engagement_rad.to_degrees(),
        radius: level.tool_radius,
        step: level.stepover,
        spacing,
        safe_z: level
            .before_path
            .iter()
            .map(|p| p.z_chart_depth)
            .fold(level.top + level.tool_radius, f64::max),
        labels,
        components: components.len(),
        fallbacks: Vec::new(),
        stops: Vec::new(),
        finish_stretches: Vec::new(),
        cut_mm: 0.0,
        finish_mm: 0.0,
        spiral_revolutions: 0,
        reused_entry_chords: 0,
        ring_stats: RingStats::default(),
    };
    drop(fields);
    planner.reuse_entries();
    if !planner.clear_ring() {
        planner.clear();
    }
    let gaps = planner.record_fine_residue();
    if let Some(last) = planner.path.last().copied()
        && last.z_chart_depth < planner.safe_z - EPS
    {
        planner.emit(last.xy(), planner.safe_z, MoveKind::Retract);
    }
    Ok(Planned {
        after_path: planner.path,
        fallbacks: planner.fallbacks,
        gaps,
        finish_stretches: planner.finish_stretches,
        finish_stretch_mm: planner.finish_mm,
        spiral_revolutions: planner.spiral_revolutions,
        reused_entry_chords: planner.reused_entry_chords,
        ring_stats: planner.ring_stats,
        plan_wall_ms: started.elapsed().as_secs_f64() * 1_000.0,
        plan_threads: 1,
        plan_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        stage_ms: profile.report(),
    })
}

#[derive(Clone, Copy)]
enum Join {
    Continue,
    Down,
    Lift(Option<Point>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Open,
    Closed,
    Trochoid,
    Spiral,
}

#[derive(Clone)]
struct Trial {
    chain: Vec<Point>,
    lead: Vec<Point>,
    return_link: Vec<Point>,
    chord_bounds: Vec<geometry::ChordBounds>,
    join: Join,
    material: Material,
    engaged: f64,
    loaded: f64,
    work: f64,
    length: f64,
    finish: Vec<Finish>,
    blocked: Option<Block>,
    corner: Option<[Point; 3]>,
    spiral: bool,
    wall_contour_start: Option<usize>,
    shape: Shape,
    peak: f64,
}

struct Candidate {
    contour: Rc<Contour>,
    start: usize,
    score: f64,
}

impl Planner<'_> {
    fn emit(&mut self, p: Point, z: f64, kind: MoveKind) {
        self.path.push(PathPoint {
            x: p[0],
            y: p[1],
            z_chart_depth: z,
            kind,
        });
    }

    fn current(&self) -> Option<Point> {
        self.path.last().map(|p| p.xy())
    }

    fn heading(&self) -> Option<Point> {
        let last = self.path.last()?;
        let a = self.path.get(self.path.len().checked_sub(2)?)?;
        ((matches!(last.kind, MoveKind::Cut | MoveKind::WallContour)
            || (last.kind == MoveKind::Ramp
                && (last.z_chart_depth - self.level.depth).abs() <= EPS
                && (last.z_chart_depth - a.z_chart_depth).abs() <= EPS))
            && distance(last.xy(), a.xy()) > EPS)
            .then_some(unit(sub(last.xy(), a.xy())))
    }

    fn reuse_entries(&mut self) {
        let before = &self.level.before_path;
        let mut i = 1;
        while i < before.len() {
            if !matches!(before[i].kind, MoveKind::Ramp | MoveKind::Plunge) {
                i += 1;
                continue;
            }
            let first = i - 1;
            while i < before.len() && matches!(before[i].kind, MoveKind::Ramp | MoveKind::Plunge) {
                i += 1;
            }
            let entry = &before[first..i];
            let start = entry[0];
            if self.field.stock_clear(start.xy(), start.xy(), self.radius)
                || self.field.near_open(start.xy(), self.radius)
            {
                continue;
            }
            let end = entry.last().unwrap();
            if end.z_chart_depth > self.level.depth + 1e-3 {
                self.fallbacks.push(Notice {
                    kind: "enclosed_entry_above_level",
                    location: end.xy(),
                    reason: "production entry ends above this dumped level",
                });
                continue;
            }
            let mut axial_finish = None;
            let (material, sweeps) = match self.check_entry(entry) {
                Ok(checked) => checked,
                Err(block) => {
                    self.stops.push(block);
                    self.fallbacks.push(Notice {
                        kind: "enclosed_entry_blocked",
                        location: block.at,
                        reason: block.reason,
                    });
                    let Some(replacement) = self.short_axial_entry(entry) else {
                        continue;
                    };
                    let Ok(checked) = self.check_entry(&replacement) else {
                        continue;
                    };
                    axial_finish = Some(replacement);
                    checked
                }
            };
            let descent = axial_finish.as_deref().unwrap_or(entry);
            self.travel_above(start.xy(), start.z_chart_depth);
            self.path.extend_from_slice(&descent[1..]);
            self.reused_entry_chords += descent.len() - 1 - usize::from(axial_finish.is_some());
            self.material = material;
            for [from, to] in sweeps {
                self.field.stamp(from, to, self.radius);
            }
            self.field.update();
            let (kind, reason) = if axial_finish.is_some() {
                (
                    "enclosed_entry_axial_finish",
                    "reused descent with a stationary finish of at most 0.05 mm",
                )
            } else {
                (
                    "enclosed_entry_reused",
                    "production entry passed protected stock and floor engagement checks",
                )
            };
            self.fallbacks.push(Notice {
                kind,
                location: descent.last().unwrap().xy(),
                reason,
            });
            self.continue_entry();
        }
    }

    fn short_axial_entry(&self, entry: &[PathPoint]) -> Option<Vec<PathPoint>> {
        let first_active = entry
            .iter()
            .position(|p| p.z_chart_depth <= self.level.depth + 1e-3)?;
        let helix = entry.get(first_active.checked_sub(5)?..first_active)?;
        let from = *helix.last()?;
        // Keep the source descent to the last point above the floor. A
        // short stationary finish uses the same cutter footprint and
        // avoids replaying a slotting orbit at target depth.
        let turn = |p: &[PathPoint]| contour::signed_curvature(p[0].xy(), p[1].xy(), p[2].xy());
        let direction = turn(helix).signum();
        if entry[first_active].kind != MoveKind::Ramp
            || from.z_chart_depth - self.level.depth > MAX_ENTRY_AXIAL_FINISH
            || helix.iter().any(|p| p.kind != MoveKind::Ramp)
            || !helix
                .windows(2)
                .all(|p| p[0].z_chart_depth > p[1].z_chart_depth + EPS)
            || !helix.windows(3).all(|p| {
                let curvature = direction * turn(p);
                curvature.is_finite() && curvature > 1.0 / (8.0 * self.radius)
            })
        {
            return None;
        }
        let mut descent = entry[..first_active].to_vec();
        descent.push(PathPoint {
            z_chart_depth: self.level.depth,
            kind: MoveKind::Plunge,
            ..from
        });
        Some(descent)
    }

    fn check_entry(&self, entry: &[PathPoint]) -> Result<(Material, Vec<[Point; 2]>), Block> {
        let plane = self.level.depth + 1e-3;
        let start = entry[0];
        let at = start.xy();
        if start.z_chart_depth <= plane && !self.clear_between(at, at, self.radius + LINK_MARGIN) {
            return Err(Block {
                at,
                reason: "enclosed entry starts at depth without swept clearance",
            });
        }
        let mut material = self.material.clone();
        let mut sweeps = Vec::new();
        // Production can tag a constant-depth cleanup orbit as Ramp.
        // Those chords still cut the floor at the ordinary engagement limit.
        for pair in entry.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if !self.legal(a.xy(), b.xy()) {
                return Err(Block {
                    at: b.xy(),
                    reason: "enclosed entry fails centre-domain or protected stock checks",
                });
            }
            if a.z_chart_depth > plane && b.z_chart_depth > plane {
                continue;
            }
            let cross = || {
                let t = (plane - a.z_chart_depth) / (b.z_chart_depth - a.z_chart_depth);
                lerp(a.xy(), b.xy(), t.clamp(0.0, 1.0))
            };
            let from = if a.z_chart_depth > plane {
                cross()
            } else {
                a.xy()
            };
            let to = if b.z_chart_depth > plane {
                cross()
            } else {
                b.xy()
            };
            let length = distance(from, to);
            if length <= EPS {
                material.stamp(to);
            } else {
                if b.kind != MoveKind::Ramp {
                    return Err(Block {
                        at: to,
                        reason: "enclosed entry has a lateral plunge",
                    });
                }
                let heading = unit(sub(to, from));
                let count = (length / material.pitch).ceil() as usize;
                let points = (1..=count).map(|i| lerp(from, to, i as f64 / count as f64));
                material.try_sweep(from, points, |stock, p| {
                    let sides = self.probe(stock, p, heading, &[]);
                    let reason = if engagement_degrees(sides) > self.aim * 1.10 {
                        "enclosed entry exceeds normal floor engagement ceiling"
                    } else if sides[1] > 0 {
                        "enclosed entry intercepts floor material on the left"
                    } else {
                        return Ok(());
                    };
                    Err(Block { at: p, reason })
                })?;
            }
            sweeps.push([from, to]);
        }
        Ok((material, sweeps))
    }

    fn continue_entry(&mut self) {
        let Some(current) = self.current().filter(|_| self.heading().is_some()) else {
            return;
        };
        if let Some((component, _)) = self
            .field
            .remaining
            .iter()
            .enumerate()
            .filter(|&(_, &occupied)| occupied)
            .map(|(i, _)| (self.labels[i], distance(current, self.field.index_point(i))))
            .filter(|&(_, gap)| gap <= 2.0 * self.radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            self.clear_component(component);
        }
    }

    fn travel_above(&mut self, to: Point, z: f64) {
        if let Some(last) = self.path.last().copied()
            && last.z_chart_depth < self.safe_z - EPS
        {
            self.emit(last.xy(), self.safe_z, MoveKind::Retract);
        }
        self.emit(to, self.safe_z, MoveKind::Rapid);
        if (self.safe_z - z).abs() > EPS {
            self.emit(to, z, MoveKind::Plunge);
        }
    }

    fn clear(&mut self) {
        let mut order: Vec<_> = (0..self.components).collect();
        while !order.is_empty() {
            let current = self.current().unwrap_or([0.0, 0.0]);
            let mut costs = vec![f64::INFINITY; self.components];
            for (i, &occupied) in self.field.remaining.iter().enumerate() {
                let label = self.labels[i];
                if occupied && label < costs.len() {
                    costs[label] = costs[label].min(distance(current, self.field.index_point(i)));
                }
            }
            order.sort_by(|&a, &b| costs[a].total_cmp(&costs[b]).then(a.cmp(&b)));
            let component = order.remove(0);
            self.clear_component(component);
        }
    }

    fn clear_component(&mut self, component: usize) {
        let mut last_failure = None;
        let mut finish_corner = false;
        let strong = (0.5 * self.radius * self.step / self.field.pitch.powi(2)).ceil() as usize;
        for _ in 0..MAX_PASSES {
            if !self.has_remaining(component) {
                return;
            }
            let mut selected = None;
            let mut corner = None;
            let mut small: Option<(Trial, &'static str, usize)> = None;
            let mut attempts = [
                (1.0, ""),
                (1.0, "open_edge_rail"),
                (0.72, "smaller_stepover"),
                (0.48, "smaller_stepover"),
                (0.25, "smaller_stepover"),
                (0.0, "wall_pass"),
            ];
            if finish_corner {
                attempts.rotate_right(1);
                finish_corner = false;
            }
            for (fraction, kind) in attempts {
                let candidates = self.candidates(component, fraction, kind == "open_edge_rail");
                for candidate in candidates.iter().take(MAX_STARTS) {
                    match self.try_candidate(candidate, false) {
                        Ok(trial) => {
                            if trial.blocked.is_some() {
                                last_failure = trial.blocked;
                            }
                            if corner.is_none() && trial.corner.is_some() {
                                corner = trial.corner;
                            }
                            let progress = self.progress(&trial, component, strong);
                            if trial.engaged >= 1.8 * self.radius && progress >= strong {
                                selected = Some((trial, kind));
                                break;
                            }
                            if progress > 0
                                && small.as_ref().is_none_or(|(previous, _, earlier)| {
                                    progress > *earlier
                                        || (progress == *earlier && trial.work > previous.work)
                                })
                            {
                                small = Some((trial, kind, progress));
                            }
                        }
                        Err(blocked) => last_failure = Some(blocked),
                    }
                }
                if selected.is_some() {
                    break;
                }
            }
            if selected.is_none()
                && let Some((trial, kind, _)) = small.take()
                && trial.work > 0.15 * self.radius * self.step
            {
                selected = Some((trial, kind));
            }
            if selected.is_none() {
                let near = last_failure
                    .map(|block| block.at)
                    .or_else(|| self.current())
                    .unwrap_or([0.0; 2]);
                if corner
                    .into_iter()
                    .chain(self.wall_corners(component, near))
                    .any(|corner| self.try_corner(component, corner))
                {
                    finish_corner = true;
                    continue;
                }
                selected = self
                    .try_trochoid(component, last_failure)
                    .map(|trial| (trial, "trochoid"));
            }
            if selected.is_none() {
                selected = self
                    .try_finishing(component)
                    .map(|trial| (trial, "finish_region"));
            }
            let Some((trial, kind)) = selected else {
                self.record_residue(
                    component,
                    last_failure,
                    "no admissible continuation at the minimum stepover",
                );
                return;
            };
            if !kind.is_empty() {
                self.fallbacks.push(Notice {
                    kind,
                    location: trial.chain[0],
                    reason: match kind {
                        "open_edge_rail" => "straight classified open edge supports a one-way pass",
                        "wall_pass" => "finishing rail on the legal side of the wall",
                        "finish_region" => "verified sweep completes the raster component",
                        "trochoid" => "ordinary contour could not cut the remaining strip",
                        _ => "the wider contour could not make a sustained cut within the guards",
                    },
                });
            }
            if trial.spiral {
                self.fallbacks.push(Notice {
                    kind: "closed_front_spiral",
                    location: trial.chain[0],
                    reason: "tangential blend completed a loaded closed front",
                });
            }
            self.commit(trial);
        }
        self.record_residue(
            component,
            last_failure,
            "deterministic pass budget exhausted",
        );
    }

    fn has_remaining(&self, component: usize) -> bool {
        self.field
            .remaining
            .iter()
            .zip(&self.labels)
            .any(|(&r, &id)| r && id == component)
    }

    fn record_residue(&mut self, component: usize, block: Option<Block>, default: &'static str) {
        for patch in self.field.components() {
            if self.labels[patch.cells[0]] == component {
                let near = block.filter(|b| {
                    patch
                        .cells
                        .iter()
                        .any(|&i| distance(b.at, self.field.index_point(i)) <= 2.0 * self.radius)
                });
                self.stops.push(Block {
                    at: patch.seed,
                    reason: near.map_or(default, |b| b.reason),
                });
            }
        }
    }

    fn record_fine_residue(&self) -> Vec<Gap> {
        let _timer = self.profile.measure(Stage::Fields);
        let samples: Vec<_> = self.material.residue_cells().collect();
        let mut remaining: HashMap<_, _> = samples
            .iter()
            .map(|&cell| {
                let point = self.material.cell_point(cell);
                (cell, self.field.can_reach(point, self.radius))
            })
            .collect();
        let mut gaps = Vec::new();
        for seed in samples {
            let Some(reachable) = remaining.remove(&seed) else {
                continue;
            };
            let mut patch = vec![seed];
            let mut centre = [0.0; 2];
            let mut resolvable = false;
            let mut next = 0;
            while next < patch.len() {
                let cell = patch[next];
                let point = self.material.cell_point(cell);
                centre = add(centre, point);
                resolvable |= self
                    .field
                    .cell(point)
                    .is_some_and(|i| self.field.remaining[i]);
                for neighbor in self.material.cell_neighbors(cell).into_iter().flatten() {
                    if remaining.get(&neighbor) == Some(&reachable) {
                        remaining.remove(&neighbor);
                        patch.push(neighbor);
                    }
                }
                next += 1;
            }
            let count = patch.len() as f64;
            let centre = geometry::scale(centre, count.recip());
            let location = patch
                .iter()
                .map(|&i| self.material.cell_point(i))
                .min_by(|a, b| distance(*a, centre).total_cmp(&distance(*b, centre)))
                .unwrap();
            let (kind, reason) = if !reachable {
                (
                    "unreachable_stock",
                    "no legal centre can reach this stock with the cutter footprint",
                )
            } else if !resolvable {
                (
                    "below_planning_raster_resolution",
                    "fine replay found residue between occupied planning samples",
                )
            } else {
                let failure = self
                    .stops
                    .iter()
                    .filter(|b| {
                        distance(location, b.at) < 2.0 * self.radius
                            || patch.iter().any(|&cell| {
                                distance(self.material.cell_point(cell), b.at) <= self.radius
                            })
                    })
                    .min_by(|a, b| {
                        let entry = |block: &Block| block.reason.starts_with("enclosed entry");
                        entry(b).cmp(&entry(a)).then_with(|| {
                            distance(location, a.at).total_cmp(&distance(location, b.at))
                        })
                    });
                (
                    "uncut_stock",
                    failure.map_or(
                        "the checked passes did not sweep this reachable stock",
                        |b| b.reason,
                    ),
                )
            };
            gaps.push(Gap {
                kind,
                reason,
                location,
                area_mm2: count * self.material.pitch.powi(2),
            });
        }
        gaps
    }

    fn progress(&self, trial: &Trial, component: usize, limit: usize) -> usize {
        let mut seen = vec![false; self.field.remaining.len()];
        let mut count = 0;
        for pair in trial.chain.windows(2) {
            for cell in self.field.swept_cells(pair[0], pair[1], self.radius) {
                if self.labels[cell] == component && !seen[cell] {
                    seen[cell] = true;
                    count += 1;
                    if count >= limit {
                        return count;
                    }
                }
            }
        }
        count
    }

    fn try_corner(&mut self, component: usize, [a, b, c]: [Point; 3]) -> bool {
        let r = self.minimum_radius(b) * 1.01;
        let arcs = fallback::corner_arcs(
            &self.field,
            a,
            b,
            c,
            r,
            self.step,
            self.spacing,
            MAX_VERTICES,
        );
        let mut committed = false;
        for arc in arcs {
            if arc
                .windows(2)
                .any(|w| self.target_on_right(w[0], w[1], component))
                && let Ok(trial) = self.approach(&arc, false, Shape::Open)
                && trial.blocked.is_none()
                && self.progress(&trial, component, 1) > 0
            {
                self.fallbacks.push(Notice {
                    kind: "corner_arc",
                    location: arc[0],
                    reason: "progressive radius-limited concave corner cut",
                });
                self.commit(trial);
                committed = true;
            }
        }
        if !committed {
            self.fallbacks.push(Notice {
                kind: "corner_arc_blocked",
                location: b,
                reason: "no corner fillet passed the centre, entry, and load checks",
            });
        }
        committed
    }

    fn try_trochoid(&mut self, component: usize, failure: Option<Block>) -> Option<Trial> {
        let at = failure?.at;
        let tangent = contour::right_normal(at, add(at, self.field.gradient(at)));
        // The stock distance is flat inside an uncut channel. Try the
        // chart axes as additional ridge probes when the front tangent
        // cannot identify a legal drifting circle.
        let headings = [tangent, [1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
        let r = self.minimum_radius(at) * 1.01;
        let mut reason = "no legal drifting-circle ridge along the failed cut";
        // Try decreasing pitches and require the smallest permitted curvature
        // and peak load over two complete clockwise revolutions.
        for (heading, f) in headings
            .into_iter()
            .flat_map(|heading| [1.0, 0.72, 0.48, 0.25].map(|fraction| (heading, fraction)))
        {
            let Some(points) = fallback::trochoid(
                &self.field,
                at,
                heading,
                r,
                self.step * f,
                2,
                self.spacing,
                MAX_VERTICES,
            ) else {
                continue;
            };
            if !points
                .windows(2)
                .any(|w| self.target_on_right(w[0], w[1], component))
            {
                reason = "drifting circles did not meet the target on the right";
                continue;
            }
            match self.approach(&points, false, Shape::Trochoid) {
                Ok(trial) => {
                    if let Some(block) = trial.blocked {
                        reason = block.reason;
                    } else if trial.peak > self.aim {
                        reason = "drifting circles exceeded aim";
                    } else if self.progress(&trial, component, 1) == 0 {
                        reason = "drifting circles did not remove target stock";
                    } else {
                        return Some(trial);
                    }
                }
                Err(block) => reason = block.reason,
            }
        }
        self.fallbacks.push(Notice {
            kind: "trochoid_blocked",
            location: at,
            reason,
        });
        None
    }

    fn finish_budget(&self, trial: &Trial) -> bool {
        let length: f64 = trial.finish.iter().map(|stretch| stretch.length_mm).sum();
        self.finish_mm + length < 0.01 * (self.cut_mm + trial.length)
    }

    fn try_finishing(&self, component: usize) -> Option<Trial> {
        let rest: Vec<_> = self
            .field
            .remaining
            .iter()
            .zip(&self.labels)
            .enumerate()
            .filter(|&(_, (&r, &id))| r && id == component)
            .map(|(i, _)| self.field.index_point(i))
            .collect();
        if rest.len() > 1024 || self.cut_mm <= self.radius {
            return None;
        }
        self.candidates(component, 0.25, false)
            .iter()
            .take(MAX_STARTS)
            .find_map(|candidate| {
                let trial = self.try_candidate(candidate, true).ok()?;
                (self.finish_budget(&trial)
                    && rest.iter().all(|&p| {
                        trial
                            .chain
                            .windows(2)
                            .any(|w| segment_distance(p, w[0], w[1]) <= self.radius)
                    })
                    && !trial.material.residue_points().any(|p| {
                        // Residue cells on the other raster can straddle
                        // a component boundary. Err on the side of refusing
                        // the finish allowance there.
                        let h = self.field.pitch * 0.5;
                        [-h, 0.0, h].into_iter().any(|y| {
                            [-h, 0.0, h].into_iter().any(|x| {
                                self.field
                                    .cell(add(p, [x, y]))
                                    .is_some_and(|i| self.labels[i] == component)
                            })
                        })
                    }))
                .then_some(trial)
            })
    }

    fn commit(&mut self, trial: Trial) {
        let start = trial.lead.first().copied().unwrap_or(trial.chain[0]);
        let depth = self.level.depth;
        let profile = Rc::clone(&self.profile);
        let links = profile.measure(Stage::Links);
        match trial.join {
            Join::Continue => {}
            Join::Down => {
                for &point in &trial.return_link {
                    self.emit(point, depth, MoveKind::Link);
                }
                self.emit(start, depth, MoveKind::Link);
            }
            Join::Lift(air) => {
                self.travel_above(air.unwrap_or(start), depth);
                if air.is_some() {
                    self.emit(start, depth, MoveKind::Link);
                }
            }
        }
        for &point in trial.lead.iter().skip(1) {
            self.emit(point, depth, MoveKind::Lead);
        }
        drop(links);
        let _fields = profile.measure(Stage::Fields);
        for (index, pair) in trial.chain.windows(2).enumerate() {
            let kind = if trial.wall_contour_start.is_some_and(|start| index >= start) {
                MoveKind::WallContour
            } else {
                MoveKind::Cut
            };
            self.field.stamp(pair[0], pair[1], self.radius);
            self.emit(pair[1], depth, kind);
        }
        self.field.update();
        self.material = trial.material;
        self.spiral_revolutions += usize::from(trial.spiral);
        self.cut_mm += trial.length;
        for stretch in trial.finish {
            self.finish_mm += stretch.length_mm;
            self.finish_stretches.push(stretch);
        }
    }
}
