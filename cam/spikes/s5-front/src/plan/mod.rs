//! Deterministic front following for independently dumped planar sections.
mod contour;
mod fallback;
mod field;
mod front;
mod geometry;
mod material;
mod motion;
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, rc::Rc, time::Instant};

use serde::Serialize;

use crate::{
    eval::{EngagementAngles, engagement_angles},
    section::{Level, MoveKind, Path, PathPoint, Point, segments},
};

use contour::Contour;
use field::Field;
use geometry::{add, distance, lerp, segment_distance, sub, unit};
use material::Material;
use motion::stamp_material;

const LINK_MARGIN: f64 = 0.05;
const MAX_PASSES: usize = 120;
const MAX_VERTICES: usize = 3200;
const MAX_STARTS: usize = 80;
const EPS: f64 = 1e-8;

#[derive(Serialize)]
pub(crate) struct Planned {
    after_path: Path,
    fallbacks: Vec<Notice>,
    gaps: Vec<Notice>,
    finish_stretches: Vec<Finish>,
    finish_stretch_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
    plan_wall_ms: f64,
}

#[derive(Serialize)]
struct Notice {
    kind: &'static str,
    location: Point,
    reason: &'static str,
}

#[derive(Serialize)]
struct Finish {
    from: Point,
    to: Point,
    length_mm: f64,
}

#[derive(Clone, Copy)]
struct Block {
    at: Point,
    reason: &'static str,
}

struct Planner<'a> {
    level: &'a Level,
    field: Field,
    material: Material,
    path: Path,
    angles: EngagementAngles,
    protected: Vec<(Point, Point)>,
    aim: f64,
    radius: f64,
    step: f64,
    spacing: f64,
    safe_z: f64,
    labels: Vec<usize>,
    components: usize,
    fallbacks: Vec<Notice>,
    gaps: Vec<Notice>,
    finish_stretches: Vec<Finish>,
    cut_mm: f64,
    finish_mm: f64,
    spiral_revolutions: usize,
    reused_entry_chords: usize,
}

pub(crate) fn plan(level: &Level) -> Result<Planned, String> {
    let started = Instant::now();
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
        material: Material::new(level)?,
        path: Vec::new(),
        angles: engagement_angles(),
        protected: segments(&level.section.protected_polylines).collect(),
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
        gaps: Vec::new(),
        finish_stretches: Vec::new(),
        cut_mm: 0.0,
        finish_mm: 0.0,
        spiral_revolutions: 0,
        reused_entry_chords: 0,
    };
    planner.reuse_entries();
    planner.clear();
    planner.record_fine_residue();
    if let Some(last) = planner.path.last().copied()
        && last.z_chart_depth < planner.safe_z - EPS
    {
        planner.emit(last.xy(), planner.safe_z, MoveKind::Retract);
    }
    Ok(Planned {
        after_path: planner.path,
        fallbacks: planner.fallbacks,
        gaps: planner.gaps,
        finish_stretches: planner.finish_stretches,
        finish_stretch_mm: planner.finish_mm,
        spiral_revolutions: planner.spiral_revolutions,
        reused_entry_chords: planner.reused_entry_chords,
        plan_wall_ms: started.elapsed().as_secs_f64() * 1_000.0,
    })
}

#[derive(Clone, Copy)]
enum Join {
    Continue,
    Down,
    Lift(Option<Point>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Open,
    Closed,
    Trochoid,
}

struct Trial {
    chain: Vec<Point>,
    join: Join,
    material: Material,
    engaged: f64,
    work: f64,
    length: f64,
    finish: Vec<Finish>,
    blocked: Option<Block>,
    corner: Option<[Point; 3]>,
    spiral: bool,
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
        (last.kind == MoveKind::Cut && distance(last.xy(), a.xy()) > EPS)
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
            if entry.last().unwrap().z_chart_depth > self.level.depth + 1e-3
                || (start.z_chart_depth <= self.level.depth + 1e-3
                    && !self.clear_between(start.xy(), start.xy(), self.radius + LINK_MARGIN))
                || self.field.stock_clear(start.xy(), start.xy(), self.radius)
                || self.field.near_open(start.xy(), self.radius)
                || !entry.windows(2).all(|p| self.legal(p[0].xy(), p[1].xy()))
            {
                continue;
            }
            self.travel_above(start.xy(), start.z_chart_depth);
            for chord in entry.windows(2) {
                let a = chord[0];
                let b = chord[1];
                self.path.push(b);
                self.reused_entry_chords += 1;
                let plane = self.level.depth + 1e-3;
                if a.z_chart_depth > plane && b.z_chart_depth > plane {
                    continue;
                }
                let t = ((plane - a.z_chart_depth) / (b.z_chart_depth - a.z_chart_depth))
                    .clamp(0.0, 1.0);
                let from = if a.z_chart_depth > plane {
                    lerp(a.xy(), b.xy(), t)
                } else {
                    a.xy()
                };
                let to = if b.z_chart_depth > plane {
                    lerp(a.xy(), b.xy(), t)
                } else {
                    b.xy()
                };
                if b.kind == MoveKind::Ramp {
                    self.stamp_sweep(from, to);
                } else {
                    self.stamp_sweep(to, to);
                }
            }
        }
        self.field.update();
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

    fn stamp_sweep(&mut self, a: Point, b: Point) {
        stamp_material(&mut self.material, a, b);
        self.field.stamp(a, b, self.radius);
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
        let mut corner = None;
        let mut finish_corner = false;
        let strong = (0.5 * self.radius * self.step / self.field.pitch.powi(2)).ceil() as usize;
        for _ in 0..MAX_PASSES {
            if !self.has_remaining(component) {
                return;
            }
            let mut selected = None;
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
                            if trial.corner.is_some() {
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
                if corner
                    .take()
                    .is_some_and(|corner| self.try_corner(component, corner))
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
            if self.labels[patch.cells[0]] != component {
                continue;
            }
            let unreachable = patch
                .cells
                .iter()
                .all(|&i| self.field.clearance[i] < -self.radius - self.field.pitch);
            let near = block.filter(|b| {
                patch
                    .cells
                    .iter()
                    .any(|&i| distance(b.at, self.field.index_point(i)) <= 2.0 * self.radius)
            });
            self.gaps.push(Notice {
                kind: "remaining_stock",
                location: patch.seed,
                reason: if unreachable {
                    "cutter footprint cannot reach this patch within the centre domain"
                } else {
                    near.map_or(default, |b| b.reason)
                },
            });
        }
    }

    fn record_fine_residue(&mut self) {
        // The coarse contour lattice can miss thin residual scallops. Report
        // fine samples in deterministic spatial buckets without attempting to
        // steer at sub-cell noise or duplicating spatially adjacent gaps.
        let mut slivers = BTreeMap::new();
        for point in self.material.residue_points() {
            let key = [
                (point[1] / self.radius).floor() as i64,
                (point[0] / self.radius).floor() as i64,
            ];
            if let std::collections::btree_map::Entry::Vacant(tile) = slivers.entry(key)
                && self
                    .gaps
                    .iter()
                    .all(|gap| distance(gap.location, point) > self.radius)
            {
                tile.insert(point);
            }
        }
        self.gaps.extend(slivers.into_values().map(|location| Notice {
            kind: "fine_raster_residue",
            location,
            reason: "stock remained below the planning raster resolution or outside the admissible front",
        }));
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
        committed
    }

    fn try_trochoid(&self, component: usize, failure: Option<Block>) -> Option<Trial> {
        let at = failure?.at;
        let heading = contour::right_normal(at, add(at, self.field.gradient(at)));
        let r = self.minimum_radius(at) * 1.01;
        // Try decreasing pitches and require the smallest permitted curvature
        // and peak load over two complete clockwise revolutions.
        for f in [1.0, 0.72, 0.48, 0.25] {
            if let Some(points) = fallback::trochoid(
                &self.field,
                at,
                heading,
                r,
                self.step * f,
                2,
                self.spacing,
                MAX_VERTICES,
            ) && points
                .windows(2)
                .any(|w| self.target_on_right(w[0], w[1], component))
                && let Ok(trial) = self.approach(&points, false, Shape::Trochoid)
                && trial.blocked.is_none()
                && trial.peak <= self.aim
                && self.progress(&trial, component, 1) > 0
            {
                return Some(trial);
            }
        }
        None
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
                let finish = trial
                    .finish
                    .iter()
                    .map(|section| section.length_mm)
                    .sum::<f64>();
                (self.finish_mm + finish < 0.01 * (self.cut_mm + trial.length)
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
        let start = trial.chain[0];
        let depth = self.level.depth;
        match trial.join {
            Join::Continue => {}
            Join::Down => self.emit(start, depth, MoveKind::Link),
            Join::Lift(air) => {
                self.travel_above(air.unwrap_or(start), depth);
                if air.is_some() {
                    self.emit(start, depth, MoveKind::Link);
                }
            }
        }
        for pair in trial.chain.windows(2) {
            self.field.stamp(pair[0], pair[1], self.radius);
            self.emit(pair[1], depth, MoveKind::Cut);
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
