//! Finish a refused front from cuts that already border its remaining stock.

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use crate::section::{MoveKind, PassFamily, PassTag, PathPoint, Point};

use super::super::{
    EPS, Finish, Planner,
    geometry::{distance, dot, sub, unit},
};
use super::{
    Stats,
    bite_mask::Mask,
    bite_routes::Tree,
    bite_shape::Shape,
    bite_step::{HeadingPrior, Offer, Refusal, Request, Search},
};

pub(super) use super::bite_step::Stock;

const MIN_STROKE_LENGTH_IN_RADII: f64 = 0.5;
const MIN_STROKE_AREA_IN_SQUARE_RADII: f64 = 1.0 / 20.0;
const MIN_PATCH_AREA_IN_SQUARE_RADII: f64 = 1.0 / 4.0;
const STROKE_AIM_FRACTION: f64 = 2.0 / 3.0;
// Budgets count geometry offers, including unloaded or illegal ones.
// Fine cells are in R/64 units, so a scaled patch gets the same allotment.
const HEADING_PROBES_PER_CELL: usize = 64;
const HEADING_PROBES_PER_PATCH: usize = 1 << 19;
const HEADING_PROBES_PER_COMMIT: usize = 1 << 16;
const COMPLETE_START_SWEEP: usize = 2 * (360 / 5);

#[derive(Clone)]
struct Target {
    mask: Mask,
    probes_left: usize,
    scout_borders_left: usize,
    seed: Point,
    family: Option<Family>,
}

impl Target {
    fn visit(&mut self) -> usize {
        if self.probes_left < COMPLETE_START_SWEEP {
            self.probes_left = 0;
            return 0;
        }
        // Reserve the other shares for later bordering commits, even when
        // this one could consume an entire patch budget without finding a cut.
        let share = self.probes_left.div_ceil(self.scout_borders_left.max(1));
        self.scout_borders_left = self.scout_borders_left.saturating_sub(1);
        share
            .clamp(COMPLETE_START_SWEEP, HEADING_PROBES_PER_COMMIT)
            .min(self.probes_left)
    }
}

#[derive(Clone, Default)]
pub(in crate::plan) struct Context {
    targets: Vec<Target>,
    sweeps: Vec<Vec<Point>>,
}

impl Context {
    pub(super) fn take_sweeps(&mut self) -> Vec<Vec<Point>> {
        std::mem::take(&mut self.sweeps)
    }
}

#[derive(Clone, serde::Serialize)]
pub(in crate::plan) struct Receipt {
    pub(in crate::plan) source_chord: usize,
    pub(in crate::plan) landing_chord: usize,
    stroke_count: usize,
    chained_starts: usize,
    removed_cells: usize,
    cut_length: f64,
    fed_travel_length: f64,
    allowance_length: f64,
    slide_chords: usize,
    patch_seed_mm: Point,
    remainder_mm2: f64,
    strokes: Vec<StrokeReceipt>,
    station_attempts: usize,
    station_cache_hits: usize,
    chord_checks: usize,
    heading_probes: usize,
    chord_cache_hits: usize,
    plan_ms: f64,
    refusals: Vec<(&'static str, usize)>,
}

#[derive(Clone, serde::Serialize)]
struct StrokeReceipt {
    source_chord: usize,
    length_mm: f64,
    removed_mm2: f64,
    limit: &'static str,
    peak_deg: f64,
}

pub(in crate::plan) fn enabled() -> bool {
    std::env::var_os("S5_BITES").is_some_and(|flag| flag == "1")
}

pub(super) fn plan(planner: &mut Planner<'_>) -> Stats {
    // The stock at a commit cannot identify a failed front that will be
    // reached after it. Discover those gaps with the ordinary planning pass,
    // then start again from the same stock and certify every inserted cut at
    // its bordering commit. The scout never contributes emitted motion.
    let mut scout = planner.clone();
    let fallback = scout.clear_wavefront_once();
    let (targets, small_patches) = targets(&scout);
    scout.stops.extend(small_patches.iter().cloned());
    if targets.is_empty()
        || planner
            .closed_arrivals
            .as_mut()
            .and_then(|replay| replay.begin_bite_trial())
            .is_none()
    {
        *planner = scout;
        return fallback;
    }
    planner.stops.extend(small_patches);
    planner.bites.targets = targets;
    let stats = planner.clear_wavefront_once();
    if planner.bite_receipts.is_empty() {
        retain_bite_stops(&mut scout, planner);
        *planner = scout;
        return fallback;
    }
    let verify = |p: &Planner<'_>| {
        p.closed_arrivals
            .as_ref()
            .and_then(|r| r.bite_verification(p))
    };
    let after = verify(planner);
    let improved = verify(&scout).zip(after).is_some_and(|(before, after)| {
        let geometry = after.illegal_centre_chords <= before.illegal_centre_chords
            && after.protected_overlap_chords <= before.protected_overlap_chords;
        let acceptable = geometry
            && after.non_climb_mm <= before.non_climb_mm
            && after.over_normal_unrecorded_mm <= before.over_normal_unrecorded_mm
            && after.over_finishing_limit_mm <= before.over_finishing_limit_mm
            && after.unmatched_finish_stretches <= before.unmatched_finish_stretches
            && (after.finish_budget_ok || !before.finish_budget_ok);
        if !acceptable && std::env::var_os("S5_TRACE_BITES").is_some() {
            eprintln!(
                "s5 bite independent veto: wrong {:.12} → {:.12}, over {:.12} → {:.12}, above allowance {:.12} → {:.12}",
                before.non_climb_mm, after.non_climb_mm,
                before.over_normal_unrecorded_mm, after.over_normal_unrecorded_mm,
                before.over_finishing_limit_mm, after.over_finishing_limit_mm
            );
        }
        acceptable
    });
    if !improved {
        retain_bite_stops(&mut scout, planner);
        scout.fallbacks.push(super::super::Notice {
            kind: "bite_independent_veto",
            location: scout.wavefront_pose().unwrap_or(scout.field.origin),
            reason: "independent replay rejected a bite schedule",
        });
        *planner = scout;
        return fallback;
    }
    stats
}

fn retain_bite_stops(scout: &mut Planner<'_>, trial: &Planner<'_>) {
    scout.stops.extend(
        trial
            .stops
            .iter()
            .filter(|stop| stop.reason.starts_with("bite "))
            .cloned(),
    );
}

fn targets(scout: &Planner<'_>) -> (Vec<Target>, Vec<super::Block>) {
    let radius = scout.radius;
    let reach = radius + scout.field.pitch;
    let bucket = |[x, y]: Point| [(x / reach).floor() as i64, (y / reach).floor() as i64];
    let mut failed = HashMap::<[i64; 2], Vec<Point>>::new();
    for stop in &scout.stops {
        if stop.reason.contains("approach")
            || stop.reason.contains("engagement")
            || stop.reason.contains("climb")
            || stop.reason.contains("full lap")
            || stop.reason.contains("certified pocket front")
        {
            failed.entry(bucket(stop.at)).or_default().push(stop.at);
        }
    }
    if failed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let near_failure = |p: Point| {
        let [x, y] = bucket(p);
        (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                failed.get(&[x + i, y + j]).is_some_and(|points| {
                    points.iter().any(|&q| {
                        let d = sub(p, q);
                        dot(d, d) <= reach * reach
                    })
                })
            })
        })
    };
    let material = &scout.material;
    let live: Vec<_> = material.residue_cells().collect();
    let mut unvisited: HashSet<_> = live.iter().copied().collect();
    let mut targets = Vec::new();
    let mut small = Vec::new();
    for cell in live {
        if !unvisited.remove(&cell) {
            continue;
        }
        let mut stack = vec![cell];
        let mut group = Vec::new();
        let mut eligible = false;
        while let Some(cell) = stack.pop() {
            let p = material.cell_point(cell);
            eligible |= near_failure(p);
            group.push(p);
            stack.extend(
                material
                    .cell_neighbors(cell)
                    .into_iter()
                    .flatten()
                    .filter(|i| unvisited.remove(i)),
            );
        }
        if eligible {
            if group.len() as f64 * material.pitch.powi(2)
                < MIN_PATCH_AREA_IN_SQUARE_RADII * radius.powi(2)
            {
                let count = group.len() as f64;
                let at = group
                    .into_iter()
                    .fold([0.0; 2], |[x, y], p| [x + p[0] / count, y + p[1] / count]);
                small.push(super::Block {
                    at,
                    reason: "bite patch below the R²/4 area floor",
                });
                continue;
            }
            let probes_left = group
                .len()
                .saturating_mul(HEADING_PROBES_PER_CELL)
                .min(HEADING_PROBES_PER_PATCH);
            let mask = Mask::new(group, radius, material.pitch);
            let border_reach = radius + scout.step;
            let scout_borders_left = scout
                .pass_tags
                .iter()
                .filter(|tag| {
                    scout
                        .path
                        .get(tag.first_chord.saturating_sub(1)..=tag.last_chord)
                        .is_some_and(|path| {
                            path.iter().any(|&pose| {
                                same_floor(pose, scout) && mask.border(pose.xy(), border_reach)
                            })
                        })
                })
                .count();
            targets.push(Target {
                seed: mask.centroid(),
                mask,
                probes_left,
                scout_borders_left,
                family: None,
            });
        }
    }
    targets.sort_by(|a, b| {
        let [x, y] = a.mask.centroid();
        let [u, v] = b.mask.centroid();
        b.mask
            .len()
            .cmp(&a.mask.len())
            .then(x.total_cmp(&u))
            .then(y.total_cmp(&v))
    });
    (targets, small)
}

#[derive(Clone, Copy)]
struct Family {
    heading: Point,
    lane: f64,
}

impl Family {
    fn normal(self) -> Point {
        [self.heading[1], -self.heading[0]]
    }

    fn permits(self, start: Point, heading: Point, spacing: f64) -> bool {
        dot(heading, self.heading) > 0.0 && dot(start, self.normal()) >= self.lane - spacing
    }

    fn followed_by(prior: Option<Self>, start: Point, heading: Point) -> Self {
        let mut family = prior.unwrap_or(Self {
            heading,
            lane: f64::NEG_INFINITY,
        });
        family.lane = family.lane.max(dot(start, family.normal()));
        family
    }
}

#[derive(Clone)]
struct Cut {
    from: Point,
    offer: Offer,
}

#[derive(Clone)]
struct Stroke {
    access: Vec<Point>,
    cuts: Vec<Cut>,
    chained: bool,
    removed_mm2: f64,
    stop: Refusal,
}

impl Stroke {
    fn start(&self) -> Point {
        self.cuts[0].from
    }
    fn length(&self) -> f64 {
        self.cuts
            .iter()
            .map(|c| distance(c.from, c.offer.point))
            .sum()
    }
}

struct Draft {
    stock: Stock,
    mask: Mask,
    stroke: Stroke,
    stop: Refusal,
}

fn extend(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    start: Point,
    first: Offer,
    chained: bool,
    aim: f64,
) -> Draft {
    let mut stock = stock.clone();
    let mut left = mask.clone();
    let mut cuts = Vec::new();
    let mut from = start;
    let mut offer = first;
    let stop = loop {
        if !stock.full_height(from, offer.point) {
            break Refusal::Centre;
        }
        left.remove(&left.cells(from, offer.point));
        stock.stamp(from, offer.point);
        cuts.push(Cut { from, offer });
        from = offer.point;
        if left.len() == 0 {
            break Refusal::NoRemoval;
        }
        let request = Request {
            pose: from,
            prior: HeadingPrior::Directed(offer.heading),
            aim: shape
                .aim_degrees(&left, from, offer.heading)
                .min(aim * 1.10),
            start_ceiling: aim,
            allow_finish: false,
            target: Some(&left),
        };
        match search.certified_step(&stock, request) {
            Ok(next) => offer = next,
            Err(reason) => break reason,
        }
    };
    Draft {
        stock,
        stroke: Stroke {
            access: Vec::new(),
            cuts,
            chained,
            removed_mm2: mask.area() - left.area(),
            stop,
        },
        mask: left,
        stop,
    }
}

#[derive(Default)]
struct Reach {
    short: HashSet<[u64; 2]>,
    full: HashSet<[u64; 2]>,
}

impl Reach {
    fn record(&mut self, mask: &Mask, draft: &Draft, full: bool) {
        let set = if full {
            &mut self.full
        } else {
            &mut self.short
        };
        set.extend(
            mask.removed_points(&draft.mask)
                .map(|point| point.map(f64::to_bits)),
        );
    }

    fn emit(&self, level: usize, stock: &Stock) {
        for (kind, points) in [("short", &self.short), ("full", &self.full)] {
            let mut points: Vec<_> = points
                .iter()
                .map(|p| stock.world(p.map(f64::from_bits)))
                .collect();
            points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            if !points.is_empty() {
                eprintln!(
                    "s5 bite probe {}",
                    serde_json::json!({"level":level, "kind":kind, "cells_world_mm":points})
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Station {
    pose: Point,
    basis: Point,
    access: f64,
    chained: bool,
}

fn draft(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    station: Station,
    family: Option<Family>,
    reach: &mut Option<Reach>,
    radius: f64,
    aim: f64,
) -> Result<(f64, Draft), Refusal> {
    let request = Request {
        pose: station.pose,
        prior: HeadingPrior::Free(station.basis),
        aim,
        start_ceiling: aim * 1.10,
        allow_finish: false,
        target: Some(mask),
    };
    let offers = search.shortlist(stock, request, usize::MAX)?;
    let mut best = None;
    let mut failure = Refusal::NoRemoval;
    for first in offers {
        if family.is_some_and(|family| !family.permits(station.pose, first.heading, radius / 16.0))
        {
            failure = Refusal::Family;
            continue;
        }
        let trial = extend(
            search,
            stock,
            mask,
            shape,
            station.pose,
            first,
            station.chained,
            aim,
        );
        if trial.stop == Refusal::WorkLimit {
            failure = Refusal::WorkLimit;
            break;
        }
        let length = trial.stroke.length();
        let enough_length = length >= MIN_STROKE_LENGTH_IN_RADII * radius;
        let enough_area =
            trial.stroke.removed_mm2 >= MIN_STROKE_AREA_IN_SQUARE_RADII * radius.powi(2);
        if !enough_length || !enough_area {
            if let Some(reach) = reach
                && !shape.leaves_strip(mask, &trial.mask)
            {
                reach.record(mask, &trial, false);
            }
            failure = if trial.stroke.removed_mm2 <= 0.0 {
                trial.stop
            } else if !enough_length {
                Refusal::ShortStroke
            } else {
                Refusal::Minimum
            };
            continue;
        }
        let score = trial.stroke.removed_mm2 / (station.access + 2.0 * length);
        if reach.is_none()
            && best
                .as_ref()
                .is_some_and(|(score_best, _)| score <= *score_best)
        {
            continue;
        }
        if shape.leaves_strip(mask, &trial.mask) {
            failure = Refusal::Sliver;
            continue;
        }
        if let Some(reach) = reach {
            reach.record(mask, &trial, true);
        }
        if best
            .as_ref()
            .is_none_or(|(score_best, _)| score > *score_best)
        {
            best = Some((score, trial));
        }
    }
    best.ok_or(failure)
}

struct Sweep {
    strokes: Vec<Stroke>,
    return_path: Vec<Point>,
    stock: Stock,
    mask: Mask,
    family: Option<Family>,
    attempts: usize,
    station_hits: usize,
    refusals: [usize; Refusal::ALL.len()],
}

impl Sweep {
    fn reject(&mut self, reason: Refusal) {
        if let Some(index) = Refusal::ALL.iter().position(|&r| r == reason) {
            self.refusals[index] += 1;
        }
    }
}

fn sweep(
    search: &mut Search<'_>,
    planner: &Planner<'_>,
    stock: Stock,
    mask: Mask,
    shape: &Shape,
    border: &[Point],
    family: Option<Family>,
    aim: f64,
) -> Sweep {
    let end = border[border.len() - 1];
    let tangent = unit(sub(end, border[border.len() - 2]));
    let mut tree = Tree::new(end, tangent);
    let mut eligible = vec![0];
    let mut parent = 0;
    let border_reach = planner.radius + planner.step;
    for edge in border.windows(2).rev() {
        let [a, b] = [edge[0], edge[1]];
        if !stock.full_height(a, b) || stock.legal_world(a, b).is_err() {
            break;
        }
        parent = tree.push(parent, a, unit(sub(b, a)));
        if mask.border(a, border_reach) {
            eligible.push(parent);
        }
    }
    let original_nodes = tree.len();
    let mut result = Sweep {
        strokes: Vec::new(),
        return_path: Vec::new(),
        stock,
        mask,
        family,
        attempts: 0,
        station_hits: 0,
        refusals: [0; Refusal::ALL.len()],
    };
    let mut current = 0;
    let mut rejected = HashSet::new();
    let mut reach = std::env::var_os("S5_TRACE_BITE_REACH")
        .is_some()
        .then(Reach::default);
    let min_area = MIN_STROKE_AREA_IN_SQUARE_RADII * planner.radius.powi(2);
    while result.mask.area() >= min_area && search.probes < search.limit {
        let distances = tree.distances(current);
        eligible.sort_by(|&a, &b| {
            shape
                .stage(tree.point(a))
                .cmp(&shape.stage(tree.point(b)))
                .then_with(|| distances[a].total_cmp(&distances[b]))
                .then(a.cmp(&b))
        });
        let fingerprint = result.stock.fingerprint(&result.mask);
        let mut best = None;
        for &station in &eligible {
            let key = (station, fingerprint);
            if rejected.contains(&key) {
                result.station_hits += 1;
                continue;
            }
            result.attempts += 1;
            let at = Station {
                pose: tree.point(station),
                basis: tree.tangent(station),
                access: distances[station],
                chained: station >= original_nodes,
            };
            let offer = draft(
                search,
                &result.stock,
                &result.mask,
                shape,
                at,
                result.family,
                &mut reach,
                planner.radius,
                aim,
            );
            match offer {
                Ok((score, trial)) => {
                    if best.as_ref().is_none_or(|(prior, _, _)| score > *prior) {
                        best = Some((score, station, trial));
                    }
                }
                Err(reason) => {
                    result.reject(reason);
                    if reason == Refusal::WorkLimit {
                        break;
                    }
                    rejected.insert(key);
                }
            }
        }
        let Some((_, station, mut next)) = best else {
            break;
        };
        next.stroke.access = tree.route(current, station);
        current = station;
        let first = &next.stroke.cuts[0];
        result.family = Some(Family::followed_by(
            result.family,
            first.from,
            first.offer.heading,
        ));
        let mut tail = station;
        for cut in &next.stroke.cuts {
            tail = tree.push(tail, cut.offer.point, cut.offer.heading);
            eligible.push(tail);
        }
        result.stock = next.stock;
        result.mask = next.mask;
        result.strokes.push(next.stroke);
    }
    result.return_path = tree.route(current, 0);
    if let Some(reach) = reach {
        reach.emit(planner.level.level, &result.stock);
    }
    result
}

fn same_floor(point: PathPoint, planner: &Planner<'_>) -> bool {
    (point.z_chart_depth - planner.level.depth).abs() <= EPS
}

pub(in crate::plan) fn at_commit(planner: &mut Planner<'_>, first: usize) {
    if planner.bites.targets.is_empty() {
        return;
    }
    let Some(tag) = planner
        .pass_tags
        .last()
        .filter(|tag| {
            tag.first_chord >= first
                && tag.first_chord > 0
                && tag.last_chord + 1 == planner.path.len()
        })
        .cloned()
    else {
        return;
    };
    let path = &planner.path[tag.first_chord - 1..=tag.last_chord];
    if path.len() < 2 || !path.iter().all(|&p| same_floor(p, planner)) {
        return;
    }
    let border: Vec<_> = path.iter().map(|p| p.xy()).collect();
    let reach = planner.radius + planner.step;
    let mut targets = std::mem::take(&mut planner.bites.targets);
    for target in &mut targets {
        let minimum = MIN_STROKE_AREA_IN_SQUARE_RADII * planner.radius.powi(2);
        if target.mask.area() < minimum || !border.iter().any(|&p| target.mask.border(p, reach)) {
            continue;
        }
        let limit = target.visit();
        if limit == 0 {
            record_work_limit(planner, &target.mask);
            continue;
        }
        let mask = &mut target.mask;
        mask.retain(|point| planner.material.occupied(point));
        if mask.area() < minimum {
            record_minimum(planner, mask);
            continue;
        }
        let Some(stock) = planner
            .closed_arrivals
            .as_mut()
            .and_then(|replay| replay.bite_state(&planner.path))
        else {
            continue;
        };
        let started = Instant::now();
        let aim = planner.aim * STROKE_AIM_FRACTION;
        let mut search = Search::new(planner.level, limit);
        let shape = Shape::new(mask, planner.radius, aim.to_radians());
        let stroke = sweep(
            &mut search,
            planner,
            stock,
            mask.clone(),
            &shape,
            &border,
            target.family,
            aim,
        );
        target.probes_left -= search.probes;
        if target.probes_left < COMPLETE_START_SWEEP && stroke.mask.area() >= minimum {
            record_work_limit(planner, &stroke.mask);
        }
        if stroke.strokes.is_empty() {
            if let Some((reason, _)) = Refusal::ALL
                .into_iter()
                .zip(stroke.refusals)
                .filter(|(_, count)| *count > 0)
                .max_by_key(|(_, count)| *count)
            {
                let reason = match reason {
                    Refusal::ShortStroke | Refusal::Minimum => {
                        "bite leftover below the R/2 stroke length or R²/20 removal limit"
                    }
                    Refusal::Family => "bite leftover outside the nested stroke family",
                    Refusal::Sliver => "bite stroke would leave a thin stock strip",
                    Refusal::WorkLimit => "bite patch exhausted its heading search allotment",
                    _ => "bite leftover without a certified removing stroke",
                };
                planner.stops.push(super::Block {
                    at: mask.centroid(),
                    reason,
                });
            }
            if std::env::var_os("S5_TRACE_BITES").is_some() {
                eprintln!(
                    "s5 bite refused at {:?}: {} stations, {} ms, {:?}",
                    border.last(),
                    stroke.attempts,
                    started.elapsed().as_secs_f64() * 1000.0,
                    stroke.refusals
                );
            }
            continue;
        }
        if !preserves_stock_shape(planner, mask, &stroke) {
            planner.stops.push(super::Block {
                at: mask.centroid(),
                reason: "bite stroke would leave a thin stock strip",
            });
            continue;
        }
        let removed = mask.len() - stroke.mask.len();
        *mask = stroke.mask.clone();
        if mask.area() < minimum {
            record_minimum(planner, mask);
        }
        target.family = stroke.family;
        let plan_ms = started.elapsed().as_secs_f64() * 1000.0;
        emit(
            planner,
            tag.family,
            target.seed,
            stroke,
            removed,
            plan_ms,
            &search,
        );
    }
    let minimum = MIN_STROKE_AREA_IN_SQUARE_RADII * planner.radius.powi(2);
    targets.retain(|target| {
        target.mask.area() >= minimum && target.probes_left >= COMPLETE_START_SWEEP
    });
    planner.bites.targets = targets;
}

fn preserves_stock_shape(planner: &Planner<'_>, target: &Mask, sweep: &Sweep) -> bool {
    let center = target.centroid();
    let extent = sweep
        .strokes
        .iter()
        .flat_map(|stroke| &stroke.cuts)
        .flat_map(|cut| [cut.from, cut.offer.point])
        .map(|p| (p[0] - center[0]).abs().max((p[1] - center[1]).abs()))
        .fold(0.0, f64::max)
        + 2.0 * planner.radius;
    let mut stock = Mask::new(
        planner.material.residue_near(center, extent).collect(),
        planner.radius,
        target.pitch(),
    );
    let shape = Shape::new(&stock, planner.radius, planner.level.max_engagement_rad);
    for stroke in &sweep.strokes {
        let before = stock.clone();
        for cut in &stroke.cuts {
            stock.remove(&stock.cells(cut.from, cut.offer.point));
        }
        if shape.leaves_strip(&before, &stock) {
            return false;
        }
    }
    true
}

fn record_work_limit(planner: &mut Planner<'_>, mask: &Mask) {
    planner.stops.push(super::Block {
        at: mask.centroid(),
        reason: "bite patch exhausted its heading search allotment",
    });
}

fn record_minimum(planner: &mut Planner<'_>, mask: &Mask) {
    if mask.len() > 0 {
        planner.stops.push(super::Block {
            at: mask.centroid(),
            reason: "bite leftover below the R/2 stroke length or R²/20 removal limit",
        });
    }
}

fn emit(
    planner: &mut Planner<'_>,
    family: PassFamily,
    seed: Point,
    sweep: Sweep,
    removed_cells: usize,
    plan_ms: f64,
    search: &Search<'_>,
) {
    let source_chord = planner.path.len() - 1;
    let mut cut_length = 0.0;
    let mut fed_travel_length = 0.0;
    let mut allowance_length = 0.0;
    let mut slide_chords = 0;
    let mut strokes = Vec::new();
    let physical_scale = distance(sweep.stock.world([0.0, 0.0]), sweep.stock.world([1.0, 0.0]));
    let travel = |planner: &mut Planner<'_>, point, length: &mut f64| {
        if let Some(from) = planner.current() {
            *length += distance(from, point);
        }
        planner.emit(point, planner.level.depth, MoveKind::Link);
    };
    for stroke in &sweep.strokes {
        for &point in &stroke.access {
            travel(planner, point, &mut fed_travel_length);
        }
        let first_chord = planner.path.len();
        strokes.push(StrokeReceipt {
            source_chord: first_chord,
            length_mm: stroke.length() * physical_scale,
            removed_mm2: stroke.removed_mm2 * physical_scale.powi(2),
            limit: stroke.stop.label(),
            peak_deg: stroke
                .cuts
                .iter()
                .map(|cut| cut.offer.peak)
                .fold(0.0, f64::max),
        });
        let mut points = vec![stroke.start()];
        for cut in &stroke.cuts {
            let [a, b] = [cut.from, cut.offer.point];
            let length = distance(a, b);
            cut_length += length;
            slide_chords += usize::from(cut.offer.slide);
            planner.field.stamp(a, b, planner.radius);
            let count = (length / planner.material.pitch).ceil().max(1.0) as usize;
            for i in 0..=count {
                planner
                    .material
                    .stamp(super::super::geometry::lerp(a, b, i as f64 / count as f64));
            }
            if cut.offer.allowance {
                allowance_length += length;
                planner.finish_stretches.push(Finish {
                    from: a,
                    to: b,
                    length_mm: length,
                });
            }
            planner.emit(b, planner.level.depth, MoveKind::Cut);
            points.push(b);
        }
        planner.pass_tags.push(PassTag {
            first_chord,
            last_chord: planner.path.len() - 1,
            family,
        });
        for &point in points.iter().rev().skip(1) {
            travel(planner, point, &mut fed_travel_length);
        }
        planner.bites.sweeps.push(points);
    }
    for &point in &sweep.return_path {
        travel(planner, point, &mut fed_travel_length);
    }
    planner.field.update();
    if let Some(replay) = &mut planner.closed_arrivals {
        replay.sync(&planner.path);
    }
    planner.cut_mm += cut_length;
    planner.finish_mm += allowance_length;
    planner.bite_receipts.push(Receipt {
        source_chord,
        landing_chord: planner.path.len() - 1,
        stroke_count: sweep.strokes.len(),
        chained_starts: sweep.strokes.iter().filter(|s| s.chained).count(),
        removed_cells,
        cut_length,
        fed_travel_length,
        allowance_length,
        slide_chords,
        patch_seed_mm: sweep.stock.world(seed),
        remainder_mm2: sweep.mask.area() * physical_scale.powi(2),
        strokes,
        station_attempts: sweep.attempts,
        station_cache_hits: sweep.station_hits,
        chord_checks: search.checks,
        heading_probes: search.probes,
        chord_cache_hits: search.hits,
        plan_ms,
        refusals: Refusal::ALL
            .into_iter()
            .zip(sweep.refusals)
            .filter_map(|(reason, count)| (count > 0).then_some((reason.label(), count)))
            .collect(),
    });
}
