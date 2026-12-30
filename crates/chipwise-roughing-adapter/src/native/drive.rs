//! Connect a level's planned passes by asking the audit about each move.
//!
//! The planner proposes; the judge, which holds the real stock after every
//! accepted leg, decides. Each pass is offered with the cheapest arrival
//! first. A refused arrival is replaced by the next one, down to a full
//! retract. A pass no arrival reaches is skipped and reported.

use chipwise_cam::engine::spec::heights::Retraction;
use chipwise_camcore::pipeline::{MoveFeeds, PlanError};
use chipwise_geom::{Aabb2, Point2, Point3, Region2};
use chipwise_stockview::{PlaneFrame, Region, StockView};

use crate::{
    section::{HelixEntry, LINK_MARGIN},
    section::{Level, MoveKind, PathPoint, Point},
};

/// Nominal hop height above a level, before accounting for the stock grid.
const HOP_MARGIN: f64 = 0.5;
/// The last of a drop onto the floor, mm, fed at the entry feed. The rest
/// of the drop runs at the cutting feed.
const LAND_MM: f64 = HOP_MARGIN;
/// Two chart points closer than this are the same point.
const SAME_POINT_MM: f64 = 1e-6;
/// The same machine, setup, chart and feeds used to prepare this operation.
#[derive(Clone, Copy)]
pub(super) struct Rates<'a> {
    pub(super) timing: &'a chipwise_camcore::link::TransferTiming,
    pub(super) frame: chipwise_cam::engine::OperationFrame,
    pub(super) feeds: MoveFeeds,
}

impl Rates<'_> {
    /// Price the transformed legs in the selected path mode with the
    /// rotaries held.
    pub(super) fn path_seconds(self, from: Option<PathPoint>, path: &[PathPoint]) -> f64 {
        self.seconds(from, path.iter().copied())
    }

    fn seconds(
        self,
        mut previous: Option<PathPoint>,
        path: impl ExactSizeIterator<Item = PathPoint>,
    ) -> f64 {
        let mut legs = Vec::with_capacity(path.len());
        for b in path {
            if let Some(a) = previous.replace(b)
                && let Some((start, end)) = super::prepared::segment(&self.frame, a, b)
            {
                let (_, feed, _) = super::prepared::motion(self.feeds, b.kind);
                legs.push((start.to_array(), end.to_array(), feed));
            }
        }
        if legs.is_empty() {
            return 0.;
        }
        self.timing.seconds(&legs, self.feeds.cut)
    }
}

/// The heights travel may use, in chart depth.
#[derive(Clone, Copy)]
pub(super) struct Heights<'a> {
    /// Increasing shelf stops and the actual top of the cutting schedule.
    pub(super) stops: &'a [f64],
    /// Top of the blank.
    pub(super) blank_top: f64,
    /// Above the blank by the linking clearance.
    pub(super) above_blank: f64,
    /// Reserve for thin stock at the level top between sampled rays.
    pub(super) travel_clearance: f64,
    /// Rapids across are allowed at or above this.
    pub(super) rapid_floor: f64,
    /// The requested minimum level for full withdrawals and first approach.
    pub(super) clearance: Option<f64>,
    /// The operation's retract height: no transfer runs below it.
    pub(super) retract: Option<f64>,
    /// The operation's feed height: no rapid descends below it.
    pub(super) feed: Option<f64>,
    /// Full: every transfer lifts. Minimum: a floor route goes first
    /// within the distance limit, then the lowest lift. Unset: the quickest way first.
    pub(super) retraction: Option<Retraction>,
    /// Maximum lateral travel below a full transfer, measured along the route.
    pub(super) stay_down_limit: Option<f64>,
    /// Fresh entries only from outside the stock: no helix, and every way
    /// down onto a level lands outside the stock's footprint on it
    /// ([outside_footprint]). Staying on the floor is not an entry.
    pub(super) outside_only: bool,
    /// Maximum descent from the cutting plane, in radians.
    pub(super) ramp_angle: f64,
    /// Combined tessellation and output budget in mm.
    pub(super) entry_error: f64,
    /// Maximum posting displacement per endpoint of a straight entry.
    pub(super) post_error: f64,
    pub(super) rates: Rates<'a>,
}

impl Heights<'_> {
    fn full_retraction(self) -> bool {
        self.retraction == Some(Retraction::Full)
    }

    fn permits_low(self, distance: f64) -> bool {
        !self.full_retraction() && self.stay_down_limit.is_none_or(|limit| distance <= limit)
    }

    /// Price the anchored transition in the operation frame. A prohibited
    /// floor route is replaced by a lift between its actual release and
    /// approach points. Changing an unused feed must not move either point.
    /// The stock judge checks the actual alternatives later in planning.
    pub(super) fn level_seconds(
        self,
        level: &Level,
        points: &[Point],
        link: std::ops::Range<usize>,
    ) -> f64 {
        let depth = level.depth;
        if !link.is_empty()
            && !self.permits_low(route_length(points[link.start..=link.end].iter().copied()))
        {
            let start = at(points[link.start], depth, MoveKind::Cut);
            let options = choose(Some(start), points[link.end], depth, level, self, None);
            let lift = options.candidate(options.order(self.rates)[0]);
            let cut = |&p| at(p, depth, MoveKind::Cut);
            let mut path = Vec::with_capacity(points.len() - link.len() + lift.len());
            path.extend(points[..=link.start].iter().map(cut));
            path.extend_from_slice(lift);
            path.extend(points[link.end + 1..].iter().map(cut));
            return self.rates.path_seconds(None, &path);
        }
        self.rates.seconds(
            None,
            points.iter().enumerate().map(|(i, &p)| {
                let kind = if i > 0 && link.contains(&(i - 1)) {
                    MoveKind::StayDown
                } else {
                    MoveKind::Cut
                };
                at(p, depth, kind)
            }),
        )
    }

    fn transfer(self, z: f64) -> f64 {
        self.retract.map_or(z, |retract| z.max(retract))
    }

    fn full_height(self) -> f64 {
        self.transfer(self.clearance.map_or(self.above_blank, |clearance| {
            self.above_blank.max(clearance)
        }))
    }

    fn approach(self, z: f64) -> f64 {
        self.feed.map_or(z, |feed| z.max(feed))
    }
}

pub(super) struct Driven {
    pub(super) passes: usize,
    /// Passes and entries withheld or refused by the judge.
    pub(super) missed: Vec<Vec<Point>>,
    /// Helix entries and passes left because outside-only entry
    /// held back their way in.
    pub(super) withheld: usize,
    /// Stock refusals on entries or cuts no alternative could deliver.
    /// This evidence concerns the attempted motion, not measured leftovers.
    pub(super) blocked: Vec<PlanError>,
}

/// Whether a fresh descent may land at `at` under outside-only entry:
/// outside every outer boundary of the stock's footprint on the level, where
/// the column is air open to the outside. A hole, however open above, is
/// not outside; nor is anywhere when the footprint could not be read.
fn outside_footprint(footprint: Option<&Region2>, at: Point) -> bool {
    let at = Point2::from_array(at);
    footprint.is_some_and(|footprint| {
        footprint.components().iter().all(|component| {
            let outer = &component.outer;
            !outer.bounds().expanded(LINK_MARGIN).contains_point(at)
                || (outer.winding_number(at) == 0
                    && outer.closest_point(at).distance(at) > LINK_MARGIN)
        })
    })
}

/// The footprint of the stock standing above `frame`'s plane, grown by two
/// sampling pitches so that a wall thinner than the samples still closes
/// what it encloses. One read of the whole plane.
pub(super) fn stock_footprint(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    pitch: f64,
) -> Option<Region2> {
    let section = stock.section_above(frame, None, pitch).ok()?;
    if section.region.components().is_empty() {
        return Some(Region2::default());
    }
    let options = chipwise_geom::OffsetOptions {
        tolerance_mm: (0.1 * pitch).clamp(1e-7, 0.01),
    };
    let grown = section.region.offset(2.0 * pitch, options).ok()?;
    Some(grown.region)
}

pub(super) struct Declined {
    pub(super) point: usize,
    pub(super) stock: Option<Box<PlanError>>,
}

fn cutter_boundary(error: &PlanError) -> bool {
    use chipwise_camcore::pipeline::{LinkRefusal, StockMotionFailure};
    use chipwise_stockview::{Component, proof::Reason};
    matches!(
        error.link_refusal,
        Some(LinkRefusal::StockMotion {
            leg: Some((_, 0)),
            failure: StockMotionFailure::Unresolved {
                component: Some(Component::Cutter),
                reason: Reason::Boundary,
            }
        })
    )
}

impl From<usize> for Declined {
    fn from(point: usize) -> Self {
        Self { point, stock: None }
    }
}

/// Offers `path`, which starts where the tool is, and reports the index of
/// the first refused point on refusal. Accepted motion is kept.
pub(super) type Offer<'a, J> =
    dyn FnMut(&mut J, Option<PathPoint>, &[PathPoint], usize) -> Result<(), Declined> + 'a;

fn at([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
        centre: None,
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
    // The prepared audit checks fed travel below the global rapid plane.
    // An authored retract sets a minimum level, without certifying a rapid.
    let across = if travel >= heights.rapid_floor {
        MoveKind::Rapid
    } else {
        MoveKind::Crossing
    };
    push(at(to, travel, across), &mut path);
    let approach = approach.clamp(depth, travel);
    push(at(to, approach, MoveKind::Rapid), &mut path);
    // Through what this level has cut at the cutting feed, and onto the
    // floor at the entry feed. The judge refuses either if it meets stock.
    if approach > depth + LAND_MM {
        push(at(to, depth + LAND_MM, MoveKind::Descent), &mut path);
    }
    push(at(to, depth, MoveKind::Landing), &mut path);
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

fn same_xy(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) <= SAME_POINT_MM
}

/// Horizontal length along each chord, in the cutting plane.
fn route_length(mut points: impl Iterator<Item = Point>) -> f64 {
    let Some(mut a) = points.next() else {
        return 0.;
    };
    points
        .map(|b| {
            let length = chipwise_trig::hypot(b[0] - a[0], b[1] - a[1]);
            a = b;
            length
        })
        .sum()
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
            tight: Vec::new(),
        };
    }
    let just_above = level.top + HOP_MARGIN.max(heights.travel_clearance);
    let mut lifts: Vec<Vec<PathPoint>> = Vec::new();
    let full_height = heights.full_height();
    let mut travels = vec![full_height];
    if heights.rapid_floor > full_height {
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
    // A hop travels straight across. A floor return can wrap around
    // material, so price its actual polyline against the same limit below.
    let short_crossing =
        from.is_some_and(|p| heights.permits_low(chipwise_trig::hypot(p.x - to[0], p.y - to[1])));
    if let Some(previous) = from
        && short_crossing
    {
        // The local hop may run into a higher terrace. Try the nearest
        // shelf above both endpoints and the top of the scheduled stock
        // before resorting to a full return. Bound the alternatives even
        // on a part with thousands of levels. Every leg still needs proof.
        let reserve = HOP_MARGIN.max(heights.travel_clearance);
        let start = heights
            .stops
            .partition_point(|&z| z <= level.top || z + reserve < previous.z_chart_depth);
        let upper = &heights.stops[start..];
        for surface in [
            Some(level.top),
            upper.first().copied(),
            upper.last().copied(),
        ]
        .into_iter()
        .flatten()
        {
            let hop = heights.transfer(surface + reserve);
            if hop < previous.z_chart_depth || hop >= heights.transfer(heights.above_blank) {
                continue;
            }
            let way = lift(from, to, depth, hop, heights.approach(hop), heights);
            if !lifts.iter().any(|other| same_way(other, &way)) {
                lifts.push(way);
            }
        }
    }
    let floor = stay_down
        .filter(|_| !heights.full_retraction())
        .zip(from)
        // The route ends at the pass start to rounding; it is made to end
        // exactly there.
        .filter(|(route, from)| {
            from.z_chart_depth == depth && route.last().is_some_and(|end| same_xy(*end, to))
        })
        .map(|(route, _)| {
            let mut path: Vec<_> = route
                .iter()
                .map(|&point| at(point, depth, MoveKind::StayDown))
                .collect();
            if let Some(last) = path.last_mut() {
                *last = at(to, depth, MoveKind::StayDown);
            }
            path
        });
    let floor = floor.filter(|route| {
        heights.permits_low(route_length(from.iter().chain(route).map(|p| p.xy())))
    });
    let choice = Choice {
        from,
        lifts,
        retracts,
        floor,
        stay_low: short_crossing && heights.retraction == Some(Retraction::Minimum),
        tight: Vec::new(),
    };
    if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
        let seconds = |path: &[PathPoint]| heights.rates.path_seconds(from, path);
        eprintln!(
            "arrival level={} proposed={} floor={} from_depth={:?} floor_s={:?} retract_s={:.2}",
            level.level,
            stay_down.is_some(),
            choice.floor.is_some(),
            from.map(|from| from.z_chart_depth == depth),
            choice.floor.as_deref().map(seconds),
            choice.retract_seconds(heights.rates),
        );
    }
    choice
}

/// Candidate arrivals at a pass start, ranked by the current feeds.
struct Choice {
    from: Option<PathPoint>,
    /// Lifts over the stock, the first `retracts` of them full retracts.
    lifts: Vec<Vec<PathPoint>>,
    retracts: usize,
    /// The requested floor route, when the policy permits it.
    floor: Option<Vec<PathPoint>>,
    /// Stay low: the floor route, then hops, go first whatever they take.
    stay_low: bool,
    /// Lifts whose turn onto or off the crossing might dip into stock.
    tight: Vec<usize>,
}

impl Choice {
    /// A clear horizontal crossing need not have room for the controller
    /// to round either corner. Prefer ways with room, but keep every
    /// candidate for the normal audit. The post checks the actual corners
    /// after lowering, including those at the adjoining cuts.
    fn prefer_room(&mut self, rates: Rates<'_>, clear: impl Fn(Point3, Point3) -> bool) {
        let Some(from) = self.from else { return };
        for (index, lift) in self.lifts.iter().enumerate() {
            let [up, across, down, ..] = lift.as_slice() else {
                continue;
            };
            if up.kind != MoveKind::Retract || up.z_chart_depth != across.z_chart_depth {
                continue;
            }
            let Some((start, end)) = super::prepared::segment(&rates.frame, *up, *across) else {
                continue;
            };
            let width = start.distance(end);
            for (lower, over, other) in [(from, *up, end), (*down, *across, start)] {
                let Some((foot, top)) = super::prepared::segment(&rates.frame, lower, over) else {
                    continue;
                };
                let rise = foot.distance(top);
                let inset = rates.timing.right_angle_setback(width.min(rise));
                if inset > 0.0
                    && !clear(top.lerp(foot, inset / rise), top.lerp(other, inset / width))
                {
                    self.tight.push(index);
                    break;
                }
            }
        }
    }

    fn candidate(&self, index: usize) -> &[PathPoint] {
        match self.lifts.get(index) {
            Some(lift) => lift,
            None => self.floor.as_deref().expect("the floor route"),
        }
    }

    fn retract_seconds(&self, rates: Rates<'_>) -> f64 {
        self.lifts[..self.retracts]
            .iter()
            .map(|path| rates.path_seconds(self.from, path))
            .fold(f64::INFINITY, f64::min)
    }

    /// Rank all alternatives together. A refused fast way must not push
    /// the next best floor route behind every lift.
    /// Stay low prefers the floor, then the lowest
    /// proven crossing. Break time ties in favour of less vertical travel.
    fn order(&self, rates: Rates<'_>) -> Vec<usize> {
        let floor = self.lifts.len();
        let mut order: Vec<usize> = (0..floor + usize::from(self.floor.is_some())).collect();
        let costs: Vec<_> = order
            .iter()
            .map(|&index| {
                let path = self.candidate(index);
                let top = path
                    .iter()
                    .map(|pt| pt.z_chart_depth)
                    .fold(f64::NEG_INFINITY, f64::max);
                let preferred = index == floor && self.stay_low;
                let seconds = if preferred {
                    0.
                } else {
                    rates.path_seconds(self.from, path)
                };
                (preferred, top, seconds)
            })
            .collect();
        order.sort_by(|&a, &b| {
            let (first_a, top_a, time_a) = costs[a];
            let (first_b, top_b, time_b) = costs[b];
            let height = top_a.total_cmp(&top_b);
            let time = time_a.total_cmp(&time_b);
            self.tight
                .contains(&a)
                .cmp(&self.tight.contains(&b))
                .then(first_b.cmp(&first_a))
                .then(if self.stay_low {
                    height.then(time)
                } else {
                    time.then(height)
                })
        });
        order.dedup_by(|a, b| same_way(self.candidate(*a), self.candidate(*b)));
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
fn helix(orbit: &[Point], top: f64, depth: f64, ramp_angle: f64) -> Result<Vec<PathPoint>, String> {
    if orbit.len() < 4
        || orbit.first() != orbit.last()
        || orbit.iter().flatten().any(|x| !x.is_finite())
        || orbit.windows(2).any(|edge| edge[0] == edge[1])
    {
        return Err("Invalid pocket entry orbit".into());
    }
    let length =
        |edge: &[Point]| chipwise_trig::hypot(edge[1][0] - edge[0][0], edge[1][1] - edge[0][1]);
    let run = (top - depth) / chipwise_trig::tan(ramp_angle);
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

/// Return the checked polygon and, when representable, the same entry
/// as turns. A chord with sagitta <= error spans at most 2a, so its run
/// is at least sin(a)/a of the angular run. Reserve that loss in case a
/// later lowering must use lines. If the longer ramp would exceed the
/// motion budget, keep the original polygon at its own angle limit.
fn entry_paths(
    entry: &HelixEntry,
    top: f64,
    depth: f64,
    heights: Heights<'_>,
) -> Result<(Vec<PathPoint>, Option<Vec<PathPoint>>), String> {
    if let Some(circle) = entry.circle {
        let a = chipwise_trig::acos(1. - heights.entry_error / circle.radius);
        let slope = chipwise_trig::tan(heights.ramp_angle);
        let angle = if a > 0. {
            chipwise_trig::atan(slope * chipwise_trig::sin(a) / a)
        } else {
            heights.ramp_angle
        };
        if let Ok(path) = helix(&entry.orbit, top, depth, angle) {
            let turns = circular_ramp(circle.centre, entry.orbit.len() - 1, &path);
            return Ok((path, Some(turns)));
        }
    }
    Ok((helix(&entry.orbit, top, depth, heights.ramp_angle)?, None))
}

/// Keep the source orbit's approach, pitch and landing stations. Advancing
/// between two of them on the circle is at least as long as following the
/// inscribed chords, so the same rise still respects the ramp angle.
/// Balance the spans (at most half a turn) to avoid coincident endpoints
/// or a short sliver at the seam. The floor lap has zero rise.
fn circular_ramp(centre: Point, lap: usize, path: &[PathPoint]) -> Vec<PathPoint> {
    let landing = path.len() - 1 - lap;
    let spans = landing.div_ceil(lap / 2);
    let mut turns = Vec::with_capacity(spans + 2);
    let mut push = |index: usize| {
        turns.push(PathPoint {
            centre: Some(centre),
            ..path[index]
        });
    };
    for span in 1..=spans {
        push(landing * span / spans);
    }
    push(landing + lap / 2);
    push(landing + lap);
    turns
}

/// The centre of a helix orbit and how far from it the tool reaches on the
/// way round, or `None` for an orbit with no finite point.
fn footprint(orbit: &[Point], tool_radius: f64) -> Option<(Point, f64)> {
    // The last point closes the turn on the first.
    let (_, points) = orbit.split_last()?;
    let n = points.len() as f64;
    let centre = [
        points.iter().map(|p| p[0]).sum::<f64>() / n,
        points.iter().map(|p| p[1]).sum::<f64>() / n,
    ];
    let orbit = points
        .iter()
        .map(|p| chipwise_trig::hypot(p[0] - centre[0], p[1] - centre[1]))
        .fold(0.0, f64::max);
    let reach = orbit + tool_radius;
    (centre.iter().all(|x| x.is_finite()) && reach.is_finite()).then_some((centre, reach))
}

/// The lowest chart depth in `[low, high]`, to within `pitch`, from which
/// up to `high` `stock` proves a cylinder `reach` and a `pitch` round
/// `centre` empty; `high` when it proves no part of it empty. `lift` puts
/// a chart point at a depth in the part; on the adapter's planar,
/// uniform-metric charts the column is straight and chart distances are
/// the part's.
pub(super) fn clear_above(
    stock: &dyn StockView,
    lift: impl Fn(Point, f64) -> Option<Point3>,
    centre: Point,
    reach: f64,
    pitch: f64,
    [low, high]: [f64; 2],
) -> f64 {
    let clear = |depth: f64| {
        let (Some(start), Some(end)) = (lift(centre, depth), lift(centre, high)) else {
            return false;
        };
        let column = Region::Cylinder {
            start,
            end,
            radius: reach + pitch,
        };
        stock.proves_clear(&column, 0.0)
    };
    if !(low < high && low.is_finite() && high.is_finite() && pitch > 0.0) {
        return high;
    }
    if clear(low) {
        return low;
    }
    let (mut below, mut above) = (low, high);
    while above - below > pitch {
        let mid = 0.5 * (below + above);
        // Too close for the floats to part: as near as can be told.
        if !(below < mid && mid < above) {
            break;
        }
        if clear(mid) {
            above = mid;
        } else {
            below = mid;
        }
    }
    above
}

/// Offer the descent, unloaded lateral approach and complete first pass as
/// one unit. The judge can reject any leg without committing the approach.
pub(super) fn enter(
    site: Point,
    level: &Level,
    heights: Heights,
    cut: &[Point],
    mut offer: impl FnMut(&[PathPoint]) -> Result<(), usize>,
) -> Result<PathPoint, &'static str> {
    let depth = level.depth;
    let choice = choose(None, site, depth, level, heights, None);
    let mut why = "The assembly could not descend here.";
    for way in choice.order(heights.rates) {
        let mut path = choice.candidate(way).to_vec();
        let descent = path.len();
        if site != cut[0] {
            path.push(at(cut[0], depth, MoveKind::Crossing));
        }
        let arrival = path.len();
        path.extend(cut[1..].iter().map(|&p| at(p, depth, MoveKind::Cut)));
        match offer(&path) {
            Ok(()) => return Ok(*path.last().unwrap()),
            Err(i) if i >= arrival => {
                return Err("The first cutting pass failed the assembly or stock check.");
            }
            Err(i) if i >= descent => why = "The assembly could not reach the first cut at depth.",
            Err(_) => {}
        }
    }
    Err(why)
}

/// `clear_above` gives the lowest depth with a proven empty column up to
/// the top of the range, or that top if the proof fails.
/// `read_footprint` reads the judge's stock at the level for outside-only
/// entry ([stock_footprint]).
#[allow(clippy::too_many_arguments)]
pub(super) fn level<J: ?Sized>(
    level: &Level,
    lead_ins: &[Vec<Point>],
    judge: &mut J,
    abandoned: impl Fn() -> bool,
    room: impl Fn(&J, Point3, Point3) -> bool,
    clear_above: impl Fn(&J, Point, f64, [f64; 2]) -> f64,
    read_footprint: impl Fn(&J) -> Option<Region2>,
    passes: Vec<Vec<Point>>,
    entries: Vec<HelixEntry>,
    proposed: Vec<Option<Vec<Point>>>,
    tail: &mut Option<PathPoint>,
    heights: Heights,
    first_pass: usize,
    first_accepted: bool,
    offer: &mut Offer<'_, J>,
) -> Result<Driven, String> {
    // A stopped judge has no answer. Leave the whole schedule unaccepted.
    let check = || {
        if abandoned() {
            Err("Roughing level cancelled".to_owned())
        } else {
            Ok(())
        }
    };
    let mut blocked = Vec::new();
    let mut try_offer =
        |judge: &mut J, from, path: &[PathPoint], pass, refusal: &mut Option<Box<PlanError>>| {
            check()?;
            let answer = offer(judge, from, path, pass).map_err(|failure| {
                if refusal.is_none() {
                    *refusal = failure.stock;
                }
                failure.point
            });
            check()?;
            Ok::<_, String>(answer)
        };
    let depth = level.depth;
    let mut entries = entries.into_iter().peekable();
    let mut accepted = usize::from(first_accepted);
    let mut missed = Vec::new();
    let mut skipped_orbits: Vec<Vec<Point>> = Vec::new();
    // Engagement assumes every earlier sweep. After a refusal
    // only continue where even the bounding boxes of the cutter sweeps are
    // disjoint. Propagate that restriction through every omitted successor,
    // including entries. A fresh level starts from the judge's actual stock.
    let mut unproved = Aabb2::empty();
    let envelope = |path: &[Point]| {
        Aabb2::from_points(path.iter().copied().map(Point2::from_array))
            .expanded(level.tool_radius + crate::tolerance::POSTED_TOLERANCE_MM)
    };
    // Whether the tool stands where the planner's own route to the next
    // pass begins.
    let mut on_plan = first_accepted;
    // Outside only, the stock's footprint on the level, read at the first
    // descent: the stock only shrinks after, so it stays conservative.
    let mut level_footprint: Option<Option<Region2>> = None;
    let mut withheld = 0;
    // A terminal entry can follow the last pass.
    for (index, cut) in passes.into_iter().map(Some).chain([None]).enumerate() {
        check()?;
        if first_accepted && index == 0 {
            // The opening and this complete pass were accepted together.
            debug_assert!(cut.is_some() && entries.peek().is_none_or(|e| e.before_pass > 0));
            continue;
        }
        while let Some(entry) = entries.next_if(|entry| entry.before_pass == index) {
            check()?;
            on_plan = false;
            let sweep =
                envelope(&entry.orbit).expanded(entry.circle.map_or(0., |_| heights.entry_error));
            if !unproved.is_empty() && unproved.intersects(&sweep) {
                unproved = unproved.union(&sweep);
                skipped_orbits.push(entry.orbit);
                continue;
            }
            let mut refusal = None;
            let mut entered = false;
            // Start just above the stock the helix can meet: where the live
            // stock proves the tool's whole sweep round the orbit empty
            // above some depth, a helix from higher up only cuts air at
            // the ramp feed (#250). The arrival drops to that start at the
            // travel feed, and the judge still decides it. Else start just
            // above this level where the levels above opened the pocket,
            // else from above the blank. Each higher start is tried
            // whenever the lower one is refused, its arrival as well as its
            // descent: stock the levels above left standing, too thin for
            // their sections to show, can block every way down to the lower
            // start, and the helix from above cuts it (#531).
            // An orbit with no footprint asks nothing; the helix refuses it.
            let extent = entry
                .circle
                .map(|circle| {
                    (
                        circle.centre,
                        circle.radius + level.tool_radius + heights.entry_error,
                    )
                })
                .or_else(|| footprint(&entry.orbit, level.tool_radius));
            let clear = extent.map_or(level.top, |(centre, reach)| {
                clear_above(judge, centre, reach, [depth, level.top])
            });
            if heights.outside_only {
                // No helix. Where the live stock proves the orbit's sweep
                // already empty down to this level, the next pass is left
                // to its own arrival. Else the orbit, and every pass taking
                // its load, is left.
                if clear > depth {
                    unproved = unproved.union(&sweep);
                    skipped_orbits.push(entry.orbit);
                    withheld += 1;
                }
                continue;
            }
            let mut tops: Vec<f64> = Vec::with_capacity(3);
            for top in [clear.max(depth), level.top, heights.blank_top] {
                if tops.last().is_none_or(|&last| top > last) {
                    tops.push(top);
                }
            }
            for top in tops.into_iter().map(|z| z + LINK_MARGIN) {
                let (descent, turns) = entry_paths(&entry, top, depth, heights)?;
                let start = descent[0];
                let mut choice =
                    choose(*tail, start.xy(), start.z_chart_depth, level, heights, None);
                choice.prefer_room(heights.rates, |a, b| room(judge, a, b));
                for way in choice.order(heights.rates) {
                    let mut path = choice.candidate(way).to_vec();
                    let arrival = path.len();
                    path.extend_from_slice(turns.as_deref().unwrap_or(&descent[1..]));
                    let mut answer =
                        try_offer(judge, *tail, &path, first_pass + accepted, &mut refusal)?;
                    if turns.is_some() && answer.is_err_and(|refused| refused >= arrival) {
                        // A refused offer advances no stock. Retry the whole
                        // arrival and chord ramp against the same prefix.
                        path.truncate(arrival);
                        path.extend_from_slice(&descent[1..]);
                        answer =
                            try_offer(judge, *tail, &path, first_pass + accepted, &mut refusal)?;
                    }
                    match answer {
                        Ok(()) => {
                            *tail = path.last().copied();
                            entered = true;
                            break;
                        }
                        // The descent itself was refused: no other arrival
                        // to this start changes that.
                        Err(refused) if refused >= arrival => {
                            break;
                        }
                        Err(_) => {}
                    }
                }
                if entered {
                    break;
                }
            }
            if entered {
                accepted += 1;
                on_plan = true;
            } else {
                if let Some(error) = refusal {
                    blocked.push(*error);
                }
                unproved = unproved.union(&sweep);
                skipped_orbits.push(entry.orbit);
            }
        }
        let Some(cut) = cut else { break };
        if cut.len() < 2 || cut.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("Invalid level {} removing chord", level.level));
        }
        if !unproved.is_empty() && unproved.intersects(&envelope(&cut)) {
            unproved = unproved.union(&envelope(&cut));
            missed.push(cut);
            on_plan = false;
            continue;
        }
        let stay_down = proposed
            .get(index)
            .and_then(|route| route.as_deref())
            .filter(|_| on_plan);
        let mut refusal = None;
        let mut admitted = None;
        let backups = lead_ins.get(index).into_iter().flatten().copied();
        on_plan = false;
        // Retain the preferred arrival and every ordinary alternative.
        // Require the entire original prefix for a new approach stroke.
        // Only generated backup lifts change rank. A blocked terminal
        // descent can repeat under several transfer heights. Try a distinct
        // landing before those repeats, retaining the original order of each
        // group. No answer is reused. Rebuild and check each retry from
        // the unchanged accepted tail, including the original full pass.
        let mut starts = Some(std::iter::once(cut[0]).chain(backups).enumerate());
        let mut deferred = std::collections::VecDeque::new();
        'arrival: while let Some((attempt, start, retry)) = starts
            .as_mut()
            .and_then(Iterator::next)
            .map(|(i, start)| (i, start, None))
            .or_else(|| {
                deferred
                    .pop_front()
                    .map(|(i, start, way)| (i, start, Some(way)))
            })
        {
            let direct = attempt == 0;
            if !direct
                && (refusal.is_none()
                    || heights.outside_only
                    || tail.is_none()
                    || !unproved.is_empty())
            {
                break;
            }
            let floor = stay_down.filter(|_| direct);
            let rise = if direct {
                0.
            } else {
                let run = chipwise_trig::hypot(start[0] - cut[0][0], start[1] - cut[0][1]);
                let guard = 2. * heights.post_error;
                // Protect both ends of a new straight entry against
                // rounding in both the plane and the axial direction.
                let drop = (run - guard) * chipwise_trig::tan(heights.ramp_angle) - guard;
                drop.max(0.).min(LAND_MM).min(level.stepdown())
            };
            let mut choice = choose(*tail, start, depth + rise, level, heights, floor);
            let ways = if let Some(way) = retry {
                vec![way]
            } else {
                choice.prefer_room(heights.rates, |a, b| room(judge, a, b));
                choice.order(heights.rates)
            };
            let mut blocked_height = None;
            for way in ways {
                let mut path = choice.candidate(way).to_vec();
                // Inside one choice the site, destination depth, feed,
                // axis and prefix are fixed. Only the top of the final
                // straight plunge may differ. Compare it exactly.
                let landing = match path.as_slice() {
                    [.., from, to]
                        if !direct
                            && retry.is_none()
                            && heights.clearance.is_none()
                            && heights.feed.is_none()
                            && heights.retract.is_none()
                            && heights.retraction.is_none()
                            && to.kind == MoveKind::Landing
                            && from.xy() == to.xy() =>
                    {
                        Some(from.z_chart_depth.to_bits())
                    }
                    _ => None,
                };
                if landing.is_some() && landing == blocked_height {
                    deferred.push_back((attempt, start, way));
                    continue;
                }
                if heights.outside_only
                    && path.iter().any(|point| point.z_chart_depth > depth)
                    && !*admitted.get_or_insert_with(|| {
                        let read = level_footprint.get_or_insert_with(|| read_footprint(judge));
                        outside_footprint(read.as_ref(), start)
                    })
                {
                    continue;
                }
                // An alternative cuts laterally *to* the original anchor.
                // No descent or transfer gains permission to remove stock.
                let arrival = path.len();
                let original = arrival + usize::from(!direct);
                if !direct {
                    let kind = if rise > 0. {
                        MoveKind::Ramp
                    } else {
                        MoveKind::Cut
                    };
                    path.push(at(cut[0], depth, kind));
                }
                path.extend(
                    cut[1..]
                        .iter()
                        .map(|&point| at(point, depth, MoveKind::Cut)),
                );
                let mut current = None;
                let answer = try_offer(judge, *tail, &path, first_pass + accepted, &mut current)?;
                if let Err(i) = answer
                    && i.checked_add(1) == Some(arrival)
                    && current.as_deref().is_some_and(cutter_boundary)
                {
                    blocked_height = landing;
                }
                if refusal.is_none() {
                    refusal = current;
                }
                match answer {
                    Ok(()) => {
                        *tail = path.last().copied();
                        accepted += 1;
                        on_plan = true;
                        break 'arrival;
                    }
                    Err(refused) if refused >= original => {
                        // A cut failure still ends the search for new
                        // starts. Do not lose an earlier postponed lift.
                        if retry.is_some() {
                            break 'arrival;
                        }
                        starts = None;
                        break;
                    }
                    Err(refused) if refused >= arrival => {
                        if retry.is_some() {
                            deferred.retain(|(i, _, _)| *i != attempt);
                        }
                        break;
                    }
                    Err(_) => {}
                }
            }
        }
        if !on_plan {
            if let Some(error) = refusal {
                blocked.push(*error);
            }
            unproved = unproved.union(&envelope(&cut));
            missed.push(cut);
            if admitted == Some(false) {
                withheld += 1;
            }
        }
    }
    check()?;
    if entries.next().is_some() {
        return Err("Level entry order does not match its passes".into());
    }
    missed.extend(skipped_orbits);
    Ok(Driven {
        passes: accepted,
        missed,
        withheld,
        blocked,
    })
}

/// The final retract, as far as the judge allows it.
pub(super) fn retract(tail: Option<PathPoint>, heights: Heights) -> Option<Vec<PathPoint>> {
    let from = tail?;
    let full_height = heights.full_height();
    (from.z_chart_depth < full_height).then(|| vec![at(from.xy(), full_height, MoveKind::Retract)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::Section;
    use chipwise_geom::{Aabb3, Point3, Unit3};
    use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;
    use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};

    #[test]
    fn helix_takes_whole_chords_within_the_angle_and_keeps_its_floor_lap() {
        let orbit = [[0., 0.], [2., 0.], [2., 1.], [0., 1.], [0., 0.]];
        // A 7.5 mm run needs the final 1 + 2 mm chords in addition to a full lap.
        let angle = chipwise_trig::atan(1.0 / 7.5);
        let path = helix(&orbit, 1., 0., angle).unwrap();
        assert_eq!(path.len(), 1 + 6 + 4);
        assert_eq!(path[0].z_chart_depth, 1.);
        for edge in path[..=6].windows(2) {
            let run = chipwise_trig::hypot(edge[1].x - edge[0].x, edge[1].y - edge[0].y);
            let drop = edge[0].z_chart_depth - edge[1].z_chart_depth;
            assert!((drop / run - 1. / 9.).abs() < 1e-12);
        }
        for (point, xy) in path[6..].iter().zip(orbit) {
            assert_eq!(point.xy(), xy);
            assert_eq!(point.z_chart_depth, 0.);
        }
        assert!(helix(&orbit, 1., 0., 1e-6).unwrap_err().contains("budget"));
    }

    fn plane(z: f64) -> PlaneFrame {
        PlaneFrame::from_axes(Point3::new(0.0, 0.0, z), Unit3::X, Unit3::Y, 1e-8).unwrap()
    }

    fn level() -> Level {
        Level {
            level: 1,
            top: 0.0,
            depth: -5.0,
            tool_radius: 3.0,
            stepover: 2.0,
            max_engagement_rad: 1.0,
            section: Section {
                stock_polylines: Vec::new(),
                removable_polylines: Vec::new(),
                centre_domain_polylines: Vec::new(),
                wall_offset_polylines: Vec::new(),
                protected_polylines: Vec::new(),
            },
        }
    }

    fn timer(rapid: f64) -> chipwise_camcore::link::TransferTiming {
        let mut source = chipwise_kinematics::profiles::named("xyz")
            .unwrap()
            .machine()
            .clone();
        source.max_rapid_mm_min = Some(rapid);
        // Acceleration-limited for the analytical crossover tests below.
        source.max_jerk_mm_s3 = None;
        chipwise_camcore::link::TransferTiming::held(
            chipwise_kinematics::MachineModel::from_machine(&source).unwrap(),
            chipwise_kinematics::Setup::default(),
            Unit3::Z,
            true,
        )
    }

    fn heights() -> Heights<'static> {
        static CLOCK: std::sync::OnceLock<chipwise_camcore::link::TransferTiming> =
            std::sync::OnceLock::new();
        Heights {
            stops: &[],
            blank_top: 0.0,
            above_blank: 3.0,
            travel_clearance: 0.0,
            rapid_floor: 3.0,
            clearance: None,
            retract: None,
            feed: None,
            retraction: None,
            stay_down_limit: None,
            outside_only: false,
            ramp_angle: DEFAULT_RAMP_ANGLE,
            entry_error: 0.04,
            post_error: 0.01,
            rates: Rates {
                timing: CLOCK.get_or_init(|| timer(15000.)),
                frame: chipwise_cam::engine::OperationFrame {
                    frame: plane(0.),
                    axis: Unit3::Z,
                },
                feeds: MoveFeeds {
                    cut: 1000.,
                    lead: 1000.,
                    plunge: 300.,
                    ramp: 500.,
                    link: 3000.,
                    retract: 1000.,
                    rapid: None,
                },
            },
        }
    }

    fn blocked(point: usize) -> super::Declined {
        use chipwise_camcore::pipeline::{
            LinkRefusal, PlanError, PlanErrorKind, Stage, StockMotionFailure,
        };
        let mut error = PlanError::new(
            &chipwise_toolpath::OpId("level".into()),
            Stage::Linking,
            None,
            PlanErrorKind::CollisionUnresolved,
            "Unresolved stock movement",
        );
        error.link_refusal = Some(LinkRefusal::StockMotion {
            leg: Some((point, 0)),
            failure: StockMotionFailure::Unresolved {
                component: Some(chipwise_stockview::Component::Cutter),
                reason: chipwise_stockview::proof::Reason::Boundary,
            },
        });
        super::Declined {
            point,
            stock: Some(Box::new(error)),
        }
    }

    #[test]
    fn continuous_rejection_preserves_whole_passes_and_propagates_to_dependent_sweeps() {
        let original = vec![[0., 0.], [2., 0.], [3., 1.], [3., 3.]];
        // A tangential successor and a third sweep that depends on the
        // successor, but not directly on the first. The remote pass still fits.
        let next = vec![[9., 0.], [9., 3.]];
        let after = vec![[14., 0.], [14., 3.]];
        let remote = vec![[21., 0.], [21., 3.]];
        let mut offers = Vec::new();
        let mut tail = None;
        let result = super::level(
            &level(),
            &[],
            &mut (),
            || false,
            |_, _, _| true,
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![
                original.clone(),
                next.clone(),
                after.clone(),
                remote.clone(),
            ],
            vec![],
            vec![],
            &mut tail,
            heights(),
            0,
            false,
            &mut |_, _, path, _| {
                let cut = path.iter().position(|p| p.kind == MoveKind::Cut).unwrap();
                offers.push(path[cut..].iter().map(|p| p.xy()).collect::<Vec<_>>());
                if offers.len() == 1 {
                    Err(blocked(cut + 1))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(offers, [original[1..].to_vec(), remote[1..].to_vec()]);
        assert_eq!(result.passes, 1);
        assert_eq!(result.missed, [original, next, after]);
        assert_eq!(result.blocked.len(), 1);
        let failure = result.blocked[0].finding();
        assert_eq!(failure.code.as_str(), "plan.stock_clearance");
        assert!(failure.observed.is_none());
        assert_eq!(tail.unwrap().xy(), remote[1]);
    }

    #[test]
    fn a_checked_lead_preserves_the_pass_after_a_blocked_descent_only() {
        // Independently checked square half-space stock X>=0, Z<=0.
        // Its face is exactly tangent at X=-2. An occupied-ray test
        // can miss this case even with a 0.01 mm requested gap.
        let run = |anchor: f64, alternate: f64, outside_only: bool, active: bool| {
            let level = Level {
                tool_radius: 2.,
                ..level()
            };
            let mut tail = active.then(|| at([-5., 0.], level.depth, MoveKind::Cut));
            let mut accepted = Vec::new();
            let mut ramped = false;
            let pass = vec![[anchor, 2.], [-1., 2.], [0., 3.]];
            let driven = super::level(
                &level,
                &[vec![[alternate, 2.]]],
                &mut (),
                || false,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| Some(Region2::default()),
                vec![pass.clone()],
                vec![],
                vec![],
                &mut tail,
                Heights {
                    outside_only,
                    ..heights()
                },
                0,
                false,
                &mut |_, from, path, _| {
                    let mut previous = from;
                    for (i, &p) in path.iter().enumerate() {
                        if matches!(p.kind, MoveKind::Cut | MoveKind::Ramp) {
                            let entry = previous.unwrap();
                            assert_eq!(entry.kind, MoveKind::Landing);
                            let rise = entry.z_chart_depth - level.depth;
                            ramped = p.kind == MoveKind::Ramp;
                            if ramped {
                                assert!(rise > 0.);
                                let run = p.x - entry.x;
                                assert!(
                                    (rise + 0.02) / (run - 0.02)
                                        <= chipwise_trig::tan(DEFAULT_RAMP_ANGLE) + 1e-12
                                );
                            } else {
                                assert_eq!(rise, 0.);
                            }
                            accepted.push(entry.xy());
                            for (offset, q) in path[i..].iter().enumerate() {
                                if offset > 0 {
                                    assert_eq!(q.kind, MoveKind::Cut);
                                }
                                assert_eq!(q.z_chart_depth, level.depth);
                                accepted.push(q.xy());
                            }
                            break;
                        }
                        if let Some(a) = previous {
                            if a.x.max(p.x) + level.tool_radius + 0.01 >= 0.
                                && a.z_chart_depth.min(p.z_chart_depth) <= 0.01
                            {
                                return Err(blocked(i));
                            }
                        }
                        previous = Some(p);
                    }
                    Ok(())
                },
            )
            .unwrap();
            if accepted.is_empty() {
                assert_eq!(driven.missed, [pass]);
                assert_eq!(driven.blocked.len(), 1);
            } else {
                assert!(driven.blocked.is_empty());
                assert!(accepted.ends_with(&pass));
            }
            (accepted, ramped)
        };
        assert_eq!(run(-2.1, -2.25, false, true).0.len(), 3);
        assert_eq!(
            run(-2., -2.25, false, true).0,
            [[-2.25, 2.], [-2., 2.], [-1., 2.], [0., 3.]]
        );
        assert!(run(-2., -3.5, false, true).1);
        assert!(run(-1.95, -1.99, false, true).0.is_empty());
        assert!(run(-2., -2.25, true, true).0.is_empty());
        assert!(run(-2., -2.25, false, false).0.is_empty());
    }

    #[test]
    fn identical_backup_landings_are_retried_on_the_actual_prefix() {
        // The transfers differ above the final 0.5 mm. After a landing
        // refusal at X=-1, try another leading stroke before returning to
        // that station. A refusal has no authority over any other trial.
        let run = |authored: bool, earlier_cut: bool, boundary: bool, distinct: bool| {
            let level = level();
            let mut visited = Vec::new();
            let mut tail = Some(at([-4., 0.], level.depth, MoveKind::Cut));
            let result = super::level(
                &level,
                &[vec![[-1., 0.], [-2., 0.]]],
                &mut (),
                || false,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| Some(Region2::default()),
                vec![vec![[0., 0.], [1., 0.]]],
                vec![],
                vec![],
                &mut tail,
                Heights {
                    retraction: authored.then_some(Retraction::Full),
                    ..heights()
                },
                0,
                false,
                &mut |_, _, path, _| {
                    let i = path
                        .iter()
                        .position(|p| p.kind == MoveKind::Landing)
                        .unwrap();
                    let x = path[i].x;
                    visited.push(x);
                    if x == 0. && earlier_cut
                        || x == -2. && distinct
                        || x == -1. && visited.iter().filter(|&&p| p == x).count() > 1
                    {
                        assert_eq!(path.last().unwrap().xy(), [1., 0.]);
                        return Ok(());
                    }
                    let mut failure = blocked(i);
                    if !boundary {
                        let error = failure.stock.as_mut().unwrap();
                        if let Some(chipwise_camcore::pipeline::LinkRefusal::StockMotion {
                            failure:
                                chipwise_camcore::pipeline::StockMotionFailure::Unresolved {
                                    reason,
                                    ..
                                },
                            ..
                        }) = &mut error.link_refusal
                        {
                            *reason = chipwise_stockview::proof::Reason::Work;
                        }
                    }
                    Err(failure)
                },
            )
            .unwrap();
            assert_eq!(result.passes, 1);
            assert!(result.missed.is_empty() && result.blocked.is_empty());
            assert_eq!(tail.unwrap().xy(), [1., 0.]);
            visited
        };
        // No alternate works on the first try. Retry and accept the
        // changed transfer, still asking the judge about the complete cut.
        let visited = run(false, false, true, false);
        let alternatives = &visited[visited.iter().position(|&x| x != 0.).unwrap()..];
        assert!(alternatives.starts_with(&[-1., -2.]));
        assert_eq!(alternatives.last(), Some(&-1.));
        // A distinct successful arrival retires the deferred trials.
        assert!(run(false, false, true, true).ends_with(&[-1., -2.]));
        assert_eq!(run(false, true, true, false), [0.]);
        // Explicit policy and work stops preserve ordinary price order.
        for (explicit, boundary) in [(true, true), (false, false)] {
            assert!(run(explicit, false, boundary, true).ends_with(&[-1., -1.]));
        }
    }

    #[test]
    fn every_arrival_failed_reports_one_refusal_for_the_omitted_pass() {
        let second = vec![[4., 1.], [5., 2.], [5., 5.]];
        let mut arrivals = 0;
        let result = super::level(
            &level(),
            &[],
            &mut (),
            || false,
            |_, _, _| true,
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![vec![[0., 0.], [4., 0.]], second.clone()],
            vec![],
            vec![None, Some(vec![second[0]])],
            &mut None,
            heights(),
            0,
            false,
            &mut |_, _, _, pass| {
                if pass == 0 {
                    return Ok(());
                }
                arrivals += 1;
                Err(blocked(0))
            },
        )
        .unwrap();
        assert!(arrivals > 1);
        assert_eq!(result.passes, 1);
        assert_eq!(result.missed, [second]);
        assert_eq!(result.blocked.len(), 1);
        assert!(result.blocked[0].finding().observed.is_none());
    }

    #[test]
    fn continuous_only_replaces_failed_travel_with_another_checked_arrival() {
        let first = vec![[0., 0.], [4., 0.]];
        let second = vec![[4., 1.], [5., 2.], [5., 5.]];
        let mut checked = Vec::new();
        let result = super::level(
            &level(),
            &[],
            &mut (),
            || false,
            |_, _, _| true,
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![first, second.clone()],
            vec![],
            vec![None, Some(vec![second[0]])],
            &mut None,
            heights(),
            0,
            false,
            &mut |_, _, path, pass| {
                if pass == 0 {
                    return Ok(());
                }
                let cut = path.iter().position(|p| p.kind == MoveKind::Cut).unwrap();
                assert_eq!(
                    path[cut..].iter().map(|p| p.xy()).collect::<Vec<_>>(),
                    second[1..]
                );
                checked.push(path[0].kind);
                if checked.len() == 1 {
                    Err(blocked(0))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(checked, [MoveKind::StayDown, MoveKind::Retract]);
        assert!(result.blocked.is_empty());
        assert_eq!(result.passes, 2);
        assert!(result.missed.is_empty());
    }

    #[test]
    fn continuous_scores_the_full_path_in_the_operation_frame_at_its_own_feed() {
        // Chart Y maps to part Z. Exact corners and acceleration make this
        // cost more than a constant-speed cut of the same length.
        let rates = Rates {
            frame: chipwise_cam::engine::OperationFrame {
                frame: PlaneFrame::from_axes(Point3::ZERO, Unit3::Y, Unit3::Z, 1e-8).unwrap(),
                axis: Unit3::X,
            },
            ..heights().rates
        };
        let path = [[1., 0.], [1., 8.], [13., 8.]];
        let h = Heights { rates, ..heights() };
        let seconds = |link| h.level_seconds(&level(), &path, link);
        for (link, feed) in [(0..0, rates.feeds.cut), (0..2, rates.feeds.link)] {
            let rate = chipwise_toolpath::Feed::PerMinute(feed);
            let legs = [
                ([-5., 1., 0.], [-5., 1., 8.], rate),
                ([-5., 1., 8.], [-5., 13., 8.], rate),
            ];
            assert_eq!(
                seconds(link.clone()),
                rates.timing.seconds(&legs, rates.feeds.link)
            );
            assert!(seconds(link) > 60. * 20. / feed);
        }
        assert!(seconds(0..0) > seconds(0..2));
        let mixed = [
            (
                [-5., 1., 0.],
                [-5., 1., 8.],
                chipwise_toolpath::Feed::PerMinute(rates.feeds.cut),
            ),
            (
                [-5., 1., 8.],
                [-5., 13., 8.],
                chipwise_toolpath::Feed::PerMinute(rates.feeds.link),
            ),
        ];
        assert_eq!(
            seconds(1..2),
            rates.timing.seconds(&mixed, rates.feeds.link)
        );
    }

    #[test]
    fn cancellation_during_an_offer_never_becomes_a_skipped_pass() {
        use std::cell::Cell;
        // Stop in an arrival, after an approved pass, or in a helix.
        // There must be no further offers, retries or partial result.
        for (orbit, stop_at) in [(false, 1), (false, 2), (true, 1)] {
            let calls = Cell::new(0);
            let entries = if orbit {
                vec![HelixEntry {
                    circle: None,
                    before_pass: 0,
                    orbit: vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]],
                }]
            } else {
                vec![]
            };
            let result = super::level(
                &level(),
                &[],
                &mut (),
                || calls.get() >= stop_at,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| Some(Region2::default()),
                vec![
                    vec![[0., 0.], [8., 0.]],
                    vec![[8., 1.], [0., 1.]],
                    vec![[0., 2.], [8., 2.]],
                ],
                entries,
                vec![],
                &mut None,
                heights(),
                0,
                false,
                &mut |_, _, _, _| {
                    calls.set(calls.get() + 1);
                    if calls.get() >= stop_at {
                        Err(0.into())
                    } else {
                        Ok(())
                    }
                },
            );
            assert_eq!(calls.get(), stop_at);
            assert!(matches!(result, Err(reason) if reason.contains("cancelled")));
        }
    }

    #[test]
    fn a_lift_with_a_tight_arrival_yields_but_remains_available_after_a_refusal() {
        let mut source = chipwise_kinematics::profiles::named("xyz")
            .unwrap()
            .machine()
            .clone();
        source.controller_blend = None;
        let timing = chipwise_camcore::link::TransferTiming::held(
            chipwise_kinematics::MachineModel::from_machine(&source).unwrap(),
            chipwise_kinematics::Setup::default(),
            Unit3::Z,
            false,
        );
        // Chart Y is part Z. The obstructed bend is at the destination,
        // with the tool pointing along part X.
        let frame = chipwise_cam::engine::OperationFrame {
            frame: PlaneFrame::from_axes(Point3::ZERO, Unit3::Y, Unit3::Z, 1e-8).unwrap(),
            axis: Unit3::X,
        };
        let rates = Rates {
            timing: &timing,
            frame,
            ..heights().rates
        };
        let limits = Heights {
            rates,
            blank_top: 4.,
            above_blank: 9.,
            rapid_floor: 9.,
            retraction: Some(Retraction::Minimum),
            ..heights()
        };
        let from = Some(at([0., 0.], -5., MoveKind::Cut));
        let mut choice = choose(from, [0., 22.], -5., &level(), limits, None);
        let fastest_low = choice.order(rates)[0];
        assert_eq!(choice.candidate(fastest_low)[0].z_chart_depth, HOP_MARGIN);
        choice.prefer_room(rates, |a, b| !(a.x < 0. && a.z == 22. && b.z < a.z));
        let order = choice.order(rates);
        assert!(choice.candidate(order[0])[0].z_chart_depth > HOP_MARGIN);
        assert!(order.contains(&fastest_low));
        let mut exact = choose(from, [0., 22.], -5., &level(), limits, None);
        exact.prefer_room(heights().rates, |_, _| panic!("exact travel"));
        assert!(exact.tight.is_empty());
    }

    fn slab() -> DexelStock {
        DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(0.0, -10.0, -6.0),
                max: Point3::new(16.0, 10.0, 0.0),
            }),
            DexelSettings {
                spacing: Some(0.1),
                finish_tolerance: 0.01,
            },
        )
        .unwrap()
    }

    /// The stock after a flat cutter of `diameter` moves from `from` to
    /// `to`, its shank as wide, clearing everything above its tip.
    fn cut(
        blank: &dyn StockView,
        from: Point3,
        to: Point3,
        diameter: f64,
    ) -> std::sync::Arc<dyn StockView> {
        use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
        use chipwise_geom::Curve3;
        use chipwise_stockview::{CommitOptions, ToolTable};
        use chipwise_toolpath::{Feed, Move, OpId, Span, ToolId, Toolpath};
        let cutter = Cutter::new(CutterShape::Flat { diameter }, 6.0).unwrap();
        let tool = Assembly::new(
            cutter,
            AssemblyGeometry {
                stickout: 8.0,
                shank_diameter: diameter,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let path = Toolpath {
            op: OpId("slot".into()),
            tool: ToolId("flat".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(from, to).unwrap(),
                    kind: chipwise_toolpath::MoveKind::Cut,
                    feed: Feed::PerMinute(600.0),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), tool);
        blank
            .commit_prepared(&path, &tools, CommitOptions::default())
            .unwrap()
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

    #[test]
    fn hops_clear_a_coarse_grid_while_a_cut_floor_route_stays_down() {
        let stock = DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::splat(-4.0),
                max: Point3::splat(4.0),
            }),
            DexelSettings {
                spacing: Some(1.0),
                ..Default::default()
            },
        )
        .unwrap();
        let travel_clearance = chipwise_camcore::link::travel_clearance(Some(&stock), 0.01);
        let heights = Heights {
            travel_clearance,
            ..heights()
        };
        let level = level();
        let from = Some(at([0.0, 0.0], level.depth, MoveKind::Cut));
        let to = [6.0, 0.0];
        let choices = arrivals(from, to, level.depth, &level, heights, Some(&[to]));
        assert!(choices[0].iter().all(|p| p.z_chart_depth == level.depth));
        let low = choices[1..]
            .iter()
            .map(|path| path.iter().find(|p| p.xy() == to).unwrap().z_chart_depth)
            .fold(f64::INFINITY, f64::min);
        let required = 0.5 * 3.0_f64.sqrt() + 0.01;
        assert!((low - level.top - required).abs() < 1e-9, "{low}");
    }

    #[test]
    fn uneven_terraces_propose_bounded_fed_crossings_and_respect_retract_policy() {
        let from = Some(at([0., 5.], -5., MoveKind::Cut));
        let end = [10., 5.];
        let stops = [-5., 0., 1.25, 3., 4.5, 6., 9.];
        let low = Heights {
            stops: &stops,
            blank_top: 12.,
            above_blank: 16.,
            rapid_floor: 20.,
            travel_clearance: 0.75,
            retraction: Some(Retraction::Minimum),
            ..heights()
        };
        let crossings = |h| {
            let paths = arrivals(from, end, -5., &level(), h, None);
            paths
                .into_iter()
                .map(|path| {
                    let across = path.iter().find(|p| p.xy() == end).unwrap();
                    (across.z_chart_depth, across.kind)
                })
                .collect::<Vec<_>>()
        };
        let offers = crossings(low);
        // The two higher alternatives are the next shelf and the top,
        // both strictly below the raw blank and both still fed.
        assert_eq!(
            &offers[..3],
            &[
                (0.75, MoveKind::Crossing),
                (2., MoveKind::Crossing),
                (9.75, MoveKind::Crossing)
            ]
        );
        assert!(offers[3..].iter().all(|&(z, _)| z >= 16.));
        let full = Heights {
            retraction: Some(Retraction::Full),
            ..low
        };
        assert!(crossings(full).iter().all(|&(z, _)| z >= 16.));
        let raised = Heights {
            clearance: Some(18.),
            retract: Some(11.),
            ..low
        };
        let offers = crossings(raised);
        assert!(offers.contains(&(11., MoveKind::Crossing)));
        assert!(offers.contains(&(18., MoveKind::Crossing)));
        assert!(offers.contains(&(20., MoveKind::Rapid)));
        assert!(offers.iter().all(|&(z, kind)| {
            z >= 11. && (kind == MoveKind::Rapid) == (z >= raised.rapid_floor)
        }));
        assert!(
            arrivals(None, end, -5., &level(), raised, None)
                .iter()
                .all(|route| route[0].z_chart_depth >= 18.)
        );
        assert_eq!(retract(from, raised).unwrap()[0].z_chart_depth, 18.);
    }

    #[test]
    fn each_bend_in_a_floor_transfer_counts_and_an_unavailable_start_costs_no_leg() {
        let rates = heights().rates;
        let line = |x, y| at([x, y], -3., MoveKind::StayDown);
        let start = line(0., 0.);
        let turn = line(10., 0.);
        let end = line(10., 10.);
        let bent = rates.path_seconds(Some(start), &[turn, end]);
        let straight = rates.path_seconds(Some(start), &[line(20., 0.)]);
        assert!(bent > straight);
        assert_eq!(bent, rates.path_seconds(None, &[start, turn, end]));
        assert_eq!(rates.path_seconds(None, &[turn]), 0.);
    }

    #[test]
    fn stay_down_limit_measures_each_candidate_and_keeps_the_boundary() {
        let from = Some(at([0., 0.], -5., MoveKind::Cut));
        let end = [0., 4.];
        // The return around the obstruction is 10 mm, a local hop is 4.
        let detour = [[3., 0.], [3., 4.], end];
        for policy in [None, Some(Retraction::Minimum)] {
            let routes = |limit| {
                let h = Heights {
                    retraction: policy,
                    stay_down_limit: Some(limit),
                    ..heights()
                };
                arrivals(from, end, -5., &level(), h, Some(&detour))
            };
            let lowest = |limit| {
                routes(limit)
                    .iter()
                    .map(|route| route.iter().find(|p| p.xy() == end).unwrap().z_chart_depth)
                    .reduce(f64::min)
                    .unwrap()
            };
            assert_eq!(lowest(10.), -5.);
            assert_eq!(lowest(4.), HOP_MARGIN);
            assert_eq!(lowest(3.99), heights().above_blank);
            assert_eq!(lowest(0.), heights().above_blank);
        }
    }

    #[test]
    fn an_ineligible_return_feed_cannot_change_the_bridge_score() {
        // Price two cutting anchors around a 10 mm detour whose ends
        // are only 4 mm apart. The cap applies only to the return.
        let path = [[-1., 0.], [0., 0.], [3., 0.], [3., 4.], [0., 4.], [-1., 4.]];
        let seconds = |policy, limit, speed| {
            let mut h = heights();
            h.retraction = policy;
            h.stay_down_limit = limit;
            h.rates.feeds.link = speed;
            h.level_seconds(&level(), &path, 1..4)
        };
        for (policy, limit) in [(None, Some(9.99)), (Some(Retraction::Full), None)] {
            assert_eq!(seconds(policy, limit, 60.), seconds(policy, limit, 2400.));
        }
        assert!(seconds(None, Some(10.), 60.) > seconds(None, Some(10.), 2400.));
    }

    #[test]
    fn even_a_short_return_obeys_the_requested_rate_and_policy() {
        let mut h = heights();
        h.rates.feeds.link = 10.;
        let end = [6., 0.];
        let from = Some(at([0., 0.], -5., MoveKind::Cut));
        let lifted = |policy| {
            let h = Heights {
                retraction: policy,
                ..h
            };
            let paths = arrivals(from, end, -5., &level(), h, Some(&[end]));
            paths[0].iter().any(|point| point.z_chart_depth > -5.)
        };
        assert!(lifted(None));
        assert!(!lifted(Some(Retraction::Minimum)));
        assert!(lifted(Some(Retraction::Full)));
    }

    /// #283: a short direct hop wins at normal rates. A detour between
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
            let floor = rates.path_seconds(from, choice.floor.as_deref().unwrap());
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

    /// A pass ends at the origin, 5 mm deep, and the next
    /// starts 94.5 mm along X. At 1000 mm/s² the floor route takes
    /// 94.5/50 + 50/1000 = 1.94 s at 3000 mm/min. The quickest retract
    /// lifts 8 mm at the cut feed, v mm/s, crosses at 6000 mm/min, rapids
    /// down 2.5 mm, feeds down 5 mm at v, and lands 0.5 mm at 300 mm/min.
    /// 13/v + 2v/1000 + 1.045 + 0.1 + 0.105 s. The two meet at v = 20, a cut
    /// feed of 1200 mm/min, below which the floor route goes first.
    #[test]
    fn a_feed_edit_changes_the_fastest_checked_arrival() {
        let clock = timer(6000.);
        // Vary either feed alone around the analytical crossover above.
        let rates = |cut, link| Rates {
            timing: &clock,
            feeds: MoveFeeds {
                cut,
                link,
                retract: cut,
                ..heights().rates.feeds
            },
            ..heights().rates
        };
        let start = [94.5, 0.0];
        // The arrival at the second pass as the judge decided it, and
        // whether each way it was offered ran along the floor.
        let arrive = |cut: f64, link: f64, refuse_floor: bool| {
            let heights = Heights {
                rates: rates(cut, link),
                stay_down_limit: Some(100.),
                ..heights()
            };
            let mut offered = Vec::new();
            let driven = super::level(
                &level(),
                &[],
                &mut (),
                || false,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![[-10.0, 0.0], [0.0, 0.0]], vec![start, [100.0, 0.0]]],
                vec![],
                vec![None, Some(vec![start])],
                &mut None,
                heights,
                0,
                false,
                &mut |_, _, path, pass| {
                    if pass == 1 {
                        let floor = path.iter().all(|point| point.z_chart_depth == -5.0);
                        offered.push(floor);
                        if floor && refuse_floor {
                            return Err(0.into());
                        }
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(driven.passes, 2);
            offered
        };
        assert_eq!(arrive(1199.0, 3000., false), [true]);
        assert_eq!(arrive(1201.0, 3000., false), [false]);
        assert_eq!(arrive(1199.0, 3000., true), [true, false]);
        // Editing only the no-engagement rate also changes the choice.
        assert_eq!(arrive(1200., 2999., false), [false]);
        assert_eq!(arrive(1200., 3001., false), [true]);
        assert_eq!(arrive(1200., 3001., true), [true, false]);
    }

    /// #531: a helix entry starts just above its level where the levels
    /// above opened the pocket. When the judge refuses every way down to
    /// that start, as stock those levels left too thin to see blocks it,
    /// the entry starts over from above the blank and its helix cuts that
    /// stock; when it accepts one, that start stays the first choice. A
    /// level whose top is the blank's has one start to try.
    #[test]
    fn a_helix_entry_starts_from_above_the_blank_when_every_way_to_its_level_is_refused() {
        let orbit: Vec<Point> = vec![[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
        // The helix recomputes its start from the level depth.
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let run = |top: f64, refuse_low: bool| {
            let level = Level { top, ..level() };
            let low = top + LINK_MARGIN;
            let mut starts = Vec::new();
            let mut accepted = None;
            let result = super::level(
                &level,
                &[],
                &mut (),
                || false,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![orbit[0], [3.0, 0.0]]],
                vec![HelixEntry {
                    circle: None,
                    before_pass: 0,
                    orbit: orbit.clone(),
                }],
                vec![],
                &mut None,
                heights(),
                0,
                false,
                &mut |_, _, path, _| {
                    let Some(ramp) = path.iter().position(|p| p.kind == MoveKind::Ramp) else {
                        return Ok(());
                    };
                    // The arrival ends at the helix start.
                    let start = path[ramp - 1].z_chart_depth;
                    starts.push(start);
                    if refuse_low && near(start, low) {
                        // A way down to the start meets stock.
                        return Err((ramp - 1).into());
                    }
                    accepted = Some(start);
                    Ok(())
                },
            )
            .unwrap();
            (result, starts, accepted)
        };
        let above_blank = heights().blank_top + LINK_MARGIN;
        let (result, starts, accepted) = run(-2.0, true);
        assert!(accepted.is_some_and(|z| near(z, above_blank)), "{starts:?}");
        assert!(result.missed.is_empty());
        assert_eq!(result.passes, 2);
        let (_, starts, accepted) = run(-2.0, false);
        assert!(accepted.is_some_and(|z| near(z, -2.0 + LINK_MARGIN)));
        assert!(!starts.iter().any(|&z| near(z, above_blank)), "{starts:?}");
        // At the blank's top the one start is refused, and nothing more.
        let (result, starts, accepted) = run(0.0, true);
        assert_eq!(accepted, None);
        assert!(!starts.is_empty() && starts.iter().all(|&z| near(z, above_blank)));
        assert!(result.missed.contains(&orbit), "{:?}", result.missed);
    }

    /// `slab` with a disc of `diameter` round (8, 0) cleared down to `floor`.
    fn opened(diameter: f64, floor: f64) -> std::sync::Arc<dyn StockView> {
        let [from, to] = [-0.01, 0.01].map(|y| Point3::new(8.0, y, floor));
        cut(&slab(), from, to, diameter)
    }

    fn clear(stock: &dyn StockView, reach: f64, range: [f64; 2]) -> f64 {
        let lift = |[x, y]: Point, z| Some(Point3::new(x, y, z));
        clear_above(stock, lift, [8.0, 0.0], reach, 0.1, range)
    }

    /// #250: the stock proves a column empty only where nothing stands
    /// within the tool's reach. A disc opened wider than the reach is clear
    /// down to its floor, and one opened through the slab below the level
    /// (a bore cut from the other side, #335) all the way down. Stock just
    /// inside the reach, or an untouched slab, proves nothing.
    #[test]
    fn a_column_is_clear_down_to_the_stock_within_the_reach() {
        let floor = clear(opened(10.0, -4.6).as_ref(), 3.0, [-5.0, 0.0]);
        assert!((-4.7..=-4.45).contains(&floor), "{floor}");
        assert_eq!(clear(opened(10.0, -7.0).as_ref(), 3.0, [-5.0, 0.0]), -5.0);
        // A Ø6 opening leaves stock within 3.1 of the centre.
        assert_eq!(clear(opened(6.0, -4.6).as_ref(), 3.0, [-5.0, 0.0]), 0.0);
        assert_eq!(clear(&slab(), 3.0, [-5.0, 0.0]), 0.0);
        // The proof reaches no lower than asked.
        assert_eq!(clear(opened(10.0, -7.0).as_ref(), 3.0, [-2.0, 0.0]), -2.0);
    }

    /// #250: a helix whose sweep the live stock proves empty above some
    /// depth starts just above that depth; the arrival drops to it at the
    /// cutting feed and the helix keeps its slope. Where the stock proves
    /// nothing, or the judge refuses the way down to the lower start, it
    /// starts at the level top as before. A malformed orbit is still
    /// refused.
    #[test]
    fn a_helix_starts_just_above_the_stock_it_can_meet() {
        let orbit: Vec<Point> = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]]
            .iter()
            .map(|[x, y]| [8.0 + x, *y])
            .collect();
        let level = Level {
            tool_radius: 2.0,
            ..level()
        };
        let top = level.top + LINK_MARGIN;
        let drive = |stock: std::sync::Arc<dyn StockView>, orbit: &[Point], refuse_low: bool| {
            let mut stock = stock;
            let mut entry = None;
            let result = super::level(
                &level,
                &[],
                &mut stock,
                || false,
                |_, _, _| true,
                |stock, centre, reach, range| {
                    let lift = |[x, y]: Point, z| Some(Point3::new(x, y, z));
                    clear_above(stock.as_ref(), lift, centre, reach, 0.1, range)
                },
                |_| None,
                vec![vec![orbit[0], [10.0, 0.0]]],
                vec![HelixEntry {
                    circle: None,
                    before_pass: 0,
                    orbit: orbit.to_vec(),
                }],
                vec![],
                &mut None,
                heights(),
                0,
                false,
                &mut |_, _, path, _| {
                    if let Some(ramp) = path.iter().position(|p| p.kind == MoveKind::Ramp) {
                        if refuse_low && path[ramp - 1].z_chart_depth < top - 1e-6 {
                            return Err((ramp - 1).into());
                        }
                        entry = Some((path[..ramp].to_vec(), path[ramp - 1..].to_vec()));
                    }
                    Ok(())
                },
            );
            (result, entry)
        };
        let run = |stock: std::sync::Arc<dyn StockView>, refuse_low: bool| {
            let (result, entry) = drive(stock, &orbit, refuse_low);
            assert_eq!(result.unwrap().passes, 2);
            entry.unwrap()
        };
        let rates = heights().rates;
        let seconds = |path: &[PathPoint]| rates.path_seconds(None, path);
        let (arrival, helix) = run(opened(10.0, -4.6), false);
        let start = helix[0].z_chart_depth;
        assert!((-4.65..=-4.4).contains(&start), "{start}");
        assert!(
            arrival.iter().any(|p| p.kind == MoveKind::Descent),
            "{arrival:?}"
        );
        let slope = chipwise_trig::tan(DEFAULT_RAMP_ANGLE) + 1e-9;
        assert!(helix.windows(2).all(|w| {
            let run = chipwise_trig::hypot(w[1].x - w[0].x, w[1].y - w[0].y);
            w[0].z_chart_depth - w[1].z_chart_depth <= slope * run
        }));
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let (_, refused) = run(opened(10.0, -4.6), true);
        assert!(near(refused[0].z_chart_depth, top));
        let (_, full) = run(std::sync::Arc::new(slab()), false);
        assert!(near(full[0].z_chart_depth, top));
        assert!(drive(opened(10.0, -4.6), &orbit[..1], false).0.is_err());
        // The helix comes down about 0.45 mm instead of 5.05, and with
        // its lap on the floor takes under a fifth of the time.
        assert!(
            seconds(&helix) < 0.2 * seconds(&full),
            "{} {}",
            seconds(&helix),
            seconds(&full)
        );
    }

    type Offered = Vec<(Option<PathPoint>, Vec<PathPoint>)>;

    /// Drives one level on `stock` against a judge that, as the prepared
    /// audit does, refuses travel that meets the stock and commits every
    /// accepted cut. `readable` says whether the footprint can be read.
    /// Returns what was driven and every accepted way.
    #[allow(clippy::too_many_arguments)]
    fn judged(
        stock: std::sync::Arc<dyn StockView>,
        level: &Level,
        passes: Vec<Vec<Point>>,
        entries: Vec<HelixEntry>,
        proposed: Vec<Option<Vec<Point>>>,
        heights: Heights,
        readable: bool,
        cancelled: bool,
    ) -> (Driven, Offered) {
        let mut stock = stock;
        let mut offered = Vec::new();
        let radius = level.tool_radius;
        let frame = plane(level.depth);
        let driven = super::level(
            level,
            &[],
            &mut stock,
            || false,
            |_, _, _| true,
            |stock, centre, reach, range| {
                if cancelled {
                    return range[1];
                }
                let lift = |[x, y]: Point, z| Some(Point3::new(x, y, z));
                clear_above(stock.as_ref(), lift, centre, reach, 0.1, range)
            },
            |stock| {
                (readable && !cancelled)
                    .then(|| stock_footprint(stock.as_ref(), &frame, 0.1))
                    .flatten()
            },
            passes,
            entries,
            proposed,
            &mut None,
            heights,
            0,
            false,
            &mut |stock, from, path, _| {
                if cancelled {
                    return Err(0.into());
                }
                let mut previous = from;
                let mut cuts = Vec::new();
                for (index, &point) in path.iter().enumerate() {
                    if let Some(previous) = previous {
                        let [a, b] =
                            [previous, point].map(|p| Point3::new(p.x, p.y, p.z_chart_depth));
                        let travel = matches!(
                            point.kind,
                            MoveKind::Rapid
                                | MoveKind::Retract
                                | MoveKind::StayDown
                                | MoveKind::Crossing
                                | MoveKind::Landing
                                | MoveKind::Descent
                        );
                        if travel {
                            let sweep = Region::FlatCutterSweep {
                                from: a,
                                to: b,
                                axis: Unit3::Z,
                                radius,
                                flute: 20.0,
                            };
                            if !stock.proves_clear(&sweep, 0.02) {
                                return Err(index.into());
                            }
                        } else if a.distance(b) > 1e-9 {
                            cuts.push((a, b));
                        }
                    }
                    previous = Some(point);
                }
                for (a, b) in cuts {
                    *stock = cut(stock.as_ref(), a, b, 2.0 * radius);
                }
                offered.push((from, path.to_vec()));
                Ok(())
            },
        )
        .unwrap();
        (driven, offered)
    }

    /// Whether any accepted move removes stock on the way down.
    fn descends_cutting(offered: &Offered) -> bool {
        offered.iter().any(|(from, path)| {
            let mut previous = *from;
            path.iter().any(|&point| {
                let below = previous.is_some_and(|p| point.z_chart_depth < p.z_chart_depth);
                previous = Some(point);
                point.kind == MoveKind::Ramp || (below && point.kind == MoveKind::Cut)
            })
        })
    }

    /// #593: outside-only entry. On the slab a pass runs along one edge
    /// from beyond the stock, and a helix at (8, 0) opens a pocket for the
    /// pass after it. Through a bore an earlier operation opened through
    /// the level the default helix enters; outside only the bore lies
    /// inside the stock's footprint and nothing descends into it. The same
    /// bore run out through the slab's side is outside, and the pocket is
    /// cut from it; stopped 0.4 mm short of the side, it is not. On the
    /// solid slab the helix is held back. A footprint that cannot be read,
    /// or a cancelled run, admits nothing.
    #[test]
    fn outside_only_enters_only_from_outside_the_stock_footprint() {
        let level = Level {
            tool_radius: 2.0,
            ..level()
        };
        let orbit: Vec<Point> = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]]
            .iter()
            .map(|[x, y]| [8.0 + x, *y])
            .collect();
        let pocket = vec![orbit[0], [10.0, 0.0]];
        let run = |stock: std::sync::Arc<dyn StockView>, outside_only, readable, cancelled| {
            let entries = vec![HelixEntry {
                circle: None,
                before_pass: 1,
                orbit: orbit.clone(),
            }];
            let passes = vec![vec![[-3.0, 8.5], [19.0, 8.5]], pocket.clone()];
            let heights = Heights {
                outside_only,
                ..heights()
            };
            let (driven, offered) = judged(
                stock,
                &level,
                passes,
                entries,
                vec![],
                heights,
                readable,
                cancelled,
            );
            assert!(!outside_only || !descends_cutting(&offered));
            (driven.passes, driven.missed, driven.withheld)
        };
        // A Ø10 bore round (8, 0), run towards the slab's side to `y`.
        let bore = |y: f64| {
            let [from, to] = [0.0, y].map(|y| Point3::new(8.0, y, -7.0));
            cut(&slab(), from, to, 10.0)
        };
        let (passes, missed, _) = run(opened(10.0, -7.0), false, true, false);
        assert!(passes == 3 && missed.is_empty(), "the default helix enters");
        assert_eq!(
            run(opened(10.0, -7.0), true, true, false),
            (1, vec![pocket.clone()], 1)
        );
        assert_eq!(run(bore(-13.0), true, true, false), (2, vec![], 0));
        assert_eq!(
            run(bore(-4.6), true, true, false),
            (1, vec![pocket.clone()], 1)
        );
        let (passes, missed, _) = run(std::sync::Arc::new(slab()), true, true, false);
        assert!(passes == 1 && missed.contains(&orbit) && missed.contains(&pocket));
        assert_eq!(run(bore(-13.0), true, false, false).0, 0);
        assert_eq!(run(bore(-13.0), true, true, true).0, 0);
    }

    /// #593: outside only, a pass reached along the floor from where the
    /// tool already is stays down: staying on the floor is not an entry.
    /// Without that route the way down onto the same start, inside the
    /// stock's footprint as the level began, is held back.
    #[test]
    fn outside_only_keeps_flat_stays_along_the_floor() {
        let level = Level {
            tool_radius: 2.0,
            ..level()
        };
        let heights = Heights {
            outside_only: true,
            retraction: Some(Retraction::Minimum),
            ..heights()
        };
        for (route, cut) in [(Some(vec![[8.0, 8.5], [8.0, 9.0]]), 2), (None, 1)] {
            let passes = vec![vec![[-3.0, 8.5], [19.0, 8.5]], vec![[8.0, 9.0], [8.0, 6.0]]];
            let stock = std::sync::Arc::new(slab());
            let (driven, offered) = judged(
                stock,
                &level,
                passes,
                vec![],
                vec![None, route],
                heights,
                true,
                false,
            );
            assert_eq!((driven.passes, driven.withheld), (cut, 2 - cut));
            assert!(
                offered
                    .iter()
                    .flat_map(|(_, path)| path)
                    .all(|p| { p.z_chart_depth == level.depth || p.xy() == [-3.0, 8.5] })
            );
        }
    }

    /// A lift drops through what the level cut at the cutting feed and only
    /// the last of the drop at the entry feed.
    #[test]
    fn a_lift_drops_through_cleared_air_at_the_cutting_feed() {
        let from = Some(at([0.0, 0.0], -5.0, MoveKind::Cut));
        let arrived = arrivals(from, [40.0, 0.0], -5.0, &level(), heights(), None);
        let lift = &arrived[0];
        let n = lift.len();
        assert_eq!(lift[n - 2].kind, MoveKind::Descent, "{lift:?}");
        assert_eq!(lift[n - 2].z_chart_depth, -5.0 + LAND_MM);
        assert_eq!(lift[n - 1].kind, MoveKind::Landing);
        assert_eq!(lift[n - 1].z_chart_depth, -5.0);
        // The descent is timed at the cutting feed, not the entry feed.
        let rates = heights().rates;
        let descent = rates.path_seconds(Some(lift[n - 3]), &lift[n - 2..n - 1]);
        let drop = lift[n - 3].z_chart_depth - lift[n - 2].z_chart_depth;
        assert!(descent < drop / (rates.feeds.plunge / 60.0) / 2.0);
    }

    #[test]
    fn reserving_chord_error_cannot_exhaust_a_viable_entry() {
        let entry = HelixEntry {
            before_pass: 0,
            orbit: vec![[1., 0.], [0., 1.], [-1., 0.], [0., -1.], [1., 0.]],
            circle: Some(chipwise_adaptive::Circle {
                centre: [0., 0.],
                radius: 1.,
            }),
        };
        // The original polygon needs 995 laps of the allowed 1000.
        let h = heights();
        let top = 995. * 4. * 2f64.sqrt() * chipwise_trig::tan(h.ramp_angle);
        let (path, turns) = entry_paths(&entry, top, 0., h).unwrap();
        assert!(turns.is_none());
        assert_eq!(path.last().unwrap().xy(), entry.orbit[0]);
        assert!(entry_paths(&entry, top * 2., 0., h).is_err());
    }

    #[test]
    fn round_entry_keeps_pitch_and_landing_and_retries_the_checked_chords() {
        // A six millimetre cutter can enter both chambers, but the
        // narrow one needs a racetrack even though it is a Ramp too.
        let drive = |width: f64, refuse_turns: bool, refuse_chords: bool| {
            let mut level = level();
            let rect = |r: f64| {
                vec![vec![
                    [-r, -r],
                    [width + r, -r],
                    [width + r, 16. + r],
                    [-r, 16. + r],
                ]]
            };
            level.section.stock_polylines = rect(level.tool_radius);
            level.section.removable_polylines = rect(level.tool_radius);
            level.section.centre_domain_polylines = rect(0.);
            let mut plan =
                crate::level::plan(&level, false, heights().entry_error, &|| false, &|_, _| 0.)
                    .unwrap();
            let entry = plan.entries.remove(0);
            assert_eq!(entry.before_pass, 0);
            let landing = entry.orbit[0];
            let mut offers = Vec::new();
            let result = super::level(
                &level,
                &[],
                &mut (),
                || false,
                |_, _, _| true,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![landing, [landing[0], landing[1] + 0.1]]],
                vec![entry],
                vec![],
                &mut None,
                heights(),
                0,
                false,
                &mut |_, from, path, _| {
                    let Some(ramp) = path.iter().position(|p| p.kind == MoveKind::Ramp) else {
                        return Ok(());
                    };
                    assert!(from.is_none());
                    offers.push(path[ramp - 1..].to_vec());
                    let refused = if path[ramp].centre.is_some() {
                        refuse_turns
                    } else {
                        refuse_chords
                    };
                    if refused {
                        return Err((path.len() - 1).into());
                    }
                    Ok(())
                },
            )
            .unwrap();
            (offers, result, landing)
        };

        let (offers, driven, landing) = drive(10., true, false);
        assert_eq!(driven.passes, 2);
        assert_eq!(offers.len(), 2);
        let (round, fallback) = (&offers[0], &offers[1]);
        assert!(round.len() < fallback.len());
        assert!(fallback.iter().all(|p| p.centre.is_none()));
        assert_eq!(round[0].xy(), fallback[0].xy());
        assert_ne!(round[0].xy(), landing, "partial turn");
        assert!((round[0].z_chart_depth - level().top - LINK_MARGIN).abs() < 1e-12);
        let mut lap = 0.;
        for edge in round.windows(2) {
            let [x, y] = edge[1].centre.unwrap();
            let a = Point2::new(edge[0].x - x, edge[0].y - y);
            let b = Point2::new(edge[1].x - x, edge[1].y - y);
            let sweep =
                chipwise_trig::atan2(a.perp_dot(b), a.dot(b)).rem_euclid(std::f64::consts::TAU);
            assert!(sweep > 0. && sweep <= std::f64::consts::PI + 1e-9);
            let drop = edge[0].z_chart_depth - edge[1].z_chart_depth;
            if drop == 0. {
                assert_eq!(edge[1].z_chart_depth, level().depth);
                lap += sweep;
            } else {
                assert!(
                    drop > 0.
                        && drop <= a.length() * sweep * chipwise_trig::tan(DEFAULT_RAMP_ANGLE)
                );
            }
        }
        assert!((lap - std::f64::consts::TAU).abs() < 1e-9);
        assert_eq!(round.last().unwrap().xy(), landing);

        let (_, failed, _) = drive(10., true, true);
        assert_eq!(failed.passes, 0);
        assert_eq!(failed.missed.len(), 2, "dependent cut withheld too");
        let (narrow, accepted, _) = drive(1.8, false, false);
        assert_eq!(accepted.passes, 2);
        assert_eq!(narrow.len(), 1);
        assert!(narrow[0].iter().all(|p| p.centre.is_none()));
    }
}
