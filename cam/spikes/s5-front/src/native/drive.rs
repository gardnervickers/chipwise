//! Connect a level's planned passes by asking the audit about each move.
//!
//! The planner proposes; the judge, which holds the real stock after every
//! accepted leg, decides. Each pass is offered with the cheapest arrival
//! first. A refused arrival is replaced by the next one, down to a full
//! retract. A pass no arrival reaches is skipped and reported.

use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;

use crate::{
    clearance::ClearedColumns,
    plan::{HelixEntry, LINK_MARGIN, LevelGap},
    polygon_flow::{missed_arrival_gaps, takes_skipped_load},
    section::{Level, MoveKind, PathPoint, Point},
};

/// Cutting air beats retracting: a floor route may take this much longer
/// than a retract and still be tried first.
const STAY_DOWN_BIAS: f64 = 2.0;
/// A floor route no longer than this many tool radii is a hop: it is
/// tried first whatever a retract would take.
const HOP_RADII: f64 = 4.0;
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
            MoveKind::Link if b.z_chart_depth < a.z_chart_depth => self.entry,
            MoveKind::Plunge | MoveKind::Ramp => self.entry,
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
pub(super) struct Heights {
    /// Above the blank by the linking clearance.
    pub(super) above_blank: f64,
    /// Rapids across are allowed at or above this.
    pub(super) rapid_floor: f64,
    /// The operation's retract height: no transfer runs below it.
    pub(super) retract: Option<f64>,
    /// The operation's feed height: no rapid descends below it.
    pub(super) feed: Option<f64>,
    /// Every transfer lifts; none stays on the floor.
    pub(super) full_retraction: bool,
    pub(super) rates: Rates,
}

impl Heights {
    fn transfer(self, z: f64) -> f64 {
        self.retract.map_or(z, |retract| z.max(retract))
    }

    fn approach(self, z: f64) -> f64 {
        self.feed.map_or(z, |feed| z.max(feed))
    }
}

pub(super) struct Driven {
    pub(super) passes: usize,
    pub(super) gaps: Vec<LevelGap>,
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
    push(
        at(to, approach.clamp(depth, travel), MoveKind::Rapid),
        &mut path,
    );
    push(at(to, depth, MoveKind::Link), &mut path);
    path
}

/// Ways to bring the tool from `from` to `to` at `depth`, cheapest first.
fn arrivals(
    from: Option<PathPoint>,
    to: Point,
    depth: f64,
    level: &Level,
    heights: Heights,
    stay_down: Option<&[Point]>,
) -> Vec<Vec<PathPoint>> {
    if from.is_some_and(|from| from.xy() == to && from.z_chart_depth == depth) {
        // Already there: the pass carries straight on.
        return vec![Vec::new()];
    }
    let just_above = level.top + LINK_MARGIN;
    let seconds = |path: &[PathPoint]| heights.rates.path_seconds(from, path);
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
    let retract = lifts
        .iter()
        .map(|path| seconds(path))
        .fold(f64::INFINITY, f64::min);
    if from.is_some_and(|from| from.z_chart_depth <= just_above) && !heights.full_retraction {
        // Across just above this level: clear wherever the levels above
        // have been cut away.
        let hop = heights.transfer(just_above);
        lifts.push(lift(from, to, depth, hop, heights.approach(hop), heights));
    }
    lifts.sort_by(|a, b| seconds(a).total_cmp(&seconds(b)));
    lifts.dedup_by(|a, b| {
        a.len() == b.len()
            && a.iter().zip(b.iter()).all(|(a, b)| {
                a.xy() == b.xy() && a.z_chart_depth == b.z_chart_depth && a.kind == b.kind
            })
    });
    // The floor route is measured against a retract, not against a hop
    // just above the level: staying down is preferred to any lift it is
    // not much slower than.
    let floor = stay_down
        .filter(|_| !heights.full_retraction)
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
    if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
        eprintln!(
            "arrival level={} proposed={} floor={} from_depth={:?} floor_s={:?} retract_s={retract:.2}",
            level.level,
            stay_down.is_some(),
            floor.is_some(),
            from.map(|from| from.z_chart_depth == depth),
            floor.as_deref().map(seconds),
        );
    }
    let length = |route: &[PathPoint]| {
        from.into_iter()
            .chain(route.iter().copied())
            .zip(route.iter().copied())
            .map(|(a, b)| (b.x - a.x).hypot(b.y - a.y))
            .sum::<f64>()
    };
    match floor {
        Some(route)
            if length(&route) <= HOP_RADII * level.tool_radius
                || heights.rates.route_seconds(length(&route)) <= STAY_DOWN_BIAS * retract =>
        {
            lifts.insert(0, route);
        }
        Some(route) => lifts.push(route),
        None => {}
    }
    lifts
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

/// Records accepted cutting motion in the planners' view of the stock.
fn commit(from: Option<PathPoint>, path: &[PathPoint], stock: &mut ClearedColumns) {
    let mut previous = from;
    for &point in path {
        if let Some(previous) = previous
            && !matches!(
                point.kind,
                MoveKind::Rapid | MoveKind::Retract | MoveKind::Link
            )
        {
            stock.stamp(previous, point);
        }
        previous = Some(point);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn level(
    level: &Level,
    passes: Vec<Vec<Point>>,
    entries: Vec<HelixEntry>,
    proposed: Vec<Option<Vec<Point>>>,
    stock: &mut ClearedColumns,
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
            for top in [level.top, stock.model.blank_max[2]].map(|z| z + LINK_MARGIN) {
                let descent = helix(&entry.orbit, top, depth)?;
                let start = descent[0];
                let mut refused_descent = false;
                for mut path in
                    arrivals(*tail, start.xy(), start.z_chart_depth, level, heights, None)
                {
                    let arrival = path.len();
                    path.extend_from_slice(&descent[1..]);
                    match offer(*tail, &path, first_pass + accepted) {
                        Ok(()) => {
                            commit(*tail, &path, stock);
                            *tail = path.last().copied();
                            entered = true;
                            break;
                        }
                        Err(refused) if refused >= arrival => {
                            refused_descent = true;
                            break;
                        }
                        Err(_) => {}
                    }
                }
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
            for mut path in arrivals(*tail, piece[0], depth, level, heights, stay_down) {
                let arrival = path.len();
                path.extend(
                    piece[1..]
                        .iter()
                        .map(|&point| at(point, depth, MoveKind::Cut)),
                );
                match offer(*tail, &path, first_pass + accepted) {
                    Ok(()) => {
                        commit(*tail, &path, stock);
                        *tail = path.last().copied();
                        cut_ok = true;
                        break;
                    }
                    // The cut itself was refused: no other arrival changes
                    // that.
                    Err(refused) if refused >= arrival => {
                        refused_at = Some(refused + 1 - arrival);
                        break;
                    }
                    Err(_) => {}
                }
            }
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
        gaps: missed_arrival_gaps(level, stock, &missed),
    })
}

/// The final retract, as far as the judge allows it.
pub(super) fn retract(tail: Option<PathPoint>, heights: Heights) -> Option<Vec<PathPoint>> {
    let from = tail?;
    (from.z_chart_depth < heights.above_blank)
        .then(|| vec![at(from.xy(), heights.above_blank, MoveKind::Retract)])
}
