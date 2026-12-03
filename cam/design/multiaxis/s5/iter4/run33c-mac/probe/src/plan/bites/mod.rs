//! Offline pass-commit bite replay. This module exists only in scratch.
use std::{
    collections::BTreeMap,
    error::Error,
    path::{Path, PathBuf},
    time::Instant,
};

use super::{
    EPS,
    geometry::{CutChords, add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    motion::{CutRejection, CutReplay, at},
};
use crate::{
    clearance::{ClearedColumns, PostedModel},
    eval::{FinishStretch, TravelDomain, evaluate_tagged_after},
    section::{LeadTag, Level, MoveKind, PassTag, PathException, PathPoint, Point},
};
use serde::{Deserialize, Serialize};

const MIN_REMOVAL_CELLS: usize = 4;
const HEADING_SPACING: usize = 5;

fn maximum_turn(chord: f64, radius: f64) -> f64 {
    2.0 * (2.0 * chord / radius).min(1.0).asin()
}

#[derive(Deserialize)]
struct Input {
    level: usize,
    pitch_mm: f64,
    cells_mm: Vec<Point>,
    frozen_directory: PathBuf,
    baseline_directory: PathBuf,
    commit_directory: PathBuf,
    posted_model: PathBuf,
}
#[derive(Deserialize)]
struct Model {
    planner_model: PostedModel,
}

#[derive(Deserialize)]
struct Archived {
    after_path: Vec<PathPoint>,
    pass_tags: Vec<PassTag>,
    lead_tags: Vec<LeadTag>,
    path_exceptions: Vec<PathException>,
    finish_stretches: Vec<FinishStretch>,
    finish_stretch_mm: f64,
}

#[derive(Clone, Copy, Debug, Ord, PartialOrd, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Refusal {
    Load,
    AboveAim,
    Direction,
    Protected,
    NoRemoval,
    TerminationMinimum,
    AllowanceBudget,
    ExactRetrace,
}

#[derive(Default, Serialize)]
struct Counts {
    offers: BTreeMap<Refusal, usize>,
    accepted_stops: BTreeMap<Refusal, usize>,
    boundary_hits: usize,
    boundary_no_tangent: usize,
    slide_candidates: usize,
    accepted_slide_chords: usize,
    accepted_slide_mm: f64,
    accepted_slide_bites: usize,
    committed_crossing_chords: usize,
    committed_crossing_mm: f64,
}

#[derive(Clone, Copy)]
struct Station {
    index: usize,
    point: Point,
}

#[derive(Serialize)]
struct StationReport {
    index: Option<usize>,
    point: Point,
    pass_end: usize,
    sweep: usize,
    chain_station: bool,
    refusal: Option<Refusal>,
}

#[derive(Serialize)]
struct Bite {
    station: Point,
    station_index: Option<usize>,
    swept_access_mm: f64,
    first_heading_deg: f64,
    first_peak_deg: f64,
    pass_end: usize,
    points: Vec<Point>,
    length_mm: f64,
    removed_cells: usize,
    finishing_mm: f64,
    first_chord: usize,
    last_chord: usize,
    stop: Refusal,
    slide_edges: Vec<[Point; 2]>,
}

#[derive(Clone)]
struct Stock {
    committed: ClearedColumns,
    section: CutReplay,
    remaining: Vec<Point>,
}

#[derive(Clone, Copy)]
struct Step {
    point: Point,
    heading: Point,
    hits: usize,
    engagement: f64,
    finishing: bool,
    slide: bool,
}

struct Search<'a> {
    level: &'a Level,
    domain: TravelDomain,
    edges: Vec<[Point; 2]>,
    band: f64,
}

fn angular_refusal(error: CutRejection) -> Refusal {
    if error.left_deg > 0.0 {
        Refusal::Direction
    } else {
        Refusal::Load
    }
}

fn point_projection(p: Point, a: Point, b: Point) -> Point {
    let v = sub(b, a);
    lerp(a, b, (dot(sub(p, a), v) / dot(v, v)).clamp(0.0, 1.0))
}

impl Search<'_> {
    fn new(level: &Level) -> Search<'_> {
        let edges = level
            .section
            .centre_domain_polylines
            .iter()
            .flat_map(|ring| {
                ring.iter()
                    .copied()
                    .zip(ring.iter().copied().cycle().skip(1))
                    .filter(|(a, b)| distance(*a, *b) > EPS)
                    .map(|(a, b)| [a, b])
            })
            .collect();
        Search {
            level,
            domain: TravelDomain::new(&level.section, level.tool_radius),
            edges,
            band: crate::tolerance::band(&level.section, level.tool_radius),
        }
    }

    fn check(
        &self,
        stock: &Stock,
        a: Point,
        b: Point,
        allow_finish: bool,
    ) -> Result<(f64, bool), Refusal> {
        if !self.domain.protected_clear(a, b) {
            return Err(Refusal::Protected);
        }
        let test = |finishing| {
            let section = stock
                .section
                .clone()
                .sweep_peak(a, b, true, finishing)
                .map_err(angular_refusal)?;
            let scheduled = stock
                .section
                .bite_load(&stock.committed, a, b, self.level.depth, finishing)
                .map_err(angular_refusal)?;
            Ok(section.max(scheduled))
        };
        match test(false) {
            Ok(load) => Ok((load, false)),
            Err(Refusal::Load) if allow_finish => test(true).map(|load| (load, true)),
            Err(reason) => Err(reason),
        }
    }

    fn slide(
        &self,
        a: Point,
        b: Point,
        heading: Point,
        step: f64,
        first: bool,
    ) -> Vec<(Point, Point)> {
        let mut lo = 0.0;
        let mut hi = 1.0;
        let centre = |p| self.domain.centre_legal_in_band(a, p, self.band);
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            if centre(lerp(a, b, mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let contact = lerp(a, b, lo);
        let roundoff = crate::tolerance::chart_roundoff(self.level.tool_radius);
        let min_chord = self.level.tool_radius / 512.0;
        let mut result = Vec::new();
        for &[c, d] in &self.edges {
            let p = point_projection(contact, c, d);
            if distance(p, contact) > self.band + roundoff {
                continue;
            }
            let tangent = unit(sub(d, c));
            let q = if dot(tangent, heading) >= 0.0 { d } else { c };
            let toward = unit(sub(q, p));
            let remaining = (step - distance(a, p)).max(min_chord);
            let endpoint = add(p, scale(toward, remaining.min(distance(p, q))));
            let length = distance(a, endpoint);
            if length < min_chord || length > step + self.band || !centre(endpoint) {
                continue;
            }
            let actual = unit(sub(endpoint, a));
            let max_turn = maximum_turn(length, self.level.tool_radius);
            if !first && dot(heading, actual) < max_turn.cos() - EPS {
                continue;
            }
            let next_heading = if distance(p, endpoint) > EPS {
                toward
            } else {
                actual
            };
            // Bound both the connector chord and the change into the edge tangent.
            if dot(actual, next_heading) < max_turn.cos() - EPS {
                continue;
            }
            if result
                .iter()
                .all(|(old, _)| distance(*old, endpoint) > roundoff)
            {
                result.push((endpoint, next_heading));
            }
        }
        result
    }

    fn step(
        &self,
        stock: &Stock,
        a: Point,
        heading: Option<Point>,
        allow_finish: bool,
        counts: &mut Counts,
    ) -> Result<Step, Refusal> {
        let radius = self.level.tool_radius;
        let aim = self.level.max_engagement_rad.to_degrees();
        if stock.remaining.is_empty() {
            return Err(Refusal::NoRemoval);
        }
        let first = heading.is_none();
        let mut failure = (f64::INFINITY, Refusal::NoRemoval);
        let mut best: Option<(Step, usize, f64)> = None;
        let mut sampled = Vec::<Point>::new();
        for length in [radius / 16.0, radius / 32.0] {
            let directions: Vec<_> = if let Some(base) = heading {
                let bound = maximum_turn(length, radius);
                [0.0_f64, -5.0, 5.0, -10.0, 10.0, -15.0, 15.0]
                    .into_iter()
                    .map(|degrees| degrees.to_radians().clamp(-bound, bound))
                    .map(|theta| add(scale(base, theta.cos()), scale(left(base), theta.sin())))
                    .collect()
            } else {
                (0..360)
                    .step_by(HEADING_SPACING)
                    .map(|degrees| {
                        let t = (degrees as f64).to_radians();
                        [t.cos(), t.sin()]
                    })
                    .collect()
            };
            for direction in directions {
                let p = add(a, scale(direction, length));
                let offers = if self.domain.centre_legal(a, p) {
                    let tangent = self.edges.iter().any(|&[c, d]| {
                        segment_distance(a, c, d) <= self.band
                            && segment_distance(p, c, d) <= self.band
                    });
                    vec![(p, direction, tangent)]
                } else {
                    counts.boundary_hits += 1;
                    let slides = self.slide(a, p, heading.unwrap_or(direction), length, first);
                    counts.slide_candidates += slides.len();
                    if slides.is_empty() {
                        counts.boundary_no_tangent += 1;
                        *counts.offers.entry(Refusal::NoRemoval).or_default() += 1;
                    }
                    slides.into_iter().map(|(p, h)| (p, h, true)).collect()
                };
                for (b, next_heading, slide) in offers {
                    if sampled.iter().any(|&p| distance(p, b) <= EPS) {
                        continue;
                    }
                    sampled.push(b);
                    let hits = hits(&stock.remaining, a, b, radius);
                    let attempt = if hits > 0 || stock.section.removes_at_sampled_radius(a, b) {
                        self.check(stock, a, b, allow_finish && !first).and_then(
                            |(engagement, finishing)| {
                                if first && engagement > aim {
                                    return Err(Refusal::AboveAim);
                                }
                                Ok(Step {
                                    point: b,
                                    heading: next_heading,
                                    hits,
                                    engagement,
                                    finishing,
                                    slide,
                                })
                            },
                        )
                    } else {
                        Err(Refusal::NoRemoval)
                    };
                    let next_dist = || {
                        stock
                            .remaining
                            .iter()
                            .map(|&p| {
                                let d = sub(p, b);
                                dot(d, d)
                            })
                            .fold(f64::INFINITY, f64::min)
                    };
                    match attempt {
                        Ok(candidate) => {
                            let total = if first {
                                stock.section.removal_cells(a, b)
                            } else {
                                0
                            };
                            let d = next_dist();
                            let earlier = |new: &Step,
                                           total: usize,
                                           d: f64,
                                           old: &Step,
                                           old_total: usize,
                                           old_d: f64| {
                                if first {
                                    (
                                        std::cmp::Reverse(new.hits),
                                        std::cmp::Reverse(total),
                                        (aim - new.engagement).abs(),
                                        d,
                                    ) < (
                                        std::cmp::Reverse(old.hits),
                                        std::cmp::Reverse(old_total),
                                        (aim - old.engagement).abs(),
                                        old_d,
                                    )
                                } else {
                                    (
                                        new.finishing,
                                        (new.engagement - aim).abs(),
                                        std::cmp::Reverse(new.hits),
                                        d,
                                    ) < (
                                        old.finishing,
                                        (old.engagement - aim).abs(),
                                        std::cmp::Reverse(old.hits),
                                        old_d,
                                    )
                                }
                            };
                            if best.as_ref().is_none_or(|(old, n, old_d)| {
                                earlier(&candidate, total, d, old, *n, *old_d)
                            }) {
                                best = Some((candidate, total, d));
                            }
                        }
                        Err(reason) => {
                            *counts.offers.entry(reason).or_default() += 1;
                            let d = next_dist();
                            if d < failure.0 {
                                failure = (d, reason);
                            }
                        }
                    }
                }
            }
        }
        best.map(|(step, _, _)| step).ok_or(failure.1)
    }

    fn bite(
        &self,
        stock: &Stock,
        point: Point,
        first: Step,
        allow_finish: bool,
        counts: &mut Counts,
    ) -> Draft {
        let mut stock = stock.clone();
        let mut path = vec![at(point, self.level.depth, MoveKind::Cut)];
        let mut initial = Some(first);
        let mut heading = None;
        let mut finishing = Vec::new();
        let mut slides = Vec::new();
        let stop = loop {
            let a = path[path.len() - 1];
            let step = match initial.take() {
                Some(step) => step,
                None => match self.step(&stock, a.xy(), heading, allow_finish, counts) {
                    Ok(step) => step,
                    Err(reason) => break reason,
                },
            };
            let b = at(step.point, self.level.depth, MoveKind::Cut);
            if let Err(error) = stock.section.sweep(a.xy(), b.xy(), true, step.finishing) {
                break angular_refusal(error);
            }
            stock.committed.stamp(a, b);
            stock
                .remaining
                .retain(|&p| segment_distance(p, a.xy(), b.xy()) > self.level.tool_radius);
            if step.finishing {
                finishing.push(FinishStretch {
                    from: a.xy(),
                    to: b.xy(),
                    length_mm: distance(a.xy(), b.xy()),
                });
            }
            if step.slide {
                slides.push([a.xy(), b.xy()]);
            }
            path.push(b);
            heading = Some(step.heading);
        };
        Draft {
            stock,
            path,
            finishing,
            slides,
            stop,
        }
    }
}

struct Draft {
    stock: Stock,
    path: Vec<PathPoint>,
    finishing: Vec<FinishStretch>,
    slides: Vec<[Point; 2]>,
    stop: Refusal,
}

fn hits(cells: &[Point], a: Point, b: Point, radius: f64) -> usize {
    cells
        .iter()
        .filter(|&&c| {
            (0..2).all(|i| c[i] >= a[i].min(b[i]) - radius && c[i] <= a[i].max(b[i]) + radius)
                && segment_distance(c, a, b) <= radius
        })
        .count()
}

fn floor_cut(a: PathPoint, b: PathPoint, depth: f64) -> bool {
    b.kind.is_cut_pass()
        && (a.z_chart_depth - depth).abs() <= EPS
        && (b.z_chart_depth - depth).abs() <= EPS
        && distance(a.xy(), b.xy()) > EPS
}

fn stations(path: &[PathPoint], tag: &PassTag, cells: &[Point], level: &Level) -> Vec<Station> {
    if tag.first_chord == 0 || tag.last_chord >= path.len() {
        return Vec::new();
    }
    let reach = level.tool_radius + level.stepover;
    let mut result: Vec<_> = (tag.first_chord - 1..=tag.last_chord)
        .rev()
        .filter_map(|i| {
            let [a, b] = if i < tag.first_chord {
                [path[i], path[i + 1]]
            } else {
                [path[i - 1], path[i]]
            };
            floor_cut(a, b, level.depth).then_some(Station {
                index: i,
                point: path[i].xy(),
            })
        })
        .collect();
    let border = |p: Point| cells.iter().any(|&c| distance(p, c) <= reach);
    if !result.iter().any(|station| border(station.point)) {
        return Vec::new();
    }
    result.retain(|station| station.index == tag.last_chord || border(station.point));
    result
}

// The original chord itself proves its nominal swept capsule. At full flute
// height, the exact same endpoints in reverse cannot intersect new stock.
fn swept_retrace(stock: &ClearedColumns, a: PathPoint, b: PathPoint, depth: f64) -> bool {
    floor_cut(a, b, depth)
        && stock.station_on_full_sweep(a, b, a.xy(), depth)
        && stock.station_on_full_sweep(a, b, b.xy(), depth)
}

fn stamp_original(
    stock: &mut ClearedColumns,
    section: Option<&mut CutReplay>,
    path: &[PathPoint],
    i: usize,
    depth: f64,
) {
    let [a, b] = [path[i - 1], path[i]];
    if b.kind.is_cut_pass() || b.kind.is_entry() {
        stock.stamp(a, b);
    }
    if let Some(section) = section {
        if b.kind.is_cut_pass() {
            let _ = section.sweep(a.xy(), b.xy(), false, false);
        } else if b.kind.is_entry() {
            section.stamp_entry(a, b, depth);
        }
    }
    if b.kind.is_entry() && path.get(i + 1).is_some_and(|p| !p.kind.is_entry()) {
        let point = PathPoint {
            kind: MoveKind::Cut,
            ..b
        };
        stock.stamp(point, point);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Certificate {
    section: Option<Refusal>,
    scheduled: Option<Refusal>,
}
impl Certificate {
    fn evaluate(
        section: &CutReplay,
        stock: &ClearedColumns,
        a: PathPoint,
        b: PathPoint,
        finishing: bool,
    ) -> Self {
        Self {
            section: section
                .clone()
                .sweep(a.xy(), b.xy(), true, finishing)
                .err()
                .map(angular_refusal),
            scheduled: section
                .bite_load(stock, a.xy(), b.xy(), b.z_chart_depth, finishing)
                .err()
                .map(angular_refusal),
        }
    }
    fn failed_both(self) -> bool {
        self.section.is_some() && self.scheduled.is_some()
    }
}

#[derive(Serialize)]
struct Witness {
    level: usize,
    chord: usize,
    length_mm: f64,
    points: [Point; 2],
    baseline: Certificate,
    changed: Certificate,
}
#[derive(Default, Serialize)]
struct Audit {
    later_floor_chords: usize,
    compared: usize,
    lower_z_floor_chords: usize,
    new_section_count: usize,
    new_section_mm: f64,
    new_scheduled_count: usize,
    new_scheduled_mm: f64,
    new_combined_count: usize,
    new_combined_mm: f64,
    witnesses: Vec<Witness>,
}
impl Audit {
    fn record(
        &mut self,
        level: usize,
        chord: usize,
        a: PathPoint,
        b: PathPoint,
        baseline: Certificate,
        changed: Certificate,
    ) {
        self.compared += 1;
        let length_mm = distance(a.xy(), b.xy());
        let section = baseline.section.is_none() && changed.section.is_some();
        let scheduled = baseline.scheduled.is_none() && changed.scheduled.is_some();
        let combined = !baseline.failed_both() && changed.failed_both();
        if section {
            self.new_section_count += 1;
            self.new_section_mm += length_mm;
        }
        if scheduled {
            self.new_scheduled_count += 1;
            self.new_scheduled_mm += length_mm;
        }
        if combined {
            self.new_combined_count += 1;
            self.new_combined_mm += length_mm;
        }
        if section || scheduled || combined {
            self.witnesses.push(Witness {
                level,
                chord,
                length_mm,
                points: [a.xy(), b.xy()],
                baseline,
                changed,
            });
        }
    }
}

fn is_finishing(finish: &[FinishStretch], a: PathPoint, b: PathPoint) -> bool {
    finish.iter().any(|f| f.from == a.xy() && f.to == b.xy())
}

struct Replay {
    path: Vec<PathPoint>,
    tags: Vec<PassTag>,
    original_to_new: Vec<usize>,
    rows: Vec<StationReport>,
    bites: Vec<Bite>,
    counts: Counts,
    past: CutChords,
    cut_mm: f64,
    bite_retrace_mm: f64,
    station_retrace_mm: f64,
    station_return_mm: f64,
    finishing_mm: f64,
    finish: Vec<FinishStretch>,
    pass_count: usize,
    original_stations: usize,
    chain_stations: usize,
    sweeps: usize,
    dry_sweeps: usize,
}

struct Node {
    point: Point,
    parent: Option<usize>,
    edge_mm: f64,
    original_index: Option<usize>,
}
#[derive(Default)]
struct SweptTree {
    nodes: Vec<Node>,
}
impl SweptTree {
    fn add(&mut self, point: Point, parent: Option<usize>, original_index: Option<usize>) -> usize {
        let id = self.nodes.len();
        let edge_mm = parent.map_or(0.0, |p| distance(point, self.nodes[p].point));
        self.nodes.push(Node {
            point,
            parent,
            edge_mm,
            original_index,
        });
        id
    }

    fn distances_from(&self, source: usize) -> Vec<f64> {
        let mut dist = vec![f64::INFINITY; self.nodes.len()];
        let mut node = source;
        dist[node] = 0.0;
        while let Some(parent) = self.nodes[node].parent {
            dist[parent] = dist[node] + self.nodes[node].edge_mm;
            node = parent;
        }
        for (index, node) in self.nodes.iter().enumerate() {
            if let Some(parent) = node.parent {
                dist[index] = dist[index].min(dist[parent] + node.edge_mm);
            }
        }
        dist
    }

    fn route(&self, mut from: usize, mut to: usize) -> Vec<usize> {
        let mut backwards = Vec::new();
        let mut forwards = Vec::new();
        // Each parent predates its children, so walking the newer station
        // first gives the unique path to their shared ancestor.
        while from != to {
            if from > to {
                from = self.nodes[from].parent.unwrap_or(from);
                backwards.push(from);
            } else {
                forwards.push(to);
                to = self.nodes[to].parent.unwrap_or(to);
            }
        }
        backwards.extend(forwards.into_iter().rev());
        backwards
    }
}

impl Replay {
    fn move_on_sweeps(&mut self, tree: &SweptTree, from: usize, to: usize, depth: f64) -> f64 {
        let mut point = tree.nodes[from].point;
        let mut length = 0.0;
        for index in tree.route(from, to) {
            let next = tree.nodes[index].point;
            length += distance(point, next);
            if distance(point, next) > EPS {
                self.path.push(at(next, depth, MoveKind::Link));
            }
            point = next;
        }
        length
    }

    fn pass(
        &mut self,
        stock: &mut Stock,
        search: &Search<'_>,
        original: &Archived,
        tag: &PassTag,
        stations: Vec<Station>,
        base_cut: f64,
    ) {
        if stations.is_empty() || stock.remaining.is_empty() {
            return;
        }
        self.pass_count += 1;
        self.original_stations += stations.len();
        let path = &original.after_path;
        let depth = search.level.depth;
        let mut tree = SweptTree::default();
        let origin = tree.add(path[tag.last_chord].xy(), None, Some(tag.last_chord));
        // The tree belongs to this commit. Never cross a different pass or link.
        let mut parent = origin;
        for i in (tag.first_chord..=tag.last_chord).rev() {
            if !swept_retrace(&stock.committed, path[i - 1], path[i], depth) {
                break;
            }
            parent = tree.add(path[i - 1].xy(), Some(parent), Some(i - 1));
        }
        let mut eligible = Vec::new();
        for st in stations {
            if let Some(node) = tree
                .nodes
                .iter()
                .position(|n| n.original_index == Some(st.index))
            {
                eligible.push(node);
            } else {
                self.rows.push(StationReport {
                    index: Some(st.index),
                    point: st.point,
                    pass_end: tag.last_chord,
                    sweep: 0,
                    chain_station: false,
                    refusal: Some(Refusal::ExactRetrace),
                });
            }
        }
        let mut current = origin;
        let mut sweep = 0;
        while !stock.remaining.is_empty() {
            sweep += 1;
            self.sweeps += 1;
            let before = self.bites.len();
            let mut pending = eligible.clone();
            let reorder = |pending: &mut Vec<usize>, tree: &SweptTree, current: usize| {
                let dist = tree.distances_from(current);
                pending.sort_unstable_by(|&a, &b| dist[b].total_cmp(&dist[a]).then(b.cmp(&a)));
            };
            reorder(&mut pending, &tree, current);
            while let Some(station) = pending.pop() {
                if stock.remaining.is_empty() {
                    break;
                }
                let point = tree.nodes[station].point;
                let index = tree.nodes[station].original_index;
                let old_current = current;
                let mut added = Vec::new();
                let mut run = || -> Result<(), Refusal> {
                    let first = search.step(stock, point, None, false, &mut self.counts)?;
                    let mut draft = search.bite(stock, point, first, false, &mut self.counts);
                    let mut removed = stock.remaining.len() - draft.stock.remaining.len();
                    if removed < MIN_REMOVAL_CELLS && matches!(draft.stop, Refusal::Load) {
                        let alternative = search.bite(stock, point, first, true, &mut self.counts);
                        if alternative.stock.remaining.len() < draft.stock.remaining.len() {
                            draft = alternative;
                            removed = stock.remaining.len() - draft.stock.remaining.len();
                        }
                    }
                    if removed < MIN_REMOVAL_CELLS {
                        return Err(if removed == 0 {
                            draft.stop
                        } else {
                            Refusal::TerminationMinimum
                        });
                    }
                    let length_mm = draft
                        .path
                        .windows(2)
                        .map(|w| distance(w[0].xy(), w[1].xy()))
                        .sum::<f64>();
                    let finishing_mm = draft.finishing.iter().map(|f| f.length_mm).sum::<f64>();
                    if finishing_mm > 0.0
                        && original.finish_stretch_mm + self.finishing_mm + finishing_mm
                            >= 0.01 * (base_cut + self.cut_mm + length_mm)
                    {
                        return Err(Refusal::AllowanceBudget);
                    }
                    if !draft
                        .path
                        .windows(2)
                        .all(|w| swept_retrace(&draft.stock.committed, w[0], w[1], depth))
                    {
                        return Err(Refusal::ExactRetrace);
                    }
                    let access = self.move_on_sweeps(&tree, current, station, depth);
                    self.station_retrace_mm += access;
                    current = station;
                    let first_chord = self.path.len();
                    let mut parent = station;
                    for pair in draft.path.windows(2) {
                        let [a, b] = [pair[0].xy(), pair[1].xy()];
                        if self.past.crosses(a, b, search.level.stepover) {
                            self.counts.committed_crossing_chords += 1;
                            self.counts.committed_crossing_mm += distance(a, b);
                        }
                        self.past.insert(a, b, search.level.stepover);
                        parent = tree.add(b, Some(parent), None);
                        added.push(parent);
                    }
                    self.path.extend(draft.path.iter().skip(1).copied());
                    let last_chord = self.path.len() - 1;
                    self.tags.push(PassTag {
                        first_chord,
                        last_chord,
                        family: tag.family,
                    });
                    self.bite_retrace_mm += self.move_on_sweeps(&tree, parent, station, depth);
                    self.cut_mm += length_mm;
                    self.finishing_mm += finishing_mm;
                    self.finish.extend(draft.finishing);
                    self.counts.accepted_slide_chords += draft.slides.len();
                    self.counts.accepted_slide_mm += draft
                        .slides
                        .iter()
                        .map(|[a, b]| distance(*a, *b))
                        .sum::<f64>();
                    self.counts.accepted_slide_bites += usize::from(!draft.slides.is_empty());
                    *self.counts.accepted_stops.entry(draft.stop).or_default() += 1;
                    let delta = sub(first.point, point);
                    self.bites.push(Bite {
                        station: point,
                        station_index: index,
                        swept_access_mm: access,
                        first_heading_deg: delta[1].atan2(delta[0]).to_degrees(),
                        first_peak_deg: first.engagement,
                        pass_end: tag.last_chord,
                        points: draft.path.iter().map(|p| p.xy()).collect(),
                        length_mm,
                        removed_cells: removed,
                        finishing_mm,
                        first_chord,
                        last_chord,
                        stop: draft.stop,
                        slide_edges: draft.slides,
                    });
                    *stock = draft.stock;
                    Ok(())
                };
                let refusal = run().err();
                self.rows.push(StationReport {
                    index,
                    point,
                    pass_end: tag.last_chord,
                    sweep,
                    chain_station: index.is_none(),
                    refusal,
                });
                if !added.is_empty() || current != old_current {
                    self.chain_stations += added.len();
                    eligible.extend(&added);
                    pending.extend(added);
                    reorder(&mut pending, &tree, current);
                }
            }
            if self.bites.len() == before {
                self.dry_sweeps += 1;
                break;
            }
        }
        // The next original move still starts at the unchanged pass-end pose.
        self.station_return_mm += self.move_on_sweeps(&tree, current, origin, depth);
    }
}

#[derive(Serialize)]
struct ResultData {
    pitch_mm: f64,
    aim_deg: f64,
    centre_band_mm: f64,
    target_cells: usize,
    bordering_passes: usize,
    original_stations: usize,
    chain_stations: usize,
    sweeps: usize,
    dry_sweeps: usize,
    cut_feed_mm_min: f64,
    stations: Vec<StationReport>,
    counts: Counts,
    bites: Vec<Bite>,
    remaining_cells_mm: Vec<Point>,
    cut_mm: f64,
    bite_retrace_mm: f64,
    station_retrace_mm: f64,
    station_return_mm: f64,
    retrace_mm: f64,
    finishing_mm: f64,
    base_cut_mm: f64,
    base_finishing_mm: f64,
    later_chords: Audit,
    elapsed_s: f64,
}

pub(crate) fn run(input: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    let input: Input = crate::read_json(input)?;
    let Model { planner_model } = crate::read_json(&input.posted_model)?;
    let level: Level = crate::read_json(
        &input
            .commit_directory
            .join(format!("section-{}.json", input.level)),
    )?;
    let files = crate::level_files(&input.frozen_directory)?;
    let mut stock =
        ClearedColumns::new(&level, planner_model).ok_or("chronological stock raster size")?;
    for (index, _) in files.iter().filter(|(i, _)| *i < input.level) {
        let prior: Archived =
            crate::read_json(&crate::after_file(&input.baseline_directory, *index))?;
        for i in 1..prior.after_path.len() {
            stamp_original(&mut stock, None, &prior.after_path, i, level.depth);
        }
    }
    let original: Archived =
        crate::read_json(&crate::after_file(&input.commit_directory, input.level))?;
    let path = &original.after_path;
    let first = *path.first().ok_or("original path is empty")?;
    let base_cut = path
        .windows(2)
        .filter(|w| floor_cut(w[0], w[1], level.depth))
        .map(|w| distance(w[0].xy(), w[1].xy()))
        .sum::<f64>();
    let search = Search::new(&level);
    let mut baseline_stock = stock.clone();
    let mut baseline_section = CutReplay::new(&level)?;
    let target_cells = input.cells_mm.len();
    let mut stock = Stock {
        committed: stock,
        section: baseline_section.clone(),
        remaining: input.cells_mm.clone(),
    };
    let mut replay = Replay {
        path: vec![first],
        tags: Vec::new(),
        original_to_new: vec![0],
        rows: Vec::new(),
        bites: Vec::new(),
        counts: Counts::default(),
        past: CutChords::default(),
        cut_mm: 0.0,
        bite_retrace_mm: 0.0,
        station_retrace_mm: 0.0,
        station_return_mm: 0.0,
        finishing_mm: 0.0,
        finish: original.finish_stretches.clone(),
        pass_count: 0,
        original_stations: 0,
        chain_stations: 0,
        sweeps: 0,
        dry_sweeps: 0,
    };
    let mut ends = BTreeMap::new();
    for tag in &original.pass_tags {
        if ends
            .insert(
                tag.last_chord,
                (tag, stations(path, tag, &input.cells_mm, &level)),
            )
            .is_some()
        {
            return Err("duplicate pass end in commit trace".into());
        }
    }
    let mut audit = Audit::default();
    for i in 1..path.len() {
        let [a, b] = [path[i - 1], path[i]];
        if floor_cut(a, b, level.depth) && !replay.bites.is_empty() {
            audit.later_floor_chords += 1;
            let finishing = is_finishing(&original.finish_stretches, a, b);
            let baseline =
                Certificate::evaluate(&baseline_section, &baseline_stock, a, b, finishing);
            let changed = Certificate::evaluate(&stock.section, &stock.committed, a, b, finishing);
            audit.record(input.level, i, a, b, baseline, changed);
        }
        stamp_original(
            &mut baseline_stock,
            Some(&mut baseline_section),
            path,
            i,
            level.depth,
        );
        stamp_original(
            &mut stock.committed,
            Some(&mut stock.section),
            path,
            i,
            level.depth,
        );
        if floor_cut(a, b, level.depth) {
            replay.past.insert(a.xy(), b.xy(), level.stepover);
        }
        replay.original_to_new.push(replay.path.len());
        replay.path.push(b);
        if let Some((tag, stations)) = ends.remove(&i) {
            replay.tags.push(PassTag {
                first_chord: replay.original_to_new[tag.first_chord],
                last_chord: replay.original_to_new[tag.last_chord],
                family: tag.family,
            });
            replay.pass(&mut stock, &search, &original, tag, stations, base_cut);
        }
    }
    // An earlier bite cannot affect a lower floor's section material or its
    // scheduled-stock probe below the bite's removed axial interval.
    for (index, file) in files
        .iter()
        .filter(|(i, _)| *i > input.level && !replay.bites.is_empty())
    {
        let later_level = crate::read_level(*index, file)?.level;
        let later: Archived =
            crate::read_json(&crate::after_file(&input.baseline_directory, *index))?;
        if later_level.depth + 0.0001 >= level.depth {
            let mut section = CutReplay::new(&later_level)?;
            for i in 1..later.after_path.len() {
                let [a, b] = [later.after_path[i - 1], later.after_path[i]];
                if floor_cut(a, b, later_level.depth) {
                    audit.later_floor_chords += 1;
                    let finish = is_finishing(&later.finish_stretches, a, b);
                    let baseline = Certificate::evaluate(&section, &baseline_stock, a, b, finish);
                    let changed = Certificate::evaluate(&section, &stock.committed, a, b, finish);
                    audit.record(*index, i, a, b, baseline, changed);
                }
                stamp_original(
                    &mut baseline_stock,
                    None,
                    &later.after_path,
                    i,
                    later_level.depth,
                );
                stamp_original(
                    &mut stock.committed,
                    Some(&mut section),
                    &later.after_path,
                    i,
                    later_level.depth,
                );
            }
        } else {
            let count = later
                .after_path
                .windows(2)
                .filter(|w| floor_cut(w[0], w[1], later_level.depth))
                .count();
            audit.later_floor_chords += count;
            audit.lower_z_floor_chords += count;
            for i in 1..later.after_path.len() {
                stamp_original(
                    &mut baseline_stock,
                    None,
                    &later.after_path,
                    i,
                    later_level.depth,
                );
                stamp_original(
                    &mut stock.committed,
                    None,
                    &later.after_path,
                    i,
                    later_level.depth,
                );
            }
        }
    }

    let led =
        |first: usize, last: usize| (replay.original_to_new[first], replay.original_to_new[last]);
    let leads: Vec<_> = original
        .lead_tags
        .iter()
        .map(|l| {
            let (first_chord, last_chord) = led(l.first_chord, l.last_chord);
            LeadTag {
                first_chord,
                last_chord,
            }
        })
        .collect();
    let exceptions: Vec<_> = original
        .path_exceptions
        .iter()
        .cloned()
        .map(|mut e| {
            (e.first_chord, e.last_chord) = led(e.first_chord, e.last_chord);
            e
        })
        .collect();
    std::fs::create_dir_all(output)?;
    let (baseline_evaluation, baseline_verification) = evaluate_tagged_after(
        &level,
        path,
        &original.finish_stretches,
        original.finish_stretch_mm,
        &original.pass_tags,
        &original.lead_tags,
        &original.path_exceptions,
    )?;
    eprintln!("BITE_MODIFIED_TRACE");
    let (evaluation, verification) = evaluate_tagged_after(
        &level,
        &replay.path,
        &replay.finish,
        original.finish_stretch_mm + replay.finishing_mm,
        &replay.tags,
        &leads,
        &exceptions,
    )?;
    crate::write_json(
        &output.join("baseline-orderliness.json"),
        &baseline_evaluation.orderliness,
    )?;
    crate::write_json(&output.join("orderliness.json"), &evaluation.orderliness)?;
    crate::write_json(
        &output.join("baseline-verification.json"),
        &baseline_verification,
    )?;
    crate::write_json(&output.join("verification.json"), &verification)?;
    crate::write_json(&output.join("path.json"), &replay.path)?;
    let result = ResultData {
        pitch_mm: input.pitch_mm,
        aim_deg: level.max_engagement_rad.to_degrees(),
        centre_band_mm: search.band,
        target_cells,
        bordering_passes: replay.pass_count,
        original_stations: replay.original_stations,
        chain_stations: replay.chain_stations,
        sweeps: replay.sweeps,
        dry_sweeps: replay.dry_sweeps,
        cut_feed_mm_min: planner_model.cut_feed_mm_min,
        stations: replay.rows,
        counts: replay.counts,
        bites: replay.bites,
        remaining_cells_mm: stock.remaining,
        cut_mm: replay.cut_mm,
        bite_retrace_mm: replay.bite_retrace_mm,
        station_retrace_mm: replay.station_retrace_mm,
        station_return_mm: replay.station_return_mm,
        retrace_mm: replay.bite_retrace_mm + replay.station_retrace_mm + replay.station_return_mm,
        finishing_mm: replay.finishing_mm,
        base_cut_mm: base_cut,
        base_finishing_mm: original.finish_stretch_mm,
        later_chords: audit,
        elapsed_s: started.elapsed().as_secs_f64(),
    };
    crate::write_json(&output.join("result.json"), &result)?;
    Ok(())
}
