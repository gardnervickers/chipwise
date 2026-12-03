//! Finish stock that remains after the bulk Dirichlet fronts.

use std::{
    collections::{HashSet, VecDeque},
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
};

use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Block, Contour, FrontHistory, FrontTrim, GAP_FLOOR_SHARE, Join, Neck, Planner, Point, Stage,
    Trial, WALL_MARGIN, WallRegion, add, distance, dot, left, lerp, prepare, scale, sub,
    tangent_runup, unit,
};
use crate::{
    plan::{
        field::Field,
        fronts_pde::{Cell, Grid, area},
        geometry::{proper_crossing, segment_distance},
        pocket::contains,
    },
    section::MoveKind,
};

const MIN_AREA_MM2: f64 = 2.0;
const MAX_RUNGS: usize = 64;
const LEVEL_REFINEMENTS: usize = 6;
const MIN_REMOVAL_MM2: f64 = 1.0;
const FIELD_END: f64 = 0.998;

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

pub(super) struct LeftoverProbe {
    path: PathBuf,
    level: usize,
    region: &'static str,
}

impl LeftoverProbe {
    fn write(&self, mut data: Value) {
        data["level"] = json!(self.level);
        data["region"] = json!(self.region);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .expect("open leftover probe");
        writeln!(file, "{data}").expect("write leftover probe");
    }
}

enum LeftoverGuide<'a> {
    Field(&'a LeftoverField),
    Channel {
        wall: [Point; 2],
        start: f64,
        throat: f64,
    },
}

impl LeftoverGuide<'_> {
    fn first_increment(&self, step: f64) -> f64 {
        match self {
            Self::Field(field) => 3.0 * field.advance,
            Self::Channel { start, throat, .. } => step / (throat - start).abs(),
        }
    }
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
        self.front_mode.inspect_incomplete && self.level.is_structural_leftover_fixture()
    }

    pub(super) fn front_removes_stock(&self, points: &[Point]) -> bool {
        points
            .windows(2)
            .any(|w| !self.material.clear_capsule(w[0], w[1], self.radius))
    }

    pub(super) fn sync_leftover_clearance(&self, history: &mut FrontHistory) {
        let Some(model) = crate::eval::posted_model() else {
            return;
        };
        if history.clearance.is_none() {
            history.clearance =
                crate::clearance::ClearedColumns::new(self.level, model).map(|stock| (1, stock));
        }
        let Some((first, stock)) = history.clearance.as_mut() else {
            return;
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
    }

    pub(super) fn leftover_arrival_clear(&self, trial: &Trial, history: &mut FrontHistory) -> bool {
        if crate::eval::posted_model().is_none() {
            return true;
        }
        self.sync_leftover_clearance(history);
        let Some((_, stock)) = &history.clearance else {
            return false;
        };
        let depth = self.level.depth;
        if !matches!(trial.join, Join::Continue) && !stock.clear_arrival(trial.chain[0], depth) {
            return false;
        }
        let air = trial
            .clear_chords
            .iter()
            .take_while(|&&clear| clear)
            .count();
        air == 0
            || stock.clear_arrival(trial.chain[air], depth)
            || trial.chain[..=air]
                .windows(2)
                .all(|w| stock.clear_link(w[0], w[1], depth))
    }

    pub(super) fn leftover_return(
        &self,
        to: Point,
        next: Point,
        history: &FrontHistory,
    ) -> Option<Vec<Point>> {
        let from = self.current()?;
        let Some((_, stock)) = &history.clearance else {
            return self.pocket_link(to, Some(next));
        };
        let clear = |a, b| self.legal(a, b) && stock.clear_link(a, b, self.level.depth);
        if clear(from, to) {
            return Some(vec![to]);
        }
        self.pocket_link(to, Some(next)).filter(|route| {
            std::iter::once(from)
                .chain(route.iter().copied())
                .zip(route.iter().copied())
                .all(|(a, b)| clear(a, b))
        })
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
        for along in [0.65, 1.10, 1.55] {
            for reach in [1.0, 2.0, 3.0] {
                let from = add(
                    add(target, scale(tangent, -along * self.radius)),
                    scale(left(tangent), reach * self.step),
                );
                if !self.pocket_link_clear(from, from) {
                    continue;
                }
                let n = (distance(from, target) / (0.55 * self.spacing)).ceil() as usize;
                let chain = tangent_runup(from, tangent, target, tangent, n);
                if chain.windows(2).all(|w| self.legal(w[0], w[1])) {
                    starts.push(chain);
                    break;
                }
            }
        }
        starts
    }

    fn start_leftover_probe(
        &self,
        region: &'static str,
        patches: &[&StockPatch],
        history: &mut FrontHistory,
    ) {
        history.probe = std::env::var_os("S5_LEFTOVER_PROBE").map(|path| LeftoverProbe {
            path: path.into(),
            level: self.level.level,
            region,
        });
        if let Some(probe) = &history.probe {
            let stock: Vec<_> = patches
                .iter()
                .flat_map(|patch| &patch.cells)
                .filter(|&&i| self.field.remaining[i])
                .map(|&i| self.field.index_point(i))
                .collect();
            probe.write(json!({
                "event": "start",
                "pitch": self.field.pitch,
                "stock": stock,
                "walls": self.level.section.centre_domain_polylines,
            }));
        }
    }

    pub(super) fn probe_leftover_accept(&self, points: &[Point], history: &FrontHistory) {
        if let Some(probe) = &history.probe {
            probe.write(json!({"event": "accept", "points": points}));
        }
    }

    pub(super) fn probe_leftover_refuse(
        &self,
        points: &[Point],
        block: Block,
        history: &FrontHistory,
    ) {
        if let Some(probe) = &history.probe {
            let mut collisions = Vec::new();
            for w in points.windows(2) {
                let midpoint = lerp(w[0], w[1], 0.5);
                for [c, d] in self
                    .cut_chords
                    .near(midpoint, distance(w[0], w[1]), self.step)
                {
                    if proper_crossing(w[0], w[1], c, d) && !collisions.contains(&[c, d]) {
                        collisions.push([c, d]);
                    }
                }
            }
            probe.write(json!({
                "event": "refuse", "points": points, "at": block.at,
                "reason": block.reason, "collisions": collisions,
            }));
        }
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
        let before_wall: Vec<_> = original.iter().map(|p| self.patch_stock(p)).collect();
        let mut wall_refusal = None;
        let mut wall_branches = 0;
        if open {
            let wall_zone = if split.is_some() {
                Zone::Band
            } else {
                Zone::Whole
            };
            let patches: Vec<_> = original.iter().filter(|p| p.zone == wall_zone).collect();
            self.start_leftover_probe(region_name(wall_zone, open, index), &patches, history);
            (wall_refusal, wall_branches) = if split.is_some() {
                let first = self.pass_tags.len();
                let refusal = self.finish_harmonic_wall(walls, history);
                (refusal, self.pass_tags.len() - first)
            } else {
                self.finish_leftover_wall_band(index, walls, history)
            };
        }
        let after_open_wall: Vec<_> = original.iter().map(|p| self.patch_stock(p)).collect();
        for zone in [Zone::LowerFunnel, Zone::UpperFunnel, Zone::Whole] {
            if !original.iter().any(|patch| patch.zone == zone) || (open && split.is_none()) {
                continue;
            }
            let patches: Vec<_> = original.iter().filter(|patch| patch.zone == zone).collect();
            let remaining = |planner: &Self| {
                patches
                    .iter()
                    .map(|p| planner.patch_stock(p))
                    .sum::<usize>()
            };
            self.start_leftover_probe(region_name(zone, open, index), &patches, history);
            history.cutting_leftover = true;
            let first = history.accepted;
            let mut far = None;
            let mut refused = None;
            let channel = shoulder
                .zip(split)
                .filter(|(_, split)| split.east - split.west < 6.0 * self.radius)
                .map(|(wall, split)| {
                    let heading = unit(sub(wall[1], wall[0]));
                    let throat = dot(sub(split.neck.midpoint(), wall[0]), heading);
                    let south = zone == Zone::LowerFunnel;
                    let starts_at_origin = south == (wall[1][1] > wall[0][1]);
                    let start = if starts_at_origin {
                        0.0
                    } else {
                        distance(wall[0], wall[1])
                    };
                    LeftoverGuide::Channel {
                        wall,
                        start,
                        throat,
                    }
                });
            for _ in 0..2 {
                let before = remaining(self);
                if before as f64 * self.field.pitch.powi(2) < MIN_AREA_MM2 {
                    break;
                }
                let fields = self.leftover_fields(index, zone, split);
                for field in &fields {
                    far.get_or_insert(field.far);
                    if let Some(probe) = &history.probe {
                        let contours: Vec<_> = (1..16)
                            .flat_map(|i| field.grid.trace(i as f64 / 16.0))
                            .map(|contour| contour.points)
                            .collect();
                        probe.write(
                            json!({"event": "field", "far": field.far, "contours": contours}),
                        );
                    }
                }
                refused = if let Some(guide) = &channel {
                    self.cut_leftover_guide(guide, zone, split, walls, history)
                } else {
                    let mut refusal = None;
                    for field in &fields {
                        refusal = self
                            .cut_leftover_guide(
                                &LeftoverGuide::Field(field),
                                zone,
                                split,
                                walls,
                                history,
                            )
                            .or(refusal);
                    }
                    refusal
                }
                .or(refused);
                let removed = (before - remaining(self)) as f64 * self.field.pitch.powi(2);
                if removed < MIN_AREA_MM2 {
                    break;
                }
            }
            history.cutting_leftover = false;
            arc_counts.push((
                zone,
                history.accepted - first,
                far,
                refused,
                channel.is_some(),
            ));
        }
        let after_arcs: Vec<_> = original.iter().map(|p| self.patch_stock(p)).collect();
        if let Some(neck) = neck {
            history.probe = None;
            self.clear_neck(neck, history);
        }
        if !open {
            (wall_refusal, wall_branches) = self.finish_leftover_wall_band(index, walls, history);
        }
        history.probe = None;
        let mut unresolved = None;
        let cell_area = self.field.pitch.powi(2);
        for (i, patch) in original.iter().enumerate() {
            let (arcs, far_patch, arc_refusal, channel) = arc_counts
                .iter()
                .find(|row| row.0 == patch.zone)
                .map_or((0, None, None, false), |row| (row.1, row.2, row.3, row.4));
            let residue_mm2 = self.patch_stock(patch) as f64 * cell_area;
            let removed_by_arcs = after_arcs[i] < after_open_wall[i];
            let removed_by_band = after_open_wall[i] < before_wall[i]
                || residue_mm2 < after_arcs[i] as f64 * cell_area;
            let finisher = match (removed_by_arcs, removed_by_band, channel) {
                (true, true, _) if arcs == 0 => "wall pass and adjacent cleanup",
                (true, false, _) if arcs == 0 => "adjacent cleanup",
                (true, true, true) => "channel strokes and wall pass",
                (true, false, true) => "channel strokes",
                (true, true, false) => "leftover arcs and wall-offset band",
                (true, false, false) => "leftover arcs",
                (false, true, _) => "wall-offset band",
                (false, false, _) => "recorded gap",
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
                region: region_name(patch.zone, open, index),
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

    fn cut_leftover_guide(
        &mut self,
        guide: &LeftoverGuide<'_>,
        zone: Zone,
        split: Option<Split>,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let mut phase: f64 = 0.0;
        let mut increment = guide.first_increment(self.step);
        let minimum = (increment / 256.0).max(1e-14);
        let mut refusal = None;
        let mut skipped = 0;
        let mut partial = 0;
        for _ in 0..MAX_RUNGS {
            if phase >= FIELD_END - minimum {
                break;
            }
            let mut low = phase;
            let mut high = None;
            let mut next = (phase + increment).min(FIELD_END);
            let mut best = None;
            let mut blocked = false;
            for _ in 0..LEVEL_REFINEMENTS {
                let mut too_high = false;
                let mut on_aim = false;
                for points in self.leftover_level(guide, next, zone, split, walls) {
                    match self.try_harmonic_interval(&points, false, false, false, history) {
                        Ok((front, lead)) => {
                            let removal = self.arc_removal(&front.trial.chain[lead..]);
                            if removal < MIN_REMOVAL_MM2 {
                                continue;
                            }
                            on_aim = front.trial.peak >= 0.92 * self.aim;
                            if on_aim || best.as_ref().is_none_or(|&(_, _, _, area)| removal > area)
                            {
                                best = Some((next, front, lead, removal));
                            }
                            if on_aim {
                                break;
                            }
                        }
                        Err(block) => {
                            blocked = true;
                            too_high = true;
                            refusal = Some(block);
                        }
                    }
                }
                if on_aim {
                    break;
                }
                if too_high {
                    high = Some(next);
                } else {
                    low = next;
                }
                let trial = high.map_or_else(
                    || (phase + 3.0 * (next - phase)).min(FIELD_END),
                    |upper| 0.5 * (low + upper),
                );
                if (trial - next).abs() < minimum {
                    break;
                }
                next = trial;
            }
            if best.is_none() && blocked {
                // The normal search has reached its minimum useful removal.
                // Retry from the failed bracket, first taking a certified
                // normal prefix and then trying the recorded allowance.
                let target = high.unwrap_or(next);
                for finishing in [false, true] {
                    let candidates = self.leftover_level(guide, target, zone, split, walls);
                    for mut points in candidates {
                        if !finishing && matches!(guide, LeftoverGuide::Field(_)) {
                            points = self
                                .respace_harmonic_shoulder(
                                    &Contour {
                                        points,
                                        closed: false,
                                    },
                                    FrontTrim::default(),
                                )
                                .points;
                        }
                        match self.try_harmonic_interval(&points, false, finishing, true, history) {
                            Ok((front, lead)) => {
                                let removal = self.arc_removal(&front.trial.chain[lead..]);
                                if removal >= MIN_REMOVAL_MM2 {
                                    best = Some((target, front, lead, removal));
                                    break;
                                }
                            }
                            Err(block) => {
                                refusal = Some(block);
                                let first = closest_station(&points, block.at) + 1;
                                if first + 4 < points.len()
                                    && self.arc_removal(&points[first..]) >= MIN_REMOVAL_MM2
                                    && let Ok((mut front, lead)) = self.try_harmonic_interval(
                                        &points[first..],
                                        false,
                                        finishing,
                                        true,
                                        history,
                                    )
                                {
                                    let removal = self.arc_removal(&front.trial.chain[lead..]);
                                    if removal >= MIN_REMOVAL_MM2 {
                                        front.stopped = Some(block);
                                        best = Some((target, front, lead, removal));
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if best.is_some() {
                        break;
                    }
                }
            }
            if let Some((level, front, lead, _)) = best {
                let full = front.stopped.is_none();
                partial = if full { 0 } else { partial + 1 };
                self.probe_leftover_accept(&front.trial.chain[lead..], history);
                self.commit_harmonic(front, history);
                increment = (level - phase).max(minimum) * 1.6;
                if full {
                    phase = level;
                }
                skipped = 0;
                if partial >= 3 {
                    // Rebuild the boundary from the swept raster instead of
                    // following a stack of prefixes at the same field level.
                    break;
                }
            } else {
                // Continue searching on this field beyond a local refusal.
                // The outer pass will rebuild any remaining loaded field
                // against the stock left by successful cuts.
                skipped += 1;
                let station = (phase + increment).max(next).min(FIELD_END);
                if skipped >= 6 || station <= phase {
                    break;
                }
                increment = (3.0 * increment).min(FIELD_END - phase);
                if station == FIELD_END {
                    break;
                }
            }
        }
        refusal
    }

    fn leftover_level(
        &self,
        guide: &LeftoverGuide<'_>,
        phase: f64,
        zone: Zone,
        split: Option<Split>,
        walls: &[Contour],
    ) -> Vec<Vec<Point>> {
        let contours = match guide {
            LeftoverGuide::Field(field) => {
                let mut traces = field.grid.trace(phase);
                for contour in &mut traces {
                    contour.points.reverse(); // Climb with remaining stock on the right.
                    if contour.closed {
                        contour.points.push(contour.points[0]);
                    }
                }
                traces
            }
            LeftoverGuide::Channel {
                wall: [a, b],
                start,
                throat,
            } => {
                let station = start + (throat - start) * phase;
                let points = self.funnel_arc(
                    *a,
                    unit(sub(*b, *a)),
                    station,
                    (throat - start).signum(),
                    *throat,
                );
                if points.len() < 3 {
                    return Vec::new();
                }
                vec![Contour {
                    points,
                    closed: false,
                }]
            }
        };
        contours
            .iter()
            .flat_map(|trace| self.clip_leftover_arc(trace, zone, split))
            .filter_map(|contour| {
                let points = contour.points;
                let loaded = |w: &[Point]| !self.material.clear_capsule(w[0], w[1], self.radius);
                let first = points.windows(2).position(loaded)?;
                let last = points.windows(2).rposition(loaded)? + 1;
                // Keep a short clean tangent at the arrival. The trailing
                // endpoint is the last capsule that actually removes stock.
                let runin = (self.radius / self.spacing).ceil() as usize;
                let mut span = points[first.saturating_sub(runin)..=last].to_vec();
                if span.len() < 3 {
                    return None;
                }
                if matches!(guide, LeftoverGuide::Field(_)) {
                    self.merge_pocket_runout(&mut span, walls);
                }
                Some(span)
            })
            .collect()
    }

    fn arc_removal(&self, points: &[Point]) -> f64 {
        let cells: HashSet<_> = points
            .windows(2)
            .flat_map(|w| self.field.swept_cells(w[0], w[1], self.radius))
            .collect();
        cells.len() as f64 * self.field.pitch.powi(2)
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
                let contour = self.station_harmonic_wall(contour);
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

fn region_name(zone: Zone, open: bool, index: usize) -> &'static str {
    match zone {
        Zone::LowerFunnel => "south funnel",
        Zone::UpperFunnel => "north funnel",
        Zone::Band => "boss-top band and perimeter",
        Zone::Whole if open => "exterior wall band",
        Zone::Whole if index == 2 => "left lobe",
        Zone::Whole => "right lobe",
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
