//! Finish stock that remains after the bulk Dirichlet fronts.

use std::collections::VecDeque;

use serde::Serialize;

use super::{
    Block, Contour, FrontHistory, FrontTrim, GAP_FLOOR_SHARE, Join, Neck, Planner, Point, Stage,
    Trial, WALL_MARGIN, WallRegion, add, distance, dot, left, lerp, prepare, scale, sub,
    tangent_runup, unit,
};
use crate::{
    plan::{
        field::Field,
        fronts_pde::{Cell, Grid, area},
        geometry::segment_distance,
        pocket::contains,
    },
    section::{MoveKind, bounds},
};

const MIN_AREA_MM2: f64 = 2.0;
const MAX_RUNGS: usize = 64;
const MAX_TRIALS: usize = 3;

#[derive(Clone, Serialize)]
pub(in crate::plan) struct LeftoverRegion {
    region: &'static str,
    location: Point,
    area_mm2: f64,
    finisher: &'static str,
    residue_mm2: f64,
    reason: Option<&'static str>,
    arcs: usize,
    far_patch: Option<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    Whole,
    Band,
    LowerFunnel,
    UpperFunnel,
}

#[derive(Clone, Copy)]
struct Split {
    neck: Neck,
    west: f64,
    east: f64,
    south: f64,
    north: f64,
}

impl Split {
    fn zone(self, [x, y]: Point) -> Zone {
        if x < self.west || x > self.east || y < self.south || y > self.north {
            Zone::Band
        } else if y < self.neck.midpoint()[1] {
            Zone::LowerFunnel
        } else {
            Zone::UpperFunnel
        }
    }
}

struct StockPatch {
    zone: Zone,
    cells: Vec<usize>,
    location: Point,
}

struct LeftoverField {
    grid: Grid,
    far: Point,
    advance: f64,
}

struct CentreRegion<'a> {
    outer: &'a [Point],
    holes: Vec<&'a [Point]>,
}

impl CentreRegion<'_> {
    fn contains(&self, p: Point) -> bool {
        contains(self.outer, p) && !self.holes.iter().any(|ring| contains(ring, p))
    }

    fn distance(&self, p: Point) -> f64 {
        if self.contains(p) {
            return 0.0;
        }
        std::iter::once(self.outer)
            .chain(self.holes.iter().copied())
            .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
            .map(|(&a, &b)| segment_distance(p, a, b))
            .fold(f64::INFINITY, f64::min)
    }
}

fn neighbors(i: usize, width: usize, height: usize) -> impl Iterator<Item = usize> {
    [
        (i % width > 0).then(|| i - 1),
        (i % width + 1 < width).then(|| i + 1),
        (i >= width).then(|| i - width),
        (i + width < width * height).then(|| i + width),
    ]
    .into_iter()
    .flatten()
}

fn components<T: Copy + Eq>(
    mask: &mut [Option<T>],
    width: usize,
    height: usize,
) -> Vec<(T, Vec<usize>)> {
    let mut patches = Vec::new();
    for seed in 0..mask.len() {
        let Some(kind) = mask[seed].take() else {
            continue;
        };
        let mut cells = vec![seed];
        let mut first = 0;
        while let Some(&i) = cells.get(first) {
            for j in neighbors(i, width, height) {
                if mask[j] == Some(kind) {
                    mask[j] = None;
                    cells.push(j);
                }
            }
            first += 1;
        }
        patches.push((kind, cells));
    }
    patches
}

impl Planner<'_> {
    pub(super) fn structural_leftovers(&self) -> bool {
        // This experiment applies to the two frozen sections only. Level IDs
        // alone also occur in other sample dumps and synthetic regressions.
        let Some((_, [x, y])) = bounds(&self.level.section.stock_polylines) else {
            return false;
        };
        self.front_mode.inspect_incomplete
            && match self.level.level {
                11 => {
                    (self.level.depth + 8.4).abs() < 1e-6
                        && (x - 114.0).abs() < 1e-3
                        && (y - 84.0).abs() < 1e-3
                }
                5 => {
                    (self.level.depth + 16.8).abs() < 1e-6
                        && (x - 104.0).abs() < 1e-3
                        && (y - 74.0).abs() < 1e-3
                }
                _ => false,
            }
    }

    pub(super) fn front_removes_stock(&self, points: &[Point]) -> bool {
        points
            .windows(2)
            .any(|w| !self.material.clear_capsule(w[0], w[1], self.radius))
    }

    pub(super) fn leftover_arrival_clear(&self, trial: &Trial, history: &mut FrontHistory) -> bool {
        let Some(model) = crate::eval::posted_model() else {
            return true;
        };
        if history.clearance.is_none() {
            history.clearance =
                crate::clearance::ClearedColumns::new(self.level, model).map(|stock| (1, stock));
        }
        let Some((first, stock)) = history.clearance.as_mut() else {
            return false;
        };
        for i in *first..self.path.len() {
            let [from, to] = [self.path[i - 1], self.path[i]];
            if to.kind.is_cut_pass() || to.kind.is_entry() {
                stock.stamp(from, to);
                if to.kind.is_entry()
                    && self
                        .path
                        .get(i + 1)
                        .is_none_or(|next| !next.kind.is_entry())
                {
                    let end = crate::section::PathPoint {
                        kind: MoveKind::Cut,
                        ..to
                    };
                    stock.stamp(end, end);
                }
            }
        }
        *first = self.path.len().max(1);
        let depth = self.level.depth;
        if !matches!(trial.join, Join::Continue) && !stock.clear_arrival(trial.chain[0], depth) {
            return false;
        }
        let mut first = 0;
        while let Some(offset) = trial.clear_chords[first..].iter().position(|&clear| clear) {
            first += offset;
            let end = first
                + trial.clear_chords[first..]
                    .iter()
                    .take_while(|&&clear| clear)
                    .count();
            if end == trial.clear_chords.len() {
                break;
            }
            if !stock.clear_arrival(trial.chain[end], depth)
                && !trial.chain[first..=end]
                    .windows(2)
                    .all(|w| stock.clear_link(w[0], w[1], depth))
            {
                return false;
            }
            first = end;
        }
        true
    }

    pub(super) fn leftover_tangent_starts(&self, target: Point, tangent: Point) -> Vec<Vec<Point>> {
        let mut stations: Vec<_> = self
            .cut_chords
            .near(target, 2.3 * self.radius, self.step)
            .filter_map(|[a, b]| {
                let advance = sub(target, b);
                let along = dot(advance, tangent);
                let inset = dot(sub(b, target), left(tangent));
                let heading = unit(sub(b, a));
                (along >= 0.3 * self.radius
                    && along <= 2.2 * self.radius
                    && inset >= -0.2 * self.step
                    && inset <= 2.0 * self.step
                    && dot(heading, tangent) > 0.5)
                    .then_some((b, heading, (along - 0.9 * self.radius).abs() + inset.abs()))
            })
            .collect();
        if let Some((i, p)) = self.path.iter().enumerate().rev().find(|(i, p)| {
            p.kind.is_entry()
                && (p.z_chart_depth - self.level.depth).abs() < 1e-8
                && self
                    .path
                    .get(*i + 1)
                    .is_none_or(|next| !next.kind.is_entry())
                && dot(sub(target, p.xy()), tangent) > 0.15 * self.radius
                && distance(target, p.xy()) < 2.2 * self.radius
        }) && i > 0
        {
            let heading = unit(sub(p.xy(), self.path[i - 1].xy()));
            if dot(heading, tangent) > 0.45 {
                stations.push((p.xy(), heading, 2.0 * self.radius));
            }
        }
        stations.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut starts = Vec::new();
        for (from, heading, _) in stations.into_iter().take(20) {
            if starts
                .iter()
                .any(|lead: &Vec<Point>| distance(lead[0], from) < self.spacing)
            {
                continue;
            }
            let n = (distance(from, target) / (0.55 * self.spacing)).ceil() as usize;
            let lead = tangent_runup(from, heading, target, tangent, n);
            if lead.windows(2).all(|w| self.legal(w[0], w[1])) {
                starts.push(lead);
                if starts.len() == 3 {
                    break;
                }
            }
        }
        starts
    }

    pub(super) fn finish_leftovers(
        &mut self,
        index: usize,
        neck: Option<Neck>,
        shoulder: Option<[Point; 2]>,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> (Option<Block>, usize) {
        history.finishing_leftovers = true;
        let split = neck.zip(shoulder).map(|(neck, [a, b])| Split {
            neck,
            west: neck.midpoint()[0] - 2.0 * self.radius,
            east: a[0].max(b[0]) + self.radius + self.field.pitch,
            south: a[1].min(b[1]) - self.radius,
            north: a[1].max(b[1]) + self.radius,
        });
        let open = WallRegion::new(self, index).open;
        let original = self.leftover_patches(index, split);
        let mut arc_counts = Vec::new();
        for zone in [Zone::LowerFunnel, Zone::UpperFunnel, Zone::Whole] {
            if !original.iter().any(|patch| patch.zone == zone) || (open && split.is_none()) {
                continue;
            }
            let zone_patches: Vec<_> = original.iter().filter(|patch| patch.zone == zone).collect();
            let mut count = 0;
            let mut far = None;
            let mut refused = None;
            for _ in 0..2 {
                let remaining = |planner: &Self| {
                    zone_patches
                        .iter()
                        .map(|p| planner.patch_stock(p))
                        .sum::<usize>()
                };
                let before_stock = remaining(self);
                for field in self.leftover_fields(index, zone, split) {
                    far.get_or_insert(field.far);
                    let before = history.accepted;
                    refused = self
                        .cut_leftover_arcs(field, zone, split, walls, history)
                        .or(refused);
                    count += history.accepted - before;
                }
                let after_stock = remaining(self);
                if (before_stock - after_stock).min(after_stock) as f64 * self.field.pitch.powi(2)
                    < MIN_AREA_MM2
                {
                    break;
                }
            }
            arc_counts.push((zone, count, far, refused));
        }
        let after_arcs: Vec<_> = original.iter().map(|p| self.patch_stock(p)).collect();
        if let Some(neck) = neck {
            self.clear_neck(neck, history);
        }
        let (wall_refusal, wall_branches) = self.finish_leftover_wall_band(index, walls, history);
        let mut unresolved = None;
        let cell_area = self.field.pitch.powi(2);
        for (patch, after_arcs) in original.iter().zip(after_arcs) {
            let (arcs, far_patch, arc_refusal) = arc_counts
                .iter()
                .find(|row| row.0 == patch.zone)
                .map_or((0, None, None), |row| (row.1, row.2, row.3));
            let residue_mm2 = self.patch_stock(patch) as f64 * cell_area;
            let removed_by_arcs = after_arcs < patch.cells.len();
            let removed_by_band = residue_mm2 < after_arcs as f64 * cell_area;
            let finisher = match (removed_by_arcs, removed_by_band) {
                (true, true) => "leftover arcs and wall-offset band",
                (true, false) => "leftover arcs",
                (false, true) => "wall-offset band",
                (false, false) => "recorded gap",
            };
            let reason = (residue_mm2 >= MIN_AREA_MM2).then(|| {
                arc_refusal.or(wall_refusal).map_or(
                    "no certified leftover or wall-offset continuation reached this stock",
                    |block| block.reason,
                )
            });
            if let Some(reason) = reason {
                let block = Block {
                    at: patch.location,
                    reason,
                };
                self.stops.push(block);
                unresolved = Some(block);
            }
            self.leftover_regions.push(LeftoverRegion {
                region: match patch.zone {
                    Zone::LowerFunnel => "south funnel",
                    Zone::UpperFunnel => "north funnel",
                    Zone::Band => "boss-top band and perimeter",
                    Zone::Whole if open => "exterior wall band",
                    Zone::Whole if index == 2 => "left lobe",
                    Zone::Whole => "right lobe",
                },
                location: patch.location,
                area_mm2: patch.cells.len() as f64 * cell_area,
                finisher,
                residue_mm2,
                reason,
                arcs,
                far_patch,
            });
        }
        (wall_refusal.or(unresolved), wall_branches)
    }

    fn patch_stock(&self, patch: &StockPatch) -> usize {
        patch
            .cells
            .iter()
            .filter(|&&i| self.field.remaining[i])
            .count()
    }

    fn leftover_patches(&self, index: usize, split: Option<Split>) -> Vec<StockPatch> {
        let _timer = self.profile.measure(Stage::Fields);
        let rings = &self.level.section.centre_domain_polylines;
        let areas: Vec<_> = rings.iter().map(|ring| area(ring)).collect();
        let regions: Vec<_> = areas
            .iter()
            .enumerate()
            .filter(|&(_, &a)| a > 0.0)
            .map(|(i, _)| {
                let outer = &rings[i];
                let holes = rings
                    .iter()
                    .zip(&areas)
                    .filter_map(|(ring, &a)| {
                        (a < 0.0 && contains(outer, ring[0])).then_some(ring.as_slice())
                    })
                    .collect();
                (i, CentreRegion { outer, holes })
            })
            .collect();
        let mut mask: Vec<_> = self
            .field
            .remaining
            .iter()
            .enumerate()
            .map(|(i, &stock)| {
                if !stock {
                    return None;
                }
                let p = self.field.index_point(i);
                let (owner, reach) = regions
                    .iter()
                    .map(|(region, polygon)| (*region, polygon.distance(p)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))?;
                (owner == index && reach <= self.radius)
                    .then(|| split.map_or(Zone::Whole, |s| s.zone(p)))
            })
            .collect();
        let minimum = (MIN_AREA_MM2 / self.field.pitch.powi(2)).ceil() as usize;
        components(&mut mask, self.field.width, self.field.height)
            .into_iter()
            .filter(|(_, cells)| cells.len() >= minimum)
            .map(|(zone, cells)| {
                let centre = scale(
                    cells
                        .iter()
                        .fold([0.0; 2], |sum, &i| add(sum, self.field.index_point(i))),
                    (cells.len() as f64).recip(),
                );
                let location = cells
                    .iter()
                    .map(|&i| self.field.index_point(i))
                    .min_by(|a, b| distance(*a, centre).total_cmp(&distance(*b, centre)))
                    .unwrap();
                StockPatch {
                    zone,
                    cells,
                    location,
                }
            })
            .collect()
    }

    fn leftover_fields(
        &self,
        index: usize,
        zone: Zone,
        split: Option<Split>,
    ) -> Vec<LeftoverField> {
        let _timer = self.profile.measure(Stage::Fields);
        let raster = &self.field;
        let ring = &self.level.section.centre_domain_polylines[index];
        let admits = |i| {
            let p = raster.index_point(i);
            raster.clearance[i] > 0.0 && contains(ring, p) && in_zone(p, zone, split)
        };
        let loaded: Vec<_> = raster
            .distance
            .iter()
            .enumerate()
            .map(|(i, &d)| (d < self.radius - 0.15 * raster.pitch && admits(i)).then_some(()))
            .collect();
        let mut unvisited = loaded.clone();
        components(&mut unvisited, raster.width, raster.height)
            .into_iter()
            .filter(|(_, cells)| cells.len() >= 5)
            .filter_map(|(_, cells)| {
                let zeros = |i: usize| loaded[i].is_none() && admits(i);
                LeftoverField::new(raster, cells, zeros, self.step)
            })
            .collect()
    }

    fn cut_leftover_arcs(
        &mut self,
        field: LeftoverField,
        zone: Zone,
        split: Option<Split>,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let mut phase: f64 = 0.0;
        let mut step = field.advance;
        let mut refusal = None;
        for _ in 0..MAX_RUNGS {
            let mut next = (phase + step).min(0.998);
            if next <= phase + 1e-12 {
                break;
            }
            let mut advanced = false;
            for attempt in 0..MAX_TRIALS {
                let mut traces = field.grid.trace(next);
                let mut slowest = f64::INFINITY;
                let mut attempted = false;
                let before = history.accepted;
                for trace in &mut traces {
                    trace.points.reverse(); // Climb: untouched stock is on the right.
                    if trace.closed {
                        continue;
                    }
                    for mut contour in self.clip_leftover_arc(trace, zone, split) {
                        let span: f64 = contour
                            .points
                            .windows(2)
                            .map(|w| distance(w[0], w[1]))
                            .sum();
                        for w in contour.points.windows(2).step_by(2) {
                            let p = lerp(w[0], w[1], 0.5);
                            let right = scale(left(unit(sub(w[1], w[0]))), -1.0);
                            if !self
                                .material
                                .occupied(add(p, scale(right, self.radius + 0.15 * self.step)))
                            {
                                continue;
                            }
                            let [dx, dy] = field.grid.gradient(p);
                            let gradient = dx.hypot(dy);
                            if gradient > 1e-6 {
                                slowest = slowest.min(gradient * self.step.min(0.45 * span));
                            }
                        }
                        if attempt > 0
                            && self.harmonic_coarse_width(std::slice::from_ref(&contour.points))
                                > self.step
                        {
                            contour =
                                self.respace_harmonic_shoulder(&contour, FrontTrim::default());
                        }
                        let (mut intervals, _) = self.harmonic_intervals_except(
                            &contour,
                            false,
                            FrontTrim {
                                consolidate: true,
                                ..FrontTrim::default()
                            },
                            GAP_FLOOR_SHARE * self.step,
                        );
                        if intervals.is_empty() && self.front_removes_stock(&contour.points) {
                            (intervals, _) = self.harmonic_intervals(&contour, true, None, 0.0);
                        }
                        for points in &mut intervals {
                            if !self.front_removes_stock(points) {
                                continue;
                            }
                            self.merge_pocket_runout(points, walls);
                            attempted = true;
                            let finishing = next > 0.76 || span <= self.radius;
                            let block = match self
                                .cut_harmonic_interval(points, false, finishing, true, history)
                            {
                                Ok(block) => block,
                                Err(block) => Some(block),
                            };
                            if let Some(block) = block {
                                refusal = Some(block);
                                let end = closest_station(points, block.at) + 1;
                                if end + 5 < points.len()
                                    && self.front_removes_stock(&points[end..])
                                    && let Err(block) = self.cut_harmonic_interval(
                                        &points[end..],
                                        false,
                                        finishing,
                                        false,
                                        history,
                                    )
                                {
                                    refusal = Some(block);
                                }
                            }
                        }
                    }
                }
                if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                    eprintln!(
                        "leftover {zone:?} far={:?} phase={phase:.6}->{next:.6} traces={} cuts={} attempted={attempted} refusal={refusal:?}",
                        field.far,
                        traces.len(),
                        history.accepted - before
                    );
                }
                if history.accepted > before || !attempted {
                    let used = next - phase;
                    phase = next;
                    step = if slowest.is_finite() {
                        slowest.clamp(1e-11, (2.0 * used).max(1e-11))
                    } else {
                        1.4 * used
                    };
                    advanced = true;
                    break;
                }
                next = phase + 0.56 * (next - phase);
            }
            if !advanced {
                break;
            }
        }
        refusal
    }

    fn clip_leftover_arc(&self, trace: &Contour, zone: Zone, split: Option<Split>) -> Vec<Contour> {
        let admits = |p| in_zone(p, zone, split) && self.legal(p, p);
        let mut parts = Vec::new();
        let mut points = Vec::new();
        for w in trace.points.windows(2) {
            let [a, b] = [w[0], w[1]];
            match (admits(a), admits(b)) {
                (true, true) if self.legal(a, b) => {
                    if points.is_empty() {
                        points.push(a);
                    }
                    points.push(b);
                }
                (true, false) => {
                    if points.is_empty() {
                        points.push(a);
                    }
                    points.push(wall_intersection(a, b, &admits));
                    parts.push(std::mem::take(&mut points));
                }
                (false, true) => points.extend([wall_intersection(b, a, &admits), b]),
                _ if !points.is_empty() => parts.push(std::mem::take(&mut points)),
                _ => {}
            }
        }
        parts.push(points);
        parts
            .into_iter()
            .filter(|points| points.len() >= 3)
            .filter_map(|points| {
                prepare(
                    Contour {
                        points,
                        closed: false,
                    },
                    0.55 * self.spacing,
                    false,
                )
            })
            .collect()
    }

    fn finish_leftover_wall_band(
        &mut self,
        index: usize,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> (Option<Block>, usize) {
        // The last narrow strip follows the real vector wall. Try successive
        // offsets first so the exact pass sees only stock it can take at aim.
        let spacing = 0.55 * self.spacing;
        for steps in [2.5, 2.0, 1.5, 1.0, 0.67, 0.33] {
            let contours =
                WallRegion::new(self, index).parallel_boundary(WALL_MARGIN + steps * self.step);
            for contour in contours
                .into_iter()
                .filter_map(|c| prepare(c, spacing, true))
            {
                let (intervals, _) =
                    self.harmonic_intervals(&contour, false, None, GAP_FLOOR_SHARE * self.step);
                for points in intervals {
                    if self.front_removes_stock(&points) {
                        let _ = self.cut_harmonic_interval(
                            &points,
                            false,
                            steps <= 0.67,
                            true,
                            history,
                        );
                    }
                }
            }
        }
        let wall_start = self.pass_tags.len();
        let refusal = self.finish_harmonic_wall(walls, history);
        (refusal, self.pass_tags.len() - wall_start)
    }

    pub(super) fn finish_exact_wall_stretch(
        &mut self,
        points: &[Point],
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let mut refusal = match self.cut_harmonic_interval(points, true, true, true, history) {
            Ok(None) => return None,
            Ok(Some(block)) | Err(block) => block,
        };
        // A locally blocked arrival or overloaded chord cannot retire the
        // downstream wall. Retry its loaded remainder independently, still
        // travelling in the original climb direction.
        let mut rest = points;
        for _ in 0..4 {
            let first_stock = rest
                .windows(2)
                .position(|w| !self.material.clear_capsule(w[0], w[1], self.radius));
            let Some(first_stock) = first_stock else {
                return None;
            };
            let blocked = closest_station(rest, refusal.at);
            let start = first_stock.max(blocked + 1);
            if start + 2 >= rest.len() {
                break;
            }
            rest = &rest[start..];
            match self.cut_harmonic_interval(rest, true, true, true, history) {
                Ok(None) => break,
                Ok(Some(block)) | Err(block) => refusal = block,
            }
        }
        Some(refusal)
    }
}

fn closest_station(points: &[Point], at: Point) -> usize {
    points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(**a, at).total_cmp(&distance(**b, at)))
        .unwrap()
        .0
}

fn in_zone(p: Point, zone: Zone, split: Option<Split>) -> bool {
    split.is_none_or(|split| split.zone(p) == zone && !split.neck.blocks(p, 0.10))
}

fn wall_intersection(
    mut inside: Point,
    mut outside: Point,
    admits: &impl Fn(Point) -> bool,
) -> Point {
    for _ in 0..8 {
        let mid = lerp(inside, outside, 0.5);
        if admits(mid) {
            inside = mid;
        } else {
            outside = mid;
        }
    }
    inside
}

impl LeftoverField {
    fn new(
        raster: &Field,
        cells: Vec<usize>,
        zero: impl Fn(usize) -> bool,
        step: f64,
    ) -> Option<Self> {
        let width = raster.width;
        let height = raster.height;
        let nx = |i: usize| i % width;
        let ny = |i: usize| i / width;
        let mut zeros = Vec::new();
        for &i in &cells {
            zeros.extend(neighbors(i, width, height).filter(|&j| zero(j)));
        }
        zeros.sort_unstable();
        zeros.dedup();
        if zeros.is_empty() {
            return None;
        }
        let all = || cells.iter().chain(&zeros).copied();
        let x0 = all().map(nx).min()?.saturating_sub(3);
        let y0 = all().map(ny).min()?.saturating_sub(3);
        let local_width = all().map(nx).max()? + 4 - x0;
        let local_height = all().map(ny).max()? + 4 - y0;
        let local = |i| (ny(i) - y0) * local_width + nx(i) - x0;
        let mut mask = vec![None; local_width * local_height];
        let mut distances = vec![usize::MAX; mask.len()];
        let mut queue = VecDeque::new();
        for &i in &cells {
            mask[local(i)] = Some(Cell::Unknown);
        }
        for &i in &zeros {
            let j = local(i);
            mask[j] = Some(Cell::Boundary(0.0));
            distances[j] = 0;
            queue.push_back(j);
        }
        while let Some(i) = queue.pop_front() {
            for j in neighbors(i, local_width, local_height) {
                if mask[j].is_some() && distances[j] == usize::MAX {
                    distances[j] = distances[i] + 1;
                    queue.push_back(j);
                }
            }
        }
        let far = cells.iter().copied().max_by_key(|&i| distances[local(i)])?;
        let far_point = raster.index_point(far);
        let far_distance = distances[local(far)];
        for i in cells {
            if distances[local(i)] + 1 >= far_distance
                && distance(raster.index_point(i), far_point) <= 1.5 * raster.pitch
            {
                mask[local(i)] = Some(Cell::Boundary(1.0));
            }
        }
        let grid = Grid::solve_mixed(
            raster.point(x0, y0),
            raster.pitch,
            local_width,
            local_height,
            &mask,
        )?;
        let advance = zeros
            .iter()
            .flat_map(|&i| neighbors(i, width, height))
            .filter(|&i| {
                nx(i) >= x0 && nx(i) < x0 + local_width && ny(i) >= y0 && ny(i) < y0 + local_height
            })
            .filter(|&i| matches!(mask[local(i)], Some(Cell::Unknown | Cell::Boundary(1.0))))
            .map(|i| grid.values[local(i)] * step / raster.pitch)
            .fold(f64::INFINITY, f64::min)
            .clamp(1e-11, 0.35);
        Some(Self {
            grid,
            far: far_point,
            advance,
        })
    }
}
