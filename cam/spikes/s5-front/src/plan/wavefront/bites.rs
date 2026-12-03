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

const MIN_REMOVAL: usize = super::MIN_REMOVED_CELLS;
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
    tiny_before: usize,
    tiny_after: usize,
    merged: usize,
    station_attempts: usize,
    station_cache_hits: usize,
    chord_checks: usize,
    heading_probes: usize,
    chord_cache_hits: usize,
    plan_ms: f64,
    refusals: Vec<(&'static str, usize)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    limited_single_chords: Vec<LimitedChord>,
}

#[derive(Clone, serde::Serialize)]
struct LimitedChord {
    source_chord: usize,
    length: f64,
    engagement_limit_deg: f64,
}

pub(super) fn enabled() -> bool {
    std::env::var_os("S5_BITES").is_some_and(|flag| flag == "1")
}

pub(super) fn plan(planner: &mut Planner<'_>) -> Stats {
    // The stock at a commit cannot identify a failed front that will be
    // reached after it. Discover those gaps with the ordinary planning pass,
    // then start again from the same stock and certify every inserted cut at
    // its bordering commit. The scout never contributes emitted motion.
    let mut scout = planner.clone();
    let fallback = scout.clear_wavefront_once();
    let targets = targets(&scout);
    if targets.is_empty() {
        *planner = scout;
        return fallback;
    }
    planner.bites.targets = targets;
    let stats = planner.clear_wavefront_once();
    if planner.bite_receipts.is_empty() {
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

fn targets(scout: &Planner<'_>) -> Vec<Target> {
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
        return Vec::new();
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
        if eligible && group.len() >= MIN_REMOVAL {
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
                mask,
                probes_left,
                scout_borders_left,
            });
        }
    }
    targets.sort_by(|a, b| {
        let [x, y] = a.mask.centroid();
        let [u, v] = b.mask.centroid();
        a.mask
            .len()
            .cmp(&b.mask.len())
            .then(x.total_cmp(&u))
            .then(y.total_cmp(&v))
    });
    targets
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
    return_to: usize,
    single_limit: Option<f64>,
}

impl Stroke {
    fn start(&self) -> Point {
        self.cuts[0].from
    }
    fn end(&self) -> Point {
        self.cuts[self.cuts.len() - 1].offer.point
    }
    fn length(&self) -> f64 {
        self.cuts
            .iter()
            .map(|c| distance(c.from, c.offer.point))
            .sum()
    }
    fn backed_length(&self) -> f64 {
        self.cuts[self.return_to..]
            .iter()
            .map(|c| distance(c.from, c.offer.point))
            .sum()
    }
    fn allowance(&self) -> f64 {
        self.cuts
            .iter()
            .filter(|c| c.offer.allowance)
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

#[derive(Clone, Copy)]
struct WidthTrial {
    allowance: bool,
    narrow: bool,
}

fn extend(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    start: Point,
    first: Offer,
    trial: WidthTrial,
    chained: bool,
    aim: f64,
) -> Draft {
    let mut stock = stock.clone();
    let mut mask = mask.clone();
    let mut cuts = Vec::new();
    let mut from = start;
    let mut offer = first;
    let stop = loop {
        if !stock.full_height(from, offer.point) {
            break Refusal::Centre;
        }
        mask.remove(&mask.cells(from, offer.point));
        stock.stamp(from, offer.point);
        cuts.push(Cut { from, offer });
        from = offer.point;
        if mask.len() == 0 {
            break Refusal::NoRemoval;
        }
        let aim = if trial.narrow {
            shape
                .narrow_aim_degrees(&mask, from, offer.heading)
                .unwrap_or_else(|| shape.aim_degrees(&mask, from, offer.heading))
        } else {
            shape.aim_degrees(&mask, from, offer.heading)
        };
        let request = Request {
            pose: from,
            prior: HeadingPrior::Directed(offer.heading),
            aim,
            start_ceiling: aim,
            allow_finish: trial.allowance,
            target: Some(&mask),
        };
        match search.certified_step(&stock, request) {
            Ok(next) => offer = next,
            Err(reason) => break reason,
        }
    };
    let single_limit = (cuts.len() == 1 && stop == Refusal::Load)
        .then_some(aim * if trial.allowance { 1.25 } else { 1.10 });
    Draft {
        stock,
        mask,
        stroke: Stroke {
            access: Vec::new(),
            cuts,
            chained,
            return_to: 0,
            single_limit,
        },
        stop,
    }
}

fn draft(
    search: &mut Search<'_>,
    stock: &Stock,
    mask: &Mask,
    shape: &Shape,
    start: Point,
    basis: Point,
    access: f64,
    room: f64,
    chained: bool,
    cleanup: bool,
    radius: f64,
    aim: f64,
) -> Result<Draft, Refusal> {
    let request = Request {
        pose: start,
        prior: HeadingPrior::Free(basis),
        aim,
        start_ceiling: aim,
        allow_finish: false,
        target: Some(mask),
    };
    let offers = search.shortlist(stock, request, 3)?;
    let mut best = None;
    let mut failure = Refusal::NoRemoval;
    let mut wide_trial = None;
    for first in offers {
        let run = |search: &mut Search<'_>, allowance, narrow| {
            extend(
                search,
                stock,
                mask,
                shape,
                start,
                first,
                WidthTrial { allowance, narrow },
                chained,
                aim,
            )
        };
        let mut candidate = run(search, false, false);
        let mut thin = shape.leaves_strip(mask, &candidate.mask);
        if thin {
            let widened = wide_trial.get_or_insert_with(|| {
                [false, true].into_iter().find_map(|allowance| {
                    let cap = aim * if allowance { 1.25 } else { 1.10 };
                    let offer = search
                        .certified_step(
                            stock,
                            Request {
                                aim: cap,
                                start_ceiling: cap,
                                allow_finish: allowance,
                                ..request
                            },
                        )
                        .ok()?;
                    let trial = extend(
                        search,
                        stock,
                        mask,
                        shape,
                        start,
                        offer,
                        WidthTrial {
                            allowance,
                            narrow: false,
                        },
                        chained,
                        aim,
                    );
                    (mask.len() - trial.mask.len() >= MIN_REMOVAL
                        && !shape.leaves_strip(mask, &trial.mask)
                        && (trial.stroke.cuts.len() != 1 || trial.stroke.single_limit.is_some())
                        && trial.stroke.allowance() <= room + 0.01 * trial.stroke.length())
                    .then_some(trial)
                })
            });
            if let Some(widened) = widened.take() {
                candidate = widened;
                thin = false;
            }
        }
        if thin
            || (mask.len() - candidate.mask.len() < MIN_REMOVAL && candidate.stop == Refusal::Load)
        {
            let finish = run(search, true, false);
            if finish.mask.len() <= candidate.mask.len() && !shape.leaves_strip(mask, &finish.mask)
            {
                candidate = finish;
                thin = false;
            }
        }
        if thin {
            let narrow = run(search, false, true);
            if shape.leaves_strip(mask, &narrow.mask)
                || mask.len() - narrow.mask.len() < MIN_REMOVAL
            {
                failure = Refusal::Sliver;
                continue;
            }
            candidate = narrow;
        }
        let removed = mask.len() - candidate.mask.len();
        if removed < MIN_REMOVAL {
            failure = if removed == 0 {
                candidate.stop
            } else {
                Refusal::Minimum
            };
            continue;
        }
        if candidate.stroke.cuts.len() == 1 && candidate.stroke.single_limit.is_none() {
            failure = Refusal::UnforcedShort;
            continue;
        }
        if candidate.stroke.allowance() > 0.0
            && candidate.stroke.allowance() > room + 0.01 * candidate.stroke.length()
        {
            failure = Refusal::Budget;
            continue;
        }
        if cleanup {
            candidate = compact(search, stock, mask, shape, candidate, radius);
        }
        // The denominator includes reversing the cut and getting to the station.
        let length = candidate.stroke.length();
        let gain = (mask.len() - candidate.mask.len()) as f64 / (access + 2.0 * length);
        if best.as_ref().is_none_or(|(prior_gain, prior_length, _)| {
            gain > *prior_gain || (gain == *prior_gain && length > *prior_length)
        }) {
            best = Some((gain, length, candidate));
        }
    }
    best.map(|(_, _, draft)| draft).ok_or(failure)
}

fn compact(
    search: &mut Search<'_>,
    initial_stock: &Stock,
    initial_mask: &Mask,
    shape: &Shape,
    draft: Draft,
    radius: f64,
) -> Draft {
    if draft.stroke.cuts.len() < 2 {
        return draft;
    }
    let mut stock = initial_stock.clone();
    let mut mask = initial_mask.clone();
    let mut cuts = Vec::new();
    let mut index = 0;
    let original = &draft.stroke.cuts;
    while index < original.len() {
        let mut cut = original[index].clone();
        let a = cut.from;
        let b = cut.offer.point;
        let mut advance = 1;
        if let Some(next) = original.get(index + 1).filter(|_| !cut.offer.allowance) {
            let c = next.offer.point;
            let alignment = dot(unit(sub(b, a)), unit(sub(c, b)));
            if !next.offer.allowance
                && !cut.offer.slide
                && !next.offer.slide
                && alignment >= 5_f64.to_radians().cos()
                && distance(a, c) <= radius / 8.0 + EPS
                && stock.full_height(a, c)
                && let Ok(peak) = search.certificate(&stock, &mask, a, c, false)
            {
                cut.offer.point = c;
                cut.offer.peak = peak;
                advance = 2;
            }
        }
        if advance == 1
            && search
                .certificate(&stock, &mask, a, b, cut.offer.allowance)
                .is_err()
        {
            return draft;
        }
        let b = cut.offer.point;
        mask.remove(&mask.cells(a, b));
        stock.stamp(a, b);
        cuts.push(cut);
        index += advance;
    }
    if cuts.len() < 2
        || cuts.len() >= original.len()
        || !mask.covers(&draft.mask)
        || shape.leaves_strip(initial_mask, &mask)
    {
        return draft;
    }
    Draft {
        stock,
        mask,
        stroke: Stroke {
            cuts,
            ..draft.stroke
        },
        stop: draft.stop,
    }
}

struct Sweep {
    strokes: Vec<Stroke>,
    return_path: Vec<Point>,
    stock: Stock,
    mask: Mask,
    attempts: usize,
    station_hits: usize,
    refusals: [usize; Refusal::ALL.len()],
    merged: usize,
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
    cleanup: bool,
) -> Sweep {
    let end = border[border.len() - 1];
    let tangent = unit(sub(end, border[border.len() - 2]));
    let mut tree = Tree::new(end, tangent);
    let mut eligible = vec![0];
    let mut parent = 0;
    let reach = planner.radius + planner.step;
    for edge in border.windows(2).rev() {
        let [a, b] = [edge[0], edge[1]];
        if !stock.full_height(a, b) || stock.legal_world(a, b).is_err() {
            break;
        }
        parent = tree.push(parent, a, unit(sub(b, a)));
        if mask.border(a, reach) {
            eligible.push(parent);
        }
    }
    let original_nodes = tree.len();
    let mut result = Sweep {
        strokes: Vec::new(),
        return_path: Vec::new(),
        stock,
        mask,
        attempts: 0,
        station_hits: 0,
        refusals: [0; Refusal::ALL.len()],
        merged: 0,
    };
    let mut current = 0;
    let mut finishing_room = 0.01 * planner.cut_mm - planner.finish_mm;
    let mut rejected = HashMap::new();
    while result.mask.len() >= MIN_REMOVAL && search.probes < search.limit {
        let before = result.strokes.len();
        let mut pending = eligible.clone();
        let mut distances = tree.distances(current);
        let order = |pending: &mut Vec<usize>, distances: &[f64], tree: &Tree| {
            pending.sort_unstable_by(|&a, &b| {
                shape
                    .stage(tree.point(b))
                    .cmp(&shape.stage(tree.point(a)))
                    .then_with(|| distances[b].total_cmp(&distances[a]))
                    .then(b.cmp(&a))
            });
        };
        order(&mut pending, &distances, &tree);
        while let Some(station) = pending.pop() {
            if result.mask.len() < MIN_REMOVAL || search.probes >= search.limit {
                break;
            }
            let key = (station, result.stock.fingerprint(&result.mask));
            if rejected.contains_key(&key) {
                result.station_hits += 1;
                continue;
            }
            result.attempts += 1;
            let offer = draft(
                search,
                &result.stock,
                &result.mask,
                shape,
                tree.point(station),
                tree.tangent(station),
                distances[station],
                finishing_room,
                station >= original_nodes,
                cleanup,
                planner.radius,
                planner.aim,
            );
            let mut next = match offer {
                Ok(next) => next,
                Err(reason) => {
                    result.reject(reason);
                    if reason == Refusal::WorkLimit {
                        break;
                    }
                    rejected.insert(key, reason);
                    continue;
                }
            };
            next.stroke.access = tree.route(current, station);
            current = station;
            let mut tail = station;
            for cut in &next.stroke.cuts {
                tail = tree.push(tail, cut.offer.point, cut.offer.heading);
                eligible.push(tail);
                pending.push(tail);
            }
            finishing_room += 0.01 * next.stroke.length() - next.stroke.allowance();
            result.stock = next.stock;
            result.mask = next.mask;
            result.strokes.push(next.stroke);
            distances = tree.distances(current);
            order(&mut pending, &distances, &tree);
        }
        if result.strokes.len() == before {
            break;
        }
    }
    result.return_path = tree.route(current, 0);
    result
}

fn checked_strokes(
    search: &mut Search<'_>,
    stock: &mut Stock,
    mask: &mut Mask,
    cuts: &[Cut],
) -> bool {
    for cut in cuts {
        let [a, b] = [cut.from, cut.offer.point];
        if !stock.full_height(a, b)
            || search
                .certificate(stock, mask, a, b, cut.offer.allowance)
                .is_err()
        {
            return false;
        }
        mask.remove(&mask.cells(a, b));
        stock.stamp(a, b);
    }
    true
}

fn merge_consecutive(
    search: &mut Search<'_>,
    stock: Stock,
    mask: Mask,
    shape: &Shape,
    mut sweep: Sweep,
    radius: f64,
) -> Sweep {
    if !sweep
        .strokes
        .windows(2)
        .any(|w| distance(w[0].end(), w[1].start()) <= radius / 16.0)
    {
        return sweep;
    }
    let mut stock = stock;
    let mut mask = mask;
    let mut merged = Vec::new();
    let mut count = 0;
    let mut index = 0;
    while index < sweep.strokes.len() {
        let mut a = sweep.strokes[index].clone();
        if !checked_strokes(search, &mut stock, &mut mask, &a.cuts) {
            return sweep;
        }
        index += 1;
        if let Some(b) = sweep.strokes.get(index) {
            let a_end = a.end();
            let b_start = b.start();
            let length = distance(a_end, b_start);
            if length <= radius / 16.0
                && let (Some(last), Some(first)) = (a.cuts.last(), b.cuts.first())
            {
                let toward = unit(sub(b_start, a_end));
                let aligned = shape.can_join(last.from, a_end, b_start, first.offer.point);
                if aligned {
                    let mut draft_stock = stock.clone();
                    let mut draft_mask = mask.clone();
                    let mut connector = None;
                    if length > EPS
                        && draft_stock.full_height(a_end, b_start)
                        && let Ok(peak) =
                            search.certificate(&draft_stock, &draft_mask, a_end, b_start, false)
                    {
                        connector = Some(Cut {
                            from: a_end,
                            offer: Offer {
                                point: b_start,
                                heading: toward,
                                peak,
                                allowance: false,
                                slide: false,
                            },
                        });
                        draft_mask.remove(&draft_mask.cells(a_end, b_start));
                        draft_stock.stamp(a_end, b_start);
                    }
                    if (a_end == b_start || connector.is_some())
                        && checked_strokes(search, &mut draft_stock, &mut draft_mask, &b.cuts)
                        && !shape.leaves_strip(&mask, &draft_mask)
                    {
                        a.cuts.extend(connector);
                        a.return_to = a.cuts.len() + b.return_to;
                        a.cuts.extend(b.cuts.iter().cloned());
                        a.single_limit = None;
                        stock = draft_stock;
                        mask = draft_mask;
                        count += 1;
                        index += 1;
                    }
                }
            }
        }
        merged.push(a);
    }
    if count > 0 && mask.covers(&sweep.mask) {
        sweep.strokes = merged;
        sweep.stock = stock;
        sweep.mask = mask;
        sweep.merged = count;
    }
    sweep
}

fn tiny_count(sweep: &Sweep, radius: f64) -> usize {
    sweep
        .strokes
        .iter()
        .filter(|stroke| stroke.length() < 6.0 * radius)
        .count()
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
        if target.mask.len() < MIN_REMOVAL || !border.iter().any(|&p| target.mask.border(p, reach))
        {
            continue;
        }
        let limit = target.visit();
        if limit == 0 {
            record_work_limit(planner, &target.mask);
            continue;
        }
        let mask = &mut target.mask;
        for edge in border.windows(2) {
            mask.remove(&mask.cells(edge[0], edge[1]));
        }
        if mask.len() < MIN_REMOVAL {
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
        let normal_limit = (limit - limit / 4).max(COMPLETE_START_SWEEP);
        let mut search = Search::new(planner.level, normal_limit);
        let shape = Shape::new(mask, planner.radius, planner.level.max_engagement_rad);
        let normal = sweep(
            &mut search,
            planner,
            stock.clone(),
            mask.clone(),
            &shape,
            &border,
            false,
        );
        if normal.strokes.is_empty() {
            target.probes_left -= search.probes;
            if target.probes_left < COMPLETE_START_SWEEP {
                record_work_limit(planner, mask);
            }
            if std::env::var_os("S5_TRACE_BITES").is_some() {
                eprintln!(
                    "s5 bite refused at {:?}: {} stations, {} ms, {:?}",
                    border.last(),
                    normal.attempts,
                    started.elapsed().as_secs_f64() * 1000.0,
                    normal.refusals
                );
            }
            continue;
        }
        let tiny_before = tiny_count(&normal, planner.radius);
        search.limit = limit;
        let cleaned = sweep(
            &mut search,
            planner,
            stock.clone(),
            mask.clone(),
            &shape,
            &border,
            true,
        );
        let cleaned = merge_consecutive(
            &mut search,
            stock,
            mask.clone(),
            &shape,
            cleaned,
            planner.radius,
        );
        let use_cleanup = cleaned.mask.covers(&normal.mask)
            && !shape.leaves_strip(mask, &cleaned.mask)
            && sweep_cost(&cleaned, &border) <= sweep_cost(&normal, &border);
        let cleaned = if use_cleanup && preserves_stock_shape(planner, mask, &cleaned) {
            cleaned
        } else if preserves_stock_shape(planner, mask, &normal) {
            normal
        } else {
            target.probes_left -= search.probes;
            planner.stops.push(super::Block {
                at: mask.centroid(),
                reason: "bite would leave a thin stock strip",
            });
            continue;
        };
        target.probes_left -= search.probes;
        if target.probes_left < COMPLETE_START_SWEEP && cleaned.mask.len() >= MIN_REMOVAL {
            record_work_limit(planner, &cleaned.mask);
        }
        let removed = mask.len() - cleaned.mask.len();
        *mask = cleaned.mask.clone();
        let plan_ms = started.elapsed().as_secs_f64() * 1000.0;
        emit(
            planner,
            tag.family,
            cleaned,
            removed,
            tiny_before,
            plan_ms,
            &search,
        );
    }
    targets.retain(|target| {
        target.mask.len() >= MIN_REMOVAL && target.probes_left >= COMPLETE_START_SWEEP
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

fn sweep_cost(sweep: &Sweep, border: &[Point]) -> f64 {
    let mut pose = border[border.len() - 1];
    let mut cost = 0.0;
    for stroke in &sweep.strokes {
        for &next in &stroke.access {
            cost += distance(pose, next);
            pose = next;
        }
        cost += stroke.length() + stroke.backed_length();
        pose = stroke.cuts[stroke.return_to].from;
    }
    for &next in &sweep.return_path {
        cost += distance(pose, next);
        pose = next;
    }
    cost
}

fn emit(
    planner: &mut Planner<'_>,
    family: PassFamily,
    sweep: Sweep,
    removed_cells: usize,
    tiny_before: usize,
    plan_ms: f64,
    search: &Search<'_>,
) {
    let source_chord = planner.path.len() - 1;
    let tiny_after = tiny_count(&sweep, planner.radius);
    let mut cut_length = 0.0;
    let mut fed_travel_length = 0.0;
    let mut allowance_length = 0.0;
    let mut slide_chords = 0;
    let mut limited_single_chords = Vec::new();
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
        if let Some(engagement_limit_deg) = stroke.single_limit {
            limited_single_chords.push(LimitedChord {
                source_chord: first_chord,
                length: stroke.length(),
                engagement_limit_deg,
            });
        }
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
        for &point in points[stroke.return_to..].iter().rev().skip(1) {
            travel(planner, point, &mut fed_travel_length);
        }
        planner.bites.sweeps.push(points);
    }
    for &point in &sweep.return_path {
        travel(planner, point, &mut fed_travel_length);
    }
    planner.field.update();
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
        tiny_before,
        tiny_after,
        merged: sweep.merged,
        station_attempts: sweep.attempts,
        station_cache_hits: sweep.station_hits,
        chord_checks: search.checks,
        heading_probes: search.probes,
        chord_cache_hits: search.hits,
        plan_ms,
        limited_single_chords,
        refusals: Refusal::ALL
            .into_iter()
            .zip(sweep.refusals)
            .filter_map(|(reason, count)| (count > 0).then_some((reason.label(), count)))
            .collect(),
    });
}
