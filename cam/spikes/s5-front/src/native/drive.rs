//! Connect a level's planned passes by asking the audit about each move.
//!
//! The planner proposes; the judge, which holds the real stock after every
//! accepted leg, decides. Each pass is offered with the cheapest arrival
//! first. A refused arrival is replaced by the next one, down to a full
//! retract. A pass no arrival reaches is skipped and reported.

use chipwise_cam::engine::spec::heights::Retraction;
use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;

use crate::{
    polygon_flow::takes_skipped_load,
    section::{HelixEntry, LINK_MARGIN},
    section::{Level, MoveKind, PathPoint, Point, PostedModel},
};

/// A floor route longer than a hop is tried first only when it is no
/// slower than a retract; past that, retracting is quicker (#283).
const STAY_DOWN_BIAS: f64 = 1.0;
/// Height of a hop just above the level's top, mm. The levels above leave
/// thin crescents where the blank curves through a level, and the stock
/// audit cannot see stock thinner than its ray pitch (a few tenths of a
/// millimetre at most): a hop lower than that can graze one at link feed.
const HOP_MARGIN: f64 = 0.5;
/// A floor route no longer than this many tool radii is a hop: it is
/// tried first whatever a retract would take.
const HOP_RADII: f64 = 4.0;
/// The last of a drop onto the floor, mm, fed at the entry feed. The rest
/// of the drop runs at the travel feed.
const LAND_MM: f64 = HOP_MARGIN;
/// Two chart points closer than this are the same point.
const SAME_POINT_MM: f64 = 1e-6;
/// Most times one pass is split around moves the judge refuses.
const MAX_PASS_SPLITS: usize = 4;
/// Acceleration assumed when timing a move, mm/s^2.
const ACCELERATION: f64 = 1000.0;

/// The rates the machine moves at, mm/min.
#[derive(Clone, Copy)]
pub(super) struct Rates {
    pub(super) rapid: f64,
    /// Level travel through cleared space.
    pub(super) travel: f64,
    pub(super) cut: f64,
    pub(super) entry: f64,
    pub(super) ramp: f64,
}

/// One run of `distance` mm from rest to rest at up to `rate` mm/s: a
/// trapezoid, or a triangle when it is too short to reach the rate.
fn run_seconds(distance: f64, rate: f64) -> f64 {
    if distance <= 0.0 {
        return 0.0;
    }
    if distance >= rate * rate / ACCELERATION {
        distance / rate + rate / ACCELERATION
    } else {
        2.0 * (distance / ACCELERATION).sqrt()
    }
}

impl Rates {
    /// One move from rest to rest.
    fn seconds(self, a: PathPoint, b: PathPoint) -> f64 {
        let distance = (b.x - a.x)
            .hypot(b.y - a.y)
            .hypot(b.z_chart_depth - a.z_chart_depth);
        if distance <= 0.0 {
            return 0.0;
        }
        let level = a.z_chart_depth == b.z_chart_depth;
        let rate = match b.kind {
            MoveKind::Rapid => self.rapid,
            MoveKind::Link if level => self.travel,
            MoveKind::Descent => self.travel,
            MoveKind::Link if b.z_chart_depth < a.z_chart_depth => self.entry,
            MoveKind::Plunge => self.entry,
            MoveKind::Ramp => self.ramp,
            _ => self.cut,
        } / 60.0;
        run_seconds(distance, rate)
    }

    /// A floor route, which the control blends through as one run. Timing
    /// each of its short chords from rest would count stops that do not
    /// happen and make every route look slower than a lift.
    fn route_seconds(self, length: f64) -> f64 {
        run_seconds(length, self.travel / 60.0)
    }

    fn path_seconds(self, from: Option<PathPoint>, path: &[PathPoint]) -> f64 {
        let mut previous = from;
        let mut total = 0.0;
        for &point in path {
            if let Some(previous) = previous {
                total += self.seconds(previous, point);
            }
            previous = Some(point);
        }
        total
    }
}

/// The heights travel may use, in chart depth.
#[derive(Clone, Copy)]
pub(super) struct Heights<'a> {
    /// Top of the blank.
    pub(super) blank_top: f64,
    /// Above the blank by the linking clearance.
    pub(super) above_blank: f64,
    /// Rapids across are allowed at or above this.
    pub(super) rapid_floor: f64,
    /// The operation's retract height: no transfer runs below it.
    pub(super) retract: Option<f64>,
    /// The operation's feed height: no rapid descends below it.
    pub(super) feed: Option<f64>,
    /// Full: every transfer lifts. Minimum: a floor route goes first
    /// however long, then the lowest lift. Unset: the quickest way first.
    pub(super) retraction: Option<Retraction>,
    pub(super) rates: Rates,
    /// Where each arrival's choice is kept, for a plan that stands on
    /// the rates deciding as they did.
    pub(super) choices: Option<&'a std::sync::Mutex<Vec<Choice>>>,
}

impl Heights<'_> {
    fn full_retraction(self) -> bool {
        self.retraction == Some(Retraction::Full)
    }

    /// Keep how an arrival came out, for a plan that stands on its choices.
    fn record(self, mut choice: Choice, order: &[usize], tried: usize) {
        if let Some(choices) = self.choices {
            choice.settle(order, tried);
            choices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(choice);
        }
    }

    fn transfer(self, z: f64) -> f64 {
        self.retract.map_or(z, |retract| z.max(retract))
    }

    fn approach(self, z: f64) -> f64 {
        self.feed.map_or(z, |feed| z.max(feed))
    }
}

pub(super) struct Driven {
    pub(super) passes: usize,
    /// Passes, and pieces of passes, that no arrival reached.
    pub(super) missed: Vec<Vec<Point>>,
}

/// Offers `path`, which starts where the tool is, and reports the index of
/// the first refused point on refusal. Accepted motion is kept.
pub(super) type Offer<'a> =
    dyn FnMut(Option<PathPoint>, &[PathPoint], usize) -> Result<(), usize> + 'a;

fn at([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
    }
}

/// Up to `travel`, across, and down to `to` at `depth`, feeding below
/// `approach`.
fn lift(
    from: Option<PathPoint>,
    to: Point,
    depth: f64,
    travel: f64,
    approach: f64,
    heights: Heights,
) -> Vec<PathPoint> {
    let mut path: Vec<PathPoint> = Vec::with_capacity(4);
    let mut last = from;
    let mut push = |point: PathPoint, path: &mut Vec<PathPoint>| {
        if last.is_none_or(|l| l.xy() != point.xy() || l.z_chart_depth != point.z_chart_depth) {
            path.push(point);
            last = Some(point);
        }
    };
    let travel = from
        .map_or(travel, |from| travel.max(from.z_chart_depth))
        .max(depth);
    if let Some(from) = from {
        push(at(from.xy(), travel, MoveKind::Retract), &mut path);
    }
    // An authored retract height is a plane the user set for rapids.
    let across = if travel >= heights.rapid_floor
        || heights.retract.is_some_and(|retract| travel >= retract)
    {
        MoveKind::Rapid
    } else {
        MoveKind::Link
    };
    push(at(to, travel, across), &mut path);
    let approach = approach.clamp(depth, travel);
    push(at(to, approach, MoveKind::Rapid), &mut path);
    // Through what this level has cut at the travel feed, and onto the
    // floor at the entry feed. The judge refuses either if it meets stock.
    if approach > depth + LAND_MM {
        push(at(to, depth + LAND_MM, MoveKind::Descent), &mut path);
    }
    push(at(to, depth, MoveKind::Link), &mut path);
    path
}

/// Ways to bring the tool from `from` to `to` at `depth`, cheapest first.
#[cfg(test)]
fn arrivals(
    from: Option<PathPoint>,
    to: Point,
    depth: f64,
    level: &Level,
    heights: Heights,
    stay_down: Option<&[Point]>,
) -> Vec<Vec<PathPoint>> {
    let choice = choose(from, to, depth, level, heights, stay_down);
    choice
        .order(heights.rates)
        .iter()
        .map(|&index| choice.candidate(index).to_vec())
        .collect()
}

/// The ways to bring the tool from `from` to `to` at `depth`.
fn choose(
    from: Option<PathPoint>,
    to: Point,
    depth: f64,
    level: &Level,
    heights: Heights,
    stay_down: Option<&[Point]>,
) -> Choice {
    if from.is_some_and(|from| from.xy() == to && from.z_chart_depth == depth) {
        // Already there: the pass carries straight on.
        return Choice {
            from,
            lifts: vec![Vec::new()],
            retracts: 1,
            floor: None,
            stay_low: false,
            refused: Vec::new(),
            decisive: None,
        };
    }
    let just_above = level.top + HOP_MARGIN;
    let mut lifts: Vec<Vec<PathPoint>> = Vec::new();
    let mut travels = vec![heights.above_blank];
    if heights.rapid_floor > heights.above_blank {
        travels.push(heights.rapid_floor);
    }
    for travel in travels {
        for approach in [just_above, heights.above_blank] {
            lifts.push(lift(
                from,
                to,
                depth,
                heights.transfer(travel),
                heights.approach(approach),
                heights,
            ));
        }
    }
    let retracts = lifts.len();
    if from.is_some_and(|from| from.z_chart_depth <= just_above) && !heights.full_retraction() {
        // Across just above this level: clear wherever the levels above
        // have been cut away.
        let hop = heights.transfer(just_above);
        lifts.push(lift(from, to, depth, hop, heights.approach(hop), heights));
    }
    // The floor route is measured against a retract, not against a hop
    // just above the level: staying down is preferred to any lift it is
    // not much slower than.
    let floor = stay_down
        .filter(|_| !heights.full_retraction())
        .zip(from)
        // The route ends at the pass start to rounding; it is made to end
        // exactly there.
        .filter(|(route, from)| {
            from.z_chart_depth == depth
                && route.last().is_some_and(|end| {
                    (end[0] - to[0]).abs().max((end[1] - to[1]).abs()) <= SAME_POINT_MM
                })
        })
        .map(|(route, _)| {
            let mut path: Vec<_> = route
                .iter()
                .map(|&point| at(point, depth, MoveKind::Link))
                .collect();
            if let Some(last) = path.last_mut() {
                *last = at(to, depth, MoveKind::Link);
            }
            path
        });
    let length = |route: &[PathPoint]| {
        from.into_iter()
            .chain(route.iter().copied())
            .zip(route.iter().copied())
            .map(|(a, b)| (b.x - a.x).hypot(b.y - a.y))
            .sum::<f64>()
    };
    let floor = floor.map(|route| {
        let length = length(&route);
        // A route no longer than a hop is tried first whatever the rates.
        let hop = length <= HOP_RADII * level.tool_radius;
        (route, length, hop)
    });
    let choice = Choice {
        from,
        lifts,
        retracts,
        floor,
        stay_low: heights.retraction == Some(Retraction::Minimum),
        refused: Vec::new(),
        decisive: None,
    };
    if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
        let seconds = |path: &[PathPoint]| heights.rates.path_seconds(from, path);
        eprintln!(
            "arrival level={} proposed={} floor={} from_depth={:?} floor_s={:?} retract_s={:.2}",
            level.level,
            stay_down.is_some(),
            choice.floor.is_some(),
            from.map(|from| from.z_chart_depth == depth),
            choice.floor.as_ref().map(|(route, ..)| seconds(route)),
            choice.retract_seconds(heights.rates),
        );
    }
    choice
}

/// The part of an arrival the rates decide: the order its ways are tried
/// in. Everything else about them is geometry. Once tried, it keeps the
/// ways the judge refused and the one that decided the arrival.
pub(super) struct Choice {
    from: Option<PathPoint>,
    /// Lifts over the stock, the first `retracts` of them full retracts.
    lifts: Vec<Vec<PathPoint>>,
    retracts: usize,
    /// The route along the floor, its length, and whether it is short
    /// enough to go first whatever it takes.
    floor: Option<(Vec<PathPoint>, f64, bool)>,
    /// Stay low: the floor route, then hops, go first whatever they take.
    stay_low: bool,
    /// The ways tried and refused, and the way the judge accepted or whose
    /// cut it refused, each by the first index of an equal way.
    refused: Vec<usize>,
    decisive: Option<usize>,
}

impl Choice {
    /// The first index of a way equal to `index`.
    fn canonical(&self, index: usize) -> usize {
        let way = self.candidate(index);
        (0..index)
            .find(|&other| same_way(self.candidate(other), way))
            .unwrap_or(index)
    }

    /// Keep how trying the ways in `order` came out: the first `tried` were
    /// refused, and the next, if any, decided the arrival.
    fn settle(&mut self, order: &[usize], tried: usize) {
        self.refused = order[..tried]
            .iter()
            .map(|&way| self.canonical(way))
            .collect();
        self.decisive = order.get(tried).map(|&way| self.canonical(way));
    }

    /// Whether trying the ways in the order `rates` give comes out the same:
    /// the first way the judge did not refuse is the one that decided.
    pub(super) fn holds(&self, rates: Rates) -> bool {
        self.order(rates)
            .into_iter()
            .map(|way| self.canonical(way))
            .find(|way| !self.refused.contains(way))
            == self.decisive
    }

    fn candidate(&self, index: usize) -> &[PathPoint] {
        match self.lifts.get(index) {
            Some(lift) => lift,
            None => &self.floor.as_ref().expect("the floor route").0,
        }
    }

    fn retract_seconds(&self, rates: Rates) -> f64 {
        self.lifts[..self.retracts]
            .iter()
            .map(|path| rates.path_seconds(self.from, path))
            .fold(f64::INFINITY, f64::min)
    }

    /// The ways to try, by index, quickest lift first; the floor route,
    /// whose index follows the lifts, goes first when it is no slower than
    /// a retract. Staying low, the floor route goes first and hops go
    /// before retracts, whatever each takes.
    pub(super) fn order(&self, rates: Rates) -> Vec<usize> {
        let seconds = |path: &[PathPoint]| rates.path_seconds(self.from, path);
        let retract = self.retract_seconds(rates);
        let mut order: Vec<usize> = (0..self.lifts.len()).collect();
        let lifted = |index: usize| self.stay_low && index < self.retracts;
        order.sort_by(|&a, &b| {
            lifted(a)
                .cmp(&lifted(b))
                .then(seconds(&self.lifts[a]).total_cmp(&seconds(&self.lifts[b])))
        });
        order.dedup_by(|a, b| same_way(&self.lifts[*a], &self.lifts[*b]));
        if let Some((_, length, hop)) = &self.floor {
            let floor = self.lifts.len();
            if self.stay_low || *hop || rates.route_seconds(*length) <= STAY_DOWN_BIAS * retract {
                order.insert(0, floor);
            } else {
                order.push(floor);
            }
        }
        order
    }
}

/// Whether two ways visit the same points with the same kinds of move.
fn same_way(a: &[PathPoint], b: &[PathPoint]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(a, b)| {
            a.xy() == b.xy() && a.z_chart_depth == b.z_chart_depth && a.kind == b.kind
        })
}

/// The descent along `orbit` from `top` to the level, within the ramp
/// angle, followed by one lap on the floor.
fn helix(orbit: &[Point], top: f64, depth: f64) -> Result<Vec<PathPoint>, String> {
    if orbit.len() < 4
        || orbit.first() != orbit.last()
        || orbit.iter().flatten().any(|x| !x.is_finite())
        || orbit.windows(2).any(|edge| edge[0] == edge[1])
    {
        return Err("Invalid pocket entry orbit".into());
    }
    let length = |edge: &[Point]| (edge[1][0] - edge[0][0]).hypot(edge[1][1] - edge[0][1]);
    let run = (top - depth) / DEFAULT_RAMP_ANGLE.tan();
    let lap: f64 = orbit.windows(2).map(length).sum();
    let segments = orbit.len() - 1;
    let budget = segments.saturating_mul(1_000).min(200_000);
    if !(run.is_finite() && run > 0.0 && lap > 0.0) || run > lap * (budget / segments) as f64 {
        return Err("Pocket entry exceeds the entry motion budget".into());
    }
    // Work backwards from the landing, taking whole chords until the
    // depth change fits within the ramp angle.
    let mut reverse = vec![(orbit[0], 0.0)];
    let mut travelled = 0.0;
    for edge in orbit.windows(2).rev().cycle().take(budget) {
        travelled += length(edge);
        reverse.push((edge[0], travelled));
        if travelled >= run {
            break;
        }
    }
    let mut path: Vec<PathPoint> = reverse
        .into_iter()
        .rev()
        .map(|(point, remaining)| {
            at(
                point,
                depth + (top - depth) * remaining / travelled,
                MoveKind::Ramp,
            )
        })
        .collect();
    path.extend(
        orbit[1..]
            .iter()
            .map(|&point| at(point, depth, MoveKind::Ramp)),
    );
    Ok(path)
}

/// A pass may start with its centre outside the blank but its cutting
/// edge on a thin rim. Land with the whole cutter outside and feed in
/// normally to the original start. Since the centre approaches along the
/// outward normal in reverse, every point of the blank swept by this lead
/// is already inside the disc at the start of the cut.
fn outside_start(to: Point, radius: f64, model: PostedModel) -> Option<Point> {
    let offset: Point =
        std::array::from_fn(|i| to[i] - to[i].clamp(model.blank_min[i], model.blank_max[i]));
    let distance = offset[0].hypot(offset[1]);
    if distance <= SAME_POINT_MM || distance >= radius {
        return None;
    }
    let shift = (radius + LINK_MARGIN - distance) / distance;
    Some(std::array::from_fn(|i| to[i] + offset[i] * shift))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn level(
    level: &Level,
    model: PostedModel,
    passes: Vec<Vec<Point>>,
    entries: Vec<HelixEntry>,
    proposed: Vec<Option<Vec<Point>>>,
    tail: &mut Option<PathPoint>,
    heights: Heights,
    first_pass: usize,
    offer: &mut Offer<'_>,
) -> Result<Driven, String> {
    let depth = level.depth;
    let mut entries = entries.into_iter().peekable();
    let mut accepted = 0;
    let mut skipped: Vec<usize> = Vec::new();
    let mut skipped_orbits: Vec<Vec<Point>> = Vec::new();
    // Refused pieces of passes that were otherwise cut.
    let mut lost: Vec<Vec<Point>> = Vec::new();
    // Whether the tool stands where the planner's own route to the next
    // pass begins.
    let mut on_plan = false;
    for index in 0..=passes.len() {
        while let Some(entry) = entries.next_if(|entry| entry.before_pass == index) {
            on_plan = false;
            let mut entered = false;
            // Start just above this level where the levels above opened the
            // pocket, else from above the blank.
            for top in [level.top, heights.blank_top].map(|z| z + LINK_MARGIN) {
                let descent = helix(&entry.orbit, top, depth)?;
                let start = descent[0];
                let mut refused_descent = false;
                let choice = choose(*tail, start.xy(), start.z_chart_depth, level, heights, None);
                let order = choice.order(heights.rates);
                let mut tried = order.len();
                for (attempt, &way) in order.iter().enumerate() {
                    let mut path = choice.candidate(way).to_vec();
                    let arrival = path.len();
                    path.extend_from_slice(&descent[1..]);
                    match offer(*tail, &path, first_pass + accepted) {
                        Ok(()) => {
                            *tail = path.last().copied();
                            entered = true;
                            tried = attempt;
                            break;
                        }
                        Err(refused) if refused >= arrival => {
                            refused_descent = true;
                            tried = attempt;
                            break;
                        }
                        Err(_) => {}
                    }
                }
                heights.record(choice, &order, tried);
                if entered || !refused_descent {
                    break;
                }
            }
            if entered {
                accepted += 1;
                on_plan = true;
            } else {
                skipped_orbits.push(entry.orbit);
            }
        }
        let Some(cut) = passes.get(index) else {
            break;
        };
        if cut.len() < 2 || cut.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("Invalid level {} removing chord", level.level));
        }
        let lost_before = lost.len();
        if !skipped.is_empty() || !skipped_orbits.is_empty() || !lost.is_empty() {
            let earlier: Vec<&[Point]> = (0..index)
                .filter(|n| !skipped.contains(n))
                .map(|n| passes[n].as_slice())
                .collect();
            let missed: Vec<&[Point]> = skipped
                .iter()
                .map(|&n| passes[n].as_slice())
                .chain(skipped_orbits.iter().map(Vec::as_slice))
                .chain(lost.iter().map(Vec::as_slice))
                .collect();
            if takes_skipped_load(level.tool_radius, &earlier, &missed, cut) {
                skipped.push(index);
                on_plan = false;
                continue;
            }
        }
        let stay_down = proposed
            .get(index)
            .and_then(|route| route.as_deref())
            .filter(|_| on_plan);
        // A pass the judge refuses part-way keeps what it accepts: the
        // moves before the refused point are offered again on their own,
        // then the rest with that point left out. Only what stays refused
        // is reported.
        let mut pieces = std::collections::VecDeque::from([cut.clone()]);
        let mut splits = 0;
        let mut whole = true;
        let mut cut_any = false;
        while let Some(piece) = pieces.pop_front() {
            let stay_down = stay_down.filter(|_| whole);
            let mut refused_at = None;
            let mut cut_ok = false;
            let start = piece[0];
            let arrived = tail.is_some_and(|p| p.xy() == start && p.z_chart_depth == depth);
            let approach = outside_start(start, level.tool_radius, model).filter(|_| !arrived);
            let to = approach.unwrap_or(start);
            let mut shifted;
            let stay_down = if let (Some(route), Some(_)) = (stay_down, approach)
                && let Some(end) = route.last()
                && (end[0] - start[0]).abs().max((end[1] - start[1]).abs()) <= SAME_POINT_MM
            {
                shifted = route.to_vec();
                *shifted.last_mut().unwrap() = to;
                Some(shifted.as_slice())
            } else {
                stay_down
            };
            let choice = choose(*tail, to, depth, level, heights, stay_down);
            let order = choice.order(heights.rates);
            let mut tried = order.len();
            for (attempt, &way) in order.iter().enumerate() {
                let mut path = choice.candidate(way).to_vec();
                if approach.is_some() {
                    path.push(at(start, depth, MoveKind::Lead));
                }
                let arrival = path.len();
                path.extend(
                    piece[1..]
                        .iter()
                        .map(|&point| at(point, depth, MoveKind::Cut)),
                );
                match offer(*tail, &path, first_pass + accepted) {
                    Ok(()) => {
                        *tail = path.last().copied();
                        cut_ok = true;
                        tried = attempt;
                        break;
                    }
                    // The cut itself was refused: no other arrival changes
                    // that.
                    Err(refused) if refused >= arrival => {
                        refused_at = Some(refused + 1 - arrival);
                        tried = attempt;
                        break;
                    }
                    Err(_) => {}
                }
            }
            heights.record(choice, &order, tried);
            if cut_ok {
                accepted += 1;
                cut_any = true;
                continue;
            }
            whole = false;
            if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
                eprintln!(
                    "pass skipped level={} index={index} start={:?} tail={:?} points={} refused at {refused_at:?}",
                    level.level,
                    piece[0],
                    tail.map(|t| (t.x, t.y, t.z_chart_depth)),
                    piece.len()
                );
            }
            match refused_at.filter(|at| splits < MAX_PASS_SPLITS && (1..piece.len()).contains(at))
            {
                Some(at) => {
                    splits += 1;
                    // The rest carries on from the last accepted point,
                    // straight past the refused one.
                    if piece.len() - at >= 2 {
                        let mut rest = vec![piece[at - 1]];
                        rest.extend_from_slice(&piece[at + 1..]);
                        pieces.push_front(rest);
                    } else {
                        lost.push(piece[at - 1..].to_vec());
                    }
                    if at >= 2 {
                        pieces.push_front(piece[..at].to_vec());
                    }
                }
                None => lost.push(piece),
            }
        }
        if !cut_any {
            // Reported whole below.
            lost.truncate(lost_before);
            skipped.push(index);
        }
        on_plan = whole;
    }
    if entries.next().is_some() {
        return Err("Level entry order does not match its passes".into());
    }
    let mut missed: Vec<Vec<Point>> = skipped.into_iter().map(|n| passes[n].clone()).collect();
    missed.extend(skipped_orbits);
    missed.extend(lost);
    Ok(Driven {
        passes: accepted,
        missed,
    })
}

/// The final retract, as far as the judge allows it.
pub(super) fn retract(tail: Option<PathPoint>, heights: Heights) -> Option<Vec<PathPoint>> {
    let from = tail?;
    (from.z_chart_depth < heights.above_blank)
        .then(|| vec![at(from.xy(), heights.above_blank, MoveKind::Retract)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::Section;

    fn level() -> Level {
        Level {
            level: 1,
            top: 0.0,
            depth: -5.0,
            tool_radius: 3.0,
            stepover: 2.0,
            max_engagement_rad: 1.0,
            trochoid: false,
            section: Section {
                stock_polylines: Vec::new(),
                removable_polylines: Vec::new(),
                centre_domain_polylines: Vec::new(),
                wall_offset_polylines: Vec::new(),
                protected_polylines: Vec::new(),
            },
        }
    }

    fn heights() -> Heights<'static> {
        Heights {
            blank_top: 0.0,
            above_blank: 3.0,
            rapid_floor: 3.0,
            retract: None,
            feed: None,
            retraction: None,
            rates: Rates {
                rapid: 15000.0,
                travel: 3000.0,
                cut: 1000.0,
                entry: 300.0,
                ramp: 500.0,
            },
            choices: None,
        }
    }

    #[test]
    fn an_outside_arrival_feeds_onto_the_rim_after_clearing_the_blank() {
        // Heat sink, 12 mm cutter. A link all the way to the first cut
        // took a sliver off the rim on the last 2% of the move (#394).
        let model = PostedModel {
            blank_min: [0.0, 0.0, -28.0],
            blank_max: [65.0, 55.0, 0.0],
            cut_feed_mm_min: 3000.0,
            entry_feed_mm_min: 500.0,
            ramp_feed_mm_min: 500.0,
            flute_length_mm: 18.0,
        };
        let start = [-4.03125, 13.73];
        let end = [-3.85, 14.07];
        let level = Level {
            tool_radius: 6.0,
            ..level()
        };
        for retraction in [None, Some(Retraction::Full)] {
            let heights = Heights {
                retraction,
                ..heights()
            };
            let prior = [-8.0, 11.8];
            let mut tail = None;
            let result = super::level(
                &level,
                model,
                vec![vec![[-8.0, 8.0], prior], vec![start, end]],
                vec![],
                vec![None, Some(vec![prior, start])],
                &mut tail,
                heights,
                0,
                &mut |_, path, pass| {
                    if pass == 1 {
                        let (travel, cut) = path.split_at(path.len() - 2);
                        assert!(!travel.is_empty());
                        assert!(travel.iter().all(|point| point.x <= -6.0));
                        assert_eq!(cut[0].kind, MoveKind::Lead);
                        assert_eq!(cut[0].xy(), start);
                        assert_eq!(cut[1].kind, MoveKind::Cut);
                        assert_eq!(cut[1].xy(), end);
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(result.passes, 2);
            assert!(result.missed.is_empty());
        }
        assert_eq!(outside_start([10.0, 5.0], 6.0, model), None);
        assert_eq!(outside_start([-7.0, 5.0], 6.0, model), None);
        let corner = outside_start([-3.0, -4.0], 6.0, model).unwrap();
        assert!((corner[0].hypot(corner[1]) - 6.0 - LINK_MARGIN).abs() < 1e-9);
    }

    /// The first arrival offered from the end of a pass at depth to the
    /// start of the next along a floor route through `waypoints`.
    fn first(waypoints: &[Point]) -> Vec<PathPoint> {
        let from = at([0.0, 0.0], -5.0, MoveKind::Cut);
        let to = *waypoints.last().unwrap();
        arrivals(Some(from), to, -5.0, &level(), heights(), Some(waypoints))
            .into_iter()
            .next()
            .unwrap()
    }

    /// #283: a hop stays down. A floor route longer than a hop goes first
    /// only when it is no slower than the quickest retract: one between
    /// one and two times a retract's seconds, which the old bias of 2 kept
    /// down, now retracts.
    #[test]
    fn roughing_retracts_between_passes_when_staying_down_is_slower() {
        let hop = first(&[[6.0, 0.0]]);
        assert!(
            hop.iter().all(|point| point.z_chart_depth == -5.0),
            "{hop:?}"
        );
        let from = Some(at([0.0, 0.0], -5.0, MoveKind::Cut));
        let rates = heights().rates;
        // Out along X and back to a start half a millimetre away.
        let route = |out: f64| [[out, 0.0], [0.0, 0.5]];
        let ratio = |out: f64| {
            let route = route(out);
            let choice = choose(from, [0.0, 0.5], -5.0, &level(), heights(), Some(&route));
            // The floor route is timed as one blended run.
            let floor = rates.route_seconds(out + out.hypot(0.5));
            let arrived = arrivals(from, [0.0, 0.5], -5.0, &level(), heights(), Some(&route));
            (floor / choice.retract_seconds(rates), arrived)
        };
        let out = (1..400)
            .map(f64::from)
            .find(|&out| (1.2..1.8).contains(&ratio(out).0))
            .expect("a route between one and two retracts long");
        let (_, arrived) = ratio(out);
        assert!(
            arrived[0].iter().any(|point| point.z_chart_depth > -5.0),
            "{:?}",
            arrived[0]
        );
        // Staying low, the same route goes first however long it is.
        let low = Heights {
            retraction: Some(Retraction::Minimum),
            ..heights()
        };
        let arrived = arrivals(from, [0.0, 0.5], -5.0, &level(), low, Some(&route(out)));
        assert!(
            arrived[0].iter().all(|point| point.z_chart_depth == -5.0),
            "{:?}",
            arrived[0]
        );
        // Full retraction never offers it.
        let full = Heights {
            retraction: Some(Retraction::Full),
            ..heights()
        };
        let arrived = arrivals(from, [0.0, 0.5], -5.0, &level(), full, Some(&route(out)));
        assert!(
            arrived
                .iter()
                .all(|path| path.iter().any(|point| point.z_chart_depth > -5.0)),
            "{arrived:?}"
        );
    }

    /// A lift drops through what the level cut at the travel feed and only
    /// the last of the drop at the entry feed.
    #[test]
    fn a_lift_drops_through_cleared_air_at_the_travel_feed() {
        let from = Some(at([0.0, 0.0], -5.0, MoveKind::Cut));
        let arrived = arrivals(from, [40.0, 0.0], -5.0, &level(), heights(), None);
        let lift = &arrived[0];
        let n = lift.len();
        assert_eq!(lift[n - 2].kind, MoveKind::Descent, "{lift:?}");
        assert_eq!(lift[n - 2].z_chart_depth, -5.0 + LAND_MM);
        assert_eq!(lift[n - 1].kind, MoveKind::Link);
        assert_eq!(lift[n - 1].z_chart_depth, -5.0);
        // The descent is timed at the travel feed, not the entry feed.
        let rates = heights().rates;
        let descent = rates.seconds(lift[n - 3], lift[n - 2]);
        let drop = lift[n - 3].z_chart_depth - lift[n - 2].z_chart_depth;
        assert!(descent < run_seconds(drop, rates.entry / 60.0) / 2.0);
    }
}
