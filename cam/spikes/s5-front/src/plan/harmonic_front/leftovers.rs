//! Finish stock that remains after the bulk Dirichlet fronts.

#[path = "leftovers/regions.rs"]
mod regions;
use regions::{CentrePatch, CentrePatches, geodesic_distance};

use std::{collections::HashSet, fs::OpenOptions, io::Write, path::PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Block, Contour, FrontHistory, Join, Neck, Planner, Point, Stage, Trial, WALL_MARGIN,
    WallRegion, add, distance, dot, left, lerp, prepare, scale, sub, tangent_runup, unit,
};
use crate::{
    plan::{
        field::Field,
        fronts_pde::{Cell, Grid, area},
        geometry::segment_distance,
        pocket::contains,
    },
    section::MoveKind,
};

const MAX_REBUILDS: usize = 4;
const MAX_RUNGS: usize = 64;
const LEVEL_REFINEMENTS: usize = 6;
const FIELD_END: f64 = 0.998;

#[derive(Clone, Serialize)]
pub(in crate::plan) struct LeftoverRegion {
    region: &'static str,
    location: Point,
    area_mm2: f64,
    centre_width_mm: f64,
    interior_stock_mm2: f64,
    finisher: &'static str,
    residue_mm2: f64,
    reason: Option<&'static str>,
    chains: usize,
    far_patch: Option<Point>,
}

impl LeftoverRegion {
    pub(in crate::plan) fn restore_chart(&mut self, chart: crate::plan::Chart) {
        self.location = chart.world(self.location);
        self.far_patch = self.far_patch.map(|p| chart.world(p));
        self.centre_width_mm *= chart.mm_per_unit;
        let area = chart.mm_per_unit.powi(2);
        self.area_mm2 *= area;
        self.interior_stock_mm2 *= area;
        self.residue_mm2 *= area;
    }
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
        let result = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut file| writeln!(file, "{data}"));
        if let Err(error) = result {
            eprintln!("leftover probe {}: {error}", self.path.display());
        }
    }
}

enum LeftoverGuide<'a> {
    Field(&'a LeftoverField),
    WallBand {
        region: usize,
        width: f64,
        patches: &'a CentrePatches,
        label: usize,
    },
}

impl LeftoverGuide<'_> {
    fn first_increment(&self, step: f64) -> f64 {
        match self {
            Self::Field(field) => field.advance,
            Self::WallBand { width, .. } => (0.65 * step / width).min(1.0),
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

impl<'a> Planner<'a> {
    pub(super) fn structural_leftovers(&self) -> bool {
        self.front_mode.inspect_incomplete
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
            || trial.chain[..=air].windows(2).all(|w| {
                stock.clear_link(w[0], w[1], depth)
                    || stock.retraces_cut(w[0], w[1], depth)
                    || stock.clear_fed_strip(w[0], w[1], depth)
                    || stock.exterior_leg(w[0], w[1], depth)
            })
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
        let clear = |a, b| {
            self.legal(a, b)
                && (stock.clear_link(a, b, self.level.depth)
                    || stock.retraces_cut(a, b, self.level.depth)
                    || stock.clear_fed_strip(a, b, self.level.depth)
                    || stock.exterior_leg(a, b, self.level.depth))
        };
        if clear(from, to) {
            return Some(vec![to]);
        }
        // Cross back on the cleared side. The previous stroke supplies
        // stations on that front even if a chord between the two banks
        // would cut across the still-loaded side of its bow.
        let mut route = Vec::new();
        let mut at = from;
        for &station in history.cleanup_return.iter().rev() {
            if clear(at, to) {
                route.push(to);
                return Some(route);
            }
            if station != at {
                if !clear(at, station) {
                    break;
                }
                route.push(station);
                at = station;
            }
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
        patch: &CentrePatch,
        history: &mut FrontHistory,
    ) {
        history.probe = crate::spike_flag("S5_LEFTOVER_PROBE").map(|path| LeftoverProbe {
            path: path.into(),
            level: self.level.level,
            region,
        });
        if let Some(probe) = &history.probe {
            let stock: Vec<_> = patch
                .stock
                .iter()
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

    pub(super) fn probe_leftover_return(
        &self,
        from: Point,
        route: &[Point],
        history: &FrontHistory,
    ) {
        if let Some(probe) = &history.probe {
            let points: Vec<_> = std::iter::once(from).chain(route.iter().copied()).collect();
            probe.write(json!({"event": "return", "points": points}));
        }
    }

    pub(super) fn probe_leftover_refuse(
        &self,
        points: &[Point],
        block: Block,
        history: &FrontHistory,
    ) {
        if let Some(probe) = &history.probe {
            probe.write(json!({
                "event": "refuse", "points": points, "at": block.at,
                "reason": block.reason,
            }));
        }
    }

    pub(super) fn finish_leftovers(
        &mut self,
        index: usize,
        neck: Option<Neck>,
        walls: &[Contour],
        history: &mut FrontHistory,
    ) -> (Option<Block>, usize) {
        history.finishing_leftovers = true;
        let Some(region) = self.leftover_centre_region(index) else {
            let block = Block {
                at: self.current().unwrap_or_default(),
                reason: "the leftover centre domain is missing",
            };
            self.stops.push(block);
            return (Some(block), 0);
        };
        let cell_area = self.field.pitch.powi(2);
        let removal_floor = self.leftover_removal_floor();
        let mut patches = CentrePatches::new(self, &region, neck);
        for _ in 0..MAX_REBUILDS {
            let before = history.accepted;
            for (label, patch) in patches.patches.iter().enumerate() {
                let before_stock = self.patch_stock(patch);
                if before_stock as f64 * cell_area < removal_floor {
                    continue;
                }
                let Some(width) = patch.width else {
                    continue;
                };
                let wall_band = width <= self.step + 0.5 * self.field.pitch;
                let finisher = if wall_band {
                    "wall-offset bands"
                } else {
                    "leftover arcs"
                };
                self.start_leftover_probe(finisher, patch, history);
                history.cutting_leftover = !wall_band;
                history.wall_bands = wall_band;
                history.cleanup_return.clear();
                let first = history.accepted;
                let mut far_patch = None;
                let refusal = if wall_band {
                    self.cut_leftover_guide(
                        &LeftoverGuide::WallBand {
                            region: index,
                            width: width.max(self.field.pitch),
                            patches: &patches,
                            label,
                        },
                        history,
                    )
                } else if let Some(field) =
                    LeftoverField::new(&self.field, patch, &patches.geodesic, self.step)
                {
                    far_patch = Some(field.far);
                    self.cut_leftover_guide(&LeftoverGuide::Field(&field), history)
                } else {
                    Some(Block {
                        at: self.field.index_point(patch.far),
                        reason: "could not solve the leftover field with the cleared and far boundaries",
                    })
                };
                let residue_mm2 = self.patch_stock(patch) as f64 * cell_area;
                self.leftover_regions.push(LeftoverRegion {
                    region: "connected centre region",
                    location: self.field.index_point(patch.far),
                    area_mm2: before_stock as f64 * cell_area,
                    centre_width_mm: width,
                    interior_stock_mm2: patch
                        .stock
                        .iter()
                        .filter(|&&i| region.contains(self.field.index_point(i)))
                        .count() as f64
                        * cell_area,
                    finisher,
                    residue_mm2,
                    reason: refusal
                        .filter(|_| residue_mm2 >= removal_floor)
                        .map(|block| block.reason),
                    chains: history.accepted - first,
                    far_patch,
                });
            }
            if history.accepted == before {
                break;
            }
            patches = CentrePatches::new(self, &region, neck);
        }

        history.cutting_leftover = false;
        history.wall_bands = false;
        history.probe = None;
        if let Some(neck) = neck {
            self.clear_neck(neck, history);
        }
        let first_wall = self.pass_tags.len();
        let wall_refusal = self.finish_harmonic_wall(walls, history);
        let wall_branches = self.pass_tags.len() - first_wall;

        let mut unresolved = None;
        let remaining = CentrePatches::new(self, &region, neck);
        for patch in &remaining.patches {
            if (patch.stock.len() as f64 * cell_area) < removal_floor {
                continue;
            }
            let reason = if patch.cleared.is_empty() {
                "leftover region has no swept cutter-centre boundary"
            } else if let Some(block) = wall_refusal
                && remaining.wall_station(
                    &self.field,
                    remaining.labels[patch.far].unwrap_or(usize::MAX),
                    block.at,
                )
            {
                block.reason
            } else {
                "no certified leftover arc or wall-offset band reached this stock"
            };
            let block = Block {
                at: self.field.index_point(patch.far),
                reason,
            };
            self.stops.push(block);
            unresolved = Some(block);
        }
        (unresolved.or(wall_refusal), wall_branches)
    }

    fn leftover_removal_floor(&self) -> f64 {
        self.field.pitch.powi(2).max(0.20 * self.step.powi(2))
    }

    fn patch_stock(&self, patch: &CentrePatch) -> usize {
        patch
            .stock
            .iter()
            .filter(|&&i| self.field.remaining[i])
            .count()
    }

    fn leftover_centre_region(&self, index: usize) -> Option<CentreRegion<'a>> {
        let rings = &self.level.section.centre_domain_polylines;
        let outer = rings.get(index)?;
        let holes = rings
            .iter()
            .filter(|ring| area(ring) < 0.0 && ring.first().is_some_and(|&p| contains(outer, p)))
            .map(Vec::as_slice)
            .collect();
        Some(CentreRegion { outer, holes })
    }

    fn cut_leftover_guide(
        &mut self,
        guide: &LeftoverGuide<'_>,
        history: &mut FrontHistory,
    ) -> Option<Block> {
        let mut phase: f64 = 0.0;
        let mut increment = guide.first_increment(self.step);
        let minimum = (increment / 256.0).max(1e-14);
        let mut refusal = None;
        let removal_floor = self.leftover_removal_floor();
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
                for points in self.leftover_level(guide, next) {
                    match self.try_harmonic_interval(&points, false, false, false, history) {
                        Ok((front, lead)) => {
                            let removal = front
                                .trial
                                .chain
                                .get(lead..)
                                .map_or(0.0, |arc| self.arc_removal(arc));
                            if removal < removal_floor {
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
                    let candidates = self.leftover_level(guide, target);
                    for points in candidates {
                        match self.try_harmonic_interval(&points, false, finishing, true, history) {
                            Ok((front, lead)) => {
                                let removal = front
                                    .trial
                                    .chain
                                    .get(lead..)
                                    .map_or(0.0, |arc| self.arc_removal(arc));
                                if removal >= removal_floor {
                                    best = Some((target, front, lead, removal));
                                    break;
                                }
                            }
                            Err(block) => {
                                refusal = Some(block);
                                let first = closest_station(&points, block.at) + 1;
                                if first + 4 < points.len()
                                    && self.arc_removal(&points[first..]) >= removal_floor
                                    && let Ok((mut front, lead)) = self.try_harmonic_interval(
                                        &points[first..],
                                        false,
                                        finishing,
                                        true,
                                        history,
                                    )
                                {
                                    let removal = front
                                        .trial
                                        .chain
                                        .get(lead..)
                                        .map_or(0.0, |arc| self.arc_removal(arc));
                                    if removal >= removal_floor {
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
                if let Some(arc) = front.trial.chain.get(lead..) {
                    self.probe_leftover_accept(arc, history);
                }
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

    fn leftover_level(&self, guide: &LeftoverGuide<'_>, phase: f64) -> Vec<Vec<Point>> {
        let contours: Vec<Contour> = match guide {
            LeftoverGuide::Field(field) => field
                .grid
                .trace(phase)
                .into_iter()
                .filter_map(|mut contour| {
                    contour.points.reverse();
                    if contour.closed {
                        contour.points.push(*contour.points.first()?);
                    }
                    Some(contour)
                })
                .flat_map(|contour| self.clip_leftover_arc(&contour))
                .collect(),
            LeftoverGuide::WallBand { region, width, .. } => {
                let offset = (1.0 - phase) * width;
                WallRegion::new(self, *region)
                    .parallel_boundary(WALL_MARGIN + offset)
                    .into_iter()
                    .filter_map(|contour| prepare(contour, 0.55 * self.spacing, true))
                    .map(|contour| self.station_harmonic_wall(contour))
                    .collect()
            }
        };
        let belongs = |p| match guide {
            LeftoverGuide::Field(_) => true,
            LeftoverGuide::WallBand { patches, label, .. } => {
                patches.wall_station(&self.field, *label, p)
            }
        };
        let mut spans = Vec::new();
        for contour in contours {
            let mut points = contour.points;
            if contour.closed {
                let unloaded =
                    points
                        .iter()
                        .zip(points.iter().cycle().skip(1))
                        .position(|(&a, &b)| {
                            !belongs(lerp(a, b, 0.5))
                                || self.material.clear_capsule(a, b, self.radius)
                        });
                if let Some(seam) = unloaded {
                    let n = points.len();
                    points.rotate_left((seam + 1) % n);
                }
                if let Some(&first) = points.first() {
                    points.push(first);
                }
            }
            let loaded = |w: &[Point]| {
                belongs(lerp(w[0], w[1], 0.5))
                    && !self.material.clear_capsule(w[0], w[1], self.radius)
            };
            let mut first = None;
            let mut last = 0;
            let mut clear_mm = 0.0;
            for (i, pair) in points.windows(2).enumerate() {
                if loaded(pair) {
                    first.get_or_insert(i);
                    last = i + 1;
                    clear_mm = 0.0;
                } else if first.is_some() {
                    clear_mm += distance(pair[0], pair[1]);
                    if clear_mm >= self.step {
                        if let Some(start) = first.take() {
                            self.push_leftover_span(&mut spans, &points[start..=last]);
                        }
                    }
                }
            }
            if let Some(start) = first {
                self.push_leftover_span(&mut spans, &points[start..=last]);
            }
        }
        spans.sort_by(|a, b| span_length(b).total_cmp(&span_length(a)));
        spans
    }

    fn push_leftover_span(&self, spans: &mut Vec<Vec<Point>>, points: &[Point]) {
        if points.len() >= 3
            && span_length(points) >= self.step
            && self.arc_removal(points) >= self.leftover_removal_floor()
        {
            spans.push(points.to_vec());
        }
    }

    pub(super) fn arc_removal(&self, points: &[Point]) -> f64 {
        let cells: HashSet<_> = points
            .windows(2)
            .flat_map(|w| self.field.swept_cells(w[0], w[1], self.radius))
            .collect();
        cells.len() as f64 * self.field.pitch.powi(2)
    }

    fn clip_leftover_arc(&self, trace: &Contour) -> Vec<Contour> {
        let admits = |p| self.legal(p, p);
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
        let enclosed = self.field.enclosed_at(points[0]);
        for attempt in 0..if enclosed { 8 } else { 4 } {
            let first_stock = rest
                .windows(2)
                .position(|w| !self.material.clear_capsule(w[0], w[1], self.radius));
            let Some(first_stock) = first_stock else {
                return None;
            };
            let blocked = closest_station(rest, refusal.at);
            // Once a lobe shoulder refuses a restart, look past that
            // shoulder as well as beside it. The next far tip still gets
            // an independent exact-wall attempt in the same direction.
            let skip = if enclosed && attempt >= 2 {
                1 << (attempt - 2)
            } else {
                1
            };
            let start = first_stock.max(blocked + skip);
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

fn span_length(points: &[Point]) -> f64 {
    points.windows(2).map(|w| distance(w[0], w[1])).sum()
}

fn closest_station(points: &[Point], at: Point) -> usize {
    points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| distance(**a, at).total_cmp(&distance(**b, at)))
        .map_or(0, |(i, _)| i)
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
    fn new(raster: &Field, patch: &CentrePatch, geodesic: &[u32], step: f64) -> Option<Self> {
        let width = raster.width;
        let height = raster.height;
        let nx = |i: usize| i % width;
        let ny = |i: usize| i / width;
        let all = || patch.cells.iter().chain(&patch.cleared).copied();
        let x0 = all().map(nx).min()?.saturating_sub(3);
        let y0 = all().map(ny).min()?.saturating_sub(3);
        let local_width = all().map(nx).max()? + 4 - x0;
        let local_height = all().map(ny).max()? + 4 - y0;
        let local = |i| (ny(i) - y0) * local_width + nx(i) - x0;
        let mut mask = vec![None; local_width * local_height];
        let far_width = patch.width?;
        let far_point = raster.index_point(patch.far);
        for &i in &patch.cells {
            let from_clear = geodesic_distance(raster, geodesic[i]);
            let far = from_clear >= far_width - 0.5 * step;
            mask[local(i)] = Some(if far {
                Cell::Boundary(1.0)
            } else {
                Cell::Unknown
            });
        }
        for &i in &patch.cleared {
            mask[local(i)] = Some(Cell::Boundary(0.0));
        }
        let grid = Grid::solve_mixed(
            raster.point(x0, y0),
            raster.pitch,
            local_width,
            local_height,
            &mask,
        )?;
        let mut slopes: Vec<_> = patch
            .cleared
            .iter()
            .flat_map(|&i| neighbors(i, width, height))
            .filter(|&i| {
                nx(i) >= x0 && nx(i) < x0 + local_width && ny(i) >= y0 && ny(i) < y0 + local_height
            })
            .filter(|&i| matches!(mask[local(i)], Some(Cell::Unknown | Cell::Boundary(1.0))))
            .map(|i| grid.values[local(i)] * step / raster.pitch)
            .filter(|&advance| advance > 0.0)
            .collect();
        slopes.sort_by(f64::total_cmp);
        let advance = slopes.get(slopes.len() / 4).copied()?.clamp(1e-11, 0.35);
        Some(Self {
            grid,
            far: far_point,
            advance,
        })
    }
}
