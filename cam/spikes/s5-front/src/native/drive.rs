//! Connect a level's planned passes by asking the audit about each move.
//!
//! The planner proposes; the judge, which holds the real stock after every
//! accepted leg, decides. Each pass is offered with the cheapest arrival
//! first. A refused arrival is replaced by the next one, down to a full
//! retract. A pass no arrival reaches is skipped and reported.

use chipwise_cam::engine::spec::{adaptive::RoughingPlanner, heights::Retraction};
use chipwise_geom::{Aabb2, Point2, Point3, Region2};
use chipwise_stockview::{PlaneFrame, Region, StockView};

use crate::{
    polygon_flow::takes_skipped_load,
    section::{HelixEntry, LINK_MARGIN},
    section::{Level, MoveKind, PathPoint, Point},
};

mod lead;
pub(super) use lead::{side_lead, wall_band_clear, wall_chord_in_domain};

/// Nominal hop height above a level, before accounting for the stock grid.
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
/// The same machine, setup, chart and feeds used to prepare this operation.
#[derive(Clone, Copy)]
pub(super) struct Rates<'a> {
    pub(super) timing: &'a chipwise_camcore::link::TransferTiming,
    pub(super) frame: chipwise_cam::engine::OperationFrame,
    pub(super) feeds: super::prepared::Feeds,
}

impl Rates<'_> {
    /// Score the anchored path as one run, preserving bends and acceleration.
    pub(super) fn level_seconds(
        self,
        depth: f64,
        points: &[Point],
        link: std::ops::Range<usize>,
    ) -> f64 {
        self.seconds(
            None,
            points.iter().enumerate().map(|(i, &p)| {
                let kind = if i > 0 && link.contains(&(i - 1)) {
                    MoveKind::Link
                } else {
                    MoveKind::Cut
                };
                at(p, depth, kind)
            }),
        )
    }

    /// Price the transformed legs in the selected path mode with the
    /// rotaries held. Feed edits must replay this same comparison.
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
                let (_, feed, _) = self.feeds.motion(a, b);
                legs.push((start.to_array(), end.to_array(), feed));
            }
        }
        if legs.is_empty() {
            return 0.;
        }
        self.timing.seconds(&legs, self.feeds.travel)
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
    /// The operation's retract height: no transfer runs below it.
    pub(super) retract: Option<f64>,
    /// The operation's feed height: no rapid descends below it.
    pub(super) feed: Option<f64>,
    /// Full: every transfer lifts. Minimum: a floor route goes first
    /// however long, then the lowest lift. Unset: the quickest way first.
    pub(super) retraction: Option<Retraction>,
    /// Fresh entries only from outside the stock: no helix, and every way
    /// down onto a level lands outside the stock's footprint on it
    /// ([outside_footprint]). Staying on the floor is not an entry.
    pub(super) outside_only: bool,
    /// Maximum descent from the cutting plane, in radians.
    pub(super) ramp_angle: f64,
    pub(super) rates: Rates<'a>,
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
    /// Helix entries, passes and pieces left because outside-only entry
    /// held back their way in.
    pub(super) withheld: usize,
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

/// Offers `path`, which starts where the tool is, and reports the index of
/// the first refused point on refusal. Accepted motion is kept.
pub(super) type Offer<'a, J> =
    dyn FnMut(&mut J, Option<PathPoint>, &[PathPoint], usize) -> Result<(), usize> + 'a;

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

fn same_xy(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) <= SAME_POINT_MM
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
            refused: Vec::new(),
            decisive: None,
        };
    }
    let just_above = level.top + HOP_MARGIN.max(heights.travel_clearance);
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
    if let Some(previous) = from
        && !heights.full_retraction()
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
        (route, hop)
    });
    let choice = Choice {
        from,
        lifts,
        retracts,
        floor,
        stay_low: heights.retraction == Some(Retraction::Minimum),
        tight: Vec::new(),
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
    /// The route along the floor and whether it is short
    /// enough to go first whatever it takes.
    floor: Option<(Vec<PathPoint>, bool)>,
    /// Stay low: the floor route, then hops, go first whatever they take.
    stay_low: bool,
    /// Lifts whose turn onto or off the crossing might dip into stock.
    /// Replay this preference with the costs when the feeds change.
    tight: Vec<usize>,
    /// The ways tried and refused, and the way the judge accepted or whose
    /// cut it refused, each by the first index of an equal way.
    refused: Vec<usize>,
    decisive: Option<usize>,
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
    pub(super) fn holds(&self, rates: Rates<'_>) -> bool {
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

    fn retract_seconds(&self, rates: Rates<'_>) -> f64 {
        self.lifts[..self.retracts]
            .iter()
            .map(|path| rates.path_seconds(self.from, path))
            .fold(f64::INFINITY, f64::min)
    }

    /// Rank all alternatives together. A refused fast way must not push
    /// the next best floor route behind every lift. A short floor hop
    /// always goes first. Stay low prefers the floor, then the lowest
    /// proven crossing. Break time ties in favour of less vertical travel.
    pub(super) fn order(&self, rates: Rates<'_>) -> Vec<usize> {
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
                let preferred = index == floor
                    && (self.stay_low || self.floor.as_ref().is_some_and(|(_, short)| *short));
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
    let length = |edge: &[Point]| (edge[1][0] - edge[0][0]).hypot(edge[1][1] - edge[0][1]);
    let run = (top - depth) / ramp_angle.tan();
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

/// Read the judge's stock again on every arrival. Even passes on this
/// same level can have removed the rim since the level was planned.
pub(super) fn outside_start(
    stock: &dyn StockView,
    frame: &PlaneFrame,
    to: Point,
    radius: f64,
    pitch: f64,
) -> Option<Point> {
    let centre = Point2::from_array(to);
    // The centre moves less than one padded radius. Include the entire
    // swept disc and project everything above the floor, including lips.
    let clip = Aabb2 {
        min: centre,
        max: centre,
    }
    .expanded(2.0 * (radius + pitch + LINK_MARGIN));
    let standing = stock.section_above(frame, Some(clip), pitch).ok()?;
    rim_landing(&standing.region, centre, radius, pitch).map(|p| p.to_array())
}

/// Feed onto a rim only if the whole local footprint lies behind a
/// supporting line through the cut start. Moving the centre out along
/// its normal then increases the distance to every stock point, so the
/// lead removes only material already under the first cutting disc.
/// Concavities or another island can defeat this proof. Leave those
/// arrivals to the regular alternatives and audit.
fn rim_landing(standing: &Region2, centre: Point2, radius: f64, pitch: f64) -> Option<Point2> {
    // Reserve one sampling cell here too. A clipped projection may
    // miss the last fraction of a cell touched by the cutter.
    if super::inputs::landing_clear(standing, centre, radius, pitch) {
        return None;
    }
    let nearest = standing
        .components()
        .iter()
        .map(|c| c.outer.closest_point(centre))
        .min_by(|a, b| {
            a.distance_squared(centre)
                .total_cmp(&b.distance_squared(centre))
        })?;
    let outward = (centre - nearest).try_normalize()?;
    let mut gap = f64::INFINITY;
    for component in standing.components() {
        let rim = component.outer.flatten_reported(LINK_MARGIN).ok()?;
        for point in rim.polyline.points() {
            gap = gap.min((centre - *point).dot(outward) - rim.approximation.chord_error_mm);
        }
    }
    if gap <= pitch {
        return None;
    }
    Some(centre + outward * (radius + pitch + LINK_MARGIN - gap))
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
        .map(|p| (p[0] - centre[0]).hypot(p[1] - centre[1]))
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

/// `outside` gives a pass start's landing outside the stock. `clear_above`
/// gives the lowest depth in a range from which up to its top the judge's
/// stock proves a cylinder round a point empty, or that top.
/// `read_footprint` reads the judge's stock at the level for outside-only
/// entry ([stock_footprint]).
/// `floor_lead` checks a cutting chord after travel to a pass is refused.
#[allow(clippy::too_many_arguments)]
pub(super) fn level<J: ?Sized>(
    method: RoughingPlanner,
    level: &Level,
    judge: &mut J,
    abandoned: impl Fn() -> bool,
    room: impl Fn(&J, Point3, Point3) -> bool,
    outside: impl Fn(&J, Point) -> Option<Point>,
    side_lead: impl Fn(&J, Point) -> Option<Point>,
    floor_lead: impl Fn(&J, Point, Point) -> bool,
    clear_above: impl Fn(&J, Point, f64, [f64; 2]) -> f64,
    read_footprint: impl Fn(&J) -> Option<Region2>,
    passes: Vec<impl Into<crate::section::LevelPass>>,
    entries: Vec<HelixEntry>,
    proposed: Vec<Option<Vec<Point>>>,
    tail: &mut Option<PathPoint>,
    heights: Heights,
    first_pass: usize,
    offer: &mut Offer<'_, J>,
) -> Result<Driven, String> {
    // A stopped judge has no answer. Counting its refusal as a missed
    // pass would make every subsequent pass compute its share of a growing
    // skipped load, even though the entire schedule will be discarded.
    let check = || {
        if abandoned() {
            Err("Roughing level cancelled".to_owned())
        } else {
            Ok(())
        }
    };
    let mut try_offer = |judge: &mut J, from, path: &[PathPoint], pass| {
        check()?;
        let answer = offer(judge, from, path, pass);
        check()?;
        Ok::<_, String>(answer)
    };
    let depth = level.depth;
    let mut entries = entries.into_iter().peekable();
    let mut accepted = 0;
    let passes: Vec<_> = passes.into_iter().map(Into::into).collect();
    let mut skipped: Vec<usize> = Vec::new();
    let mut skipped_orbits: Vec<Vec<Point>> = Vec::new();
    // Continuous engagement assumes every earlier sweep. After a refusal
    // only continue where even the bounding boxes of the cutter sweeps are
    // disjoint. Propagate that restriction through every omitted successor,
    // including entries. A fresh level starts from the judge's actual stock.
    let continuous = method == RoughingPlanner::Continuous;
    let mut unproved = Aabb2::empty();
    let envelope = |path: &[Point]| {
        Aabb2::from_points(path.iter().copied().map(Point2::from_array))
            .expanded(level.tool_radius + crate::POSTED_TOLERANCE_MM)
    };
    // Refused pieces of passes that were otherwise cut.
    let mut lost: Vec<Vec<Point>> = Vec::new();
    // Whether the tool stands where the planner's own route to the next
    // pass begins.
    let mut on_plan = false;
    // Outside only, the stock's footprint on the level, read at the first
    // descent: the stock only shrinks after, so it stays conservative.
    let mut level_footprint: Option<Option<Region2>> = None;
    let mut withheld = 0;
    for index in 0..=passes.len() {
        check()?;
        while let Some(entry) = entries.next_if(|entry| entry.before_pass == index) {
            check()?;
            on_plan = false;
            if continuous && !unproved.is_empty() && unproved.intersects(&envelope(&entry.orbit)) {
                unproved = unproved.union(&envelope(&entry.orbit));
                skipped_orbits.push(entry.orbit);
                continue;
            }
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
            let clear = footprint(&entry.orbit, level.tool_radius)
                .map_or(level.top, |(centre, reach)| {
                    clear_above(judge, centre, reach, [depth, level.top])
                });
            if heights.outside_only {
                // No helix. Where the live stock proves the orbit's sweep
                // already empty down to this level, the next pass is left
                // to its own arrival. Else the orbit, and every pass taking
                // its load, is left.
                if clear > depth {
                    if continuous {
                        unproved = unproved.union(&envelope(&entry.orbit));
                    }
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
                let descent = helix(&entry.orbit, top, depth, heights.ramp_angle)?;
                let start = descent[0];
                let mut choice =
                    choose(*tail, start.xy(), start.z_chart_depth, level, heights, None);
                choice.prefer_room(heights.rates, |a, b| room(judge, a, b));
                let order = choice.order(heights.rates);
                let mut tried = order.len();
                for (attempt, &way) in order.iter().enumerate() {
                    let mut path = choice.candidate(way).to_vec();
                    let arrival = path.len();
                    path.extend_from_slice(&descent[1..]);
                    match try_offer(judge, *tail, &path, first_pass + accepted)? {
                        Ok(()) => {
                            *tail = path.last().copied();
                            entered = true;
                            tried = attempt;
                            break;
                        }
                        // The descent itself was refused: no other arrival
                        // to this start changes that.
                        Err(refused) if refused >= arrival => {
                            tried = attempt;
                            break;
                        }
                        Err(_) => {}
                    }
                }
                heights.record(choice, &order, tried);
                if entered {
                    break;
                }
            }
            if entered {
                accepted += 1;
                on_plan = true;
            } else {
                if continuous {
                    unproved = unproved.union(&envelope(&entry.orbit));
                }
                skipped_orbits.push(entry.orbit);
            }
        }
        let Some(pass) = passes.get(index) else {
            break;
        };
        let cut = &pass.points;
        if cut.len() < 2 || cut.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!("Invalid level {} removing chord", level.level));
        }
        let lost_before = lost.len();
        if continuous {
            if !unproved.is_empty() && unproved.intersects(&envelope(cut)) {
                unproved = unproved.union(&envelope(cut));
                skipped.push(index);
                on_plan = false;
                continue;
            }
        } else if !skipped.is_empty() || !skipped_orbits.is_empty() || !lost.is_empty() {
            let earlier: Vec<&[Point]> = (0..index)
                .filter(|n| !skipped.contains(n))
                .map(|n| passes[n].plain.as_deref().unwrap_or(&passes[n].points))
                .collect();
            let missed: Vec<&[Point]> = skipped
                .iter()
                .map(|&n| passes[n].points.as_slice())
                .chain(skipped_orbits.iter().map(Vec::as_slice))
                .chain(lost.iter().map(Vec::as_slice))
                .collect();
            check()?;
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
        // Wavefront can recover a pass the judge refuses part-way: the
        // moves before the refused point are offered again on their own,
        // then the rest with that point left out. Only what stays refused
        // is reported.
        let mut pieces = std::collections::VecDeque::from([cut.clone()]);
        let mut plain = pass.plain.as_ref();
        let mut splits = 0;
        let mut whole = true;
        let mut cut_any = false;
        while let Some(piece) = pieces.pop_front() {
            check()?;
            let stay_down = stay_down.filter(|_| whole);
            let mut refused_at = None;
            let mut cut_ok = false;
            let start = piece[0];
            let arrived = tail.is_some_and(|p| p.xy() == start && p.z_chart_depth == depth);
            let mut admitted = None;
            // Keep the ordinary arrivals first. A failed cut has its own
            // split handling. Only a failed arrival can add a side lead.
            for fallback in [false, true] {
                let (approach, stay_down) = if fallback {
                    if continuous
                        || cut_ok
                        || refused_at.is_some()
                        || heights.outside_only
                        || arrived
                    {
                        break;
                    }
                    let Some(landing) = side_lead(judge, start) else {
                        break;
                    };
                    (Some(landing), None)
                } else {
                    let approach = if continuous || arrived {
                        None
                    } else {
                        outside(judge, start)
                    };
                    (approach, stay_down)
                };
                let to = approach.unwrap_or(start);
                let mut shifted;
                let stay_down = if let (Some(route), Some(_)) = (stay_down, approach)
                    && let Some(end) = route.last()
                    && same_xy(*end, start)
                {
                    shifted = route.to_vec();
                    *shifted.last_mut().unwrap() = to;
                    Some(shifted.as_slice())
                } else {
                    stay_down
                };
                let mut choice = choose(*tail, to, depth, level, heights, stay_down);
                choice.prefer_room(heights.rates, |a, b| room(judge, a, b));
                let order = choice.order(heights.rates);
                let mut tried = order.len();
                // Outside only, whether a way down may land at `to`: asked once,
                // and the same whatever the rates, so a way held back counts
                // as refused.
                for (attempt, &way) in order.iter().enumerate() {
                    let mut path = choice.candidate(way).to_vec();
                    if heights.outside_only
                        && path.iter().any(|point| point.z_chart_depth > depth)
                        && !*admitted.get_or_insert_with(|| {
                            let read =
                                level_footprint.get_or_insert_with(|| read_footprint(&*judge));
                            outside_footprint(read.as_ref(), to)
                        })
                    {
                        continue;
                    }
                    if approach.is_some() {
                        path.push(at(start, depth, MoveKind::Lead));
                    }
                    let arrival = path.len();
                    path.extend(
                        piece[1..]
                            .iter()
                            .map(|&point| at(point, depth, MoveKind::Cut)),
                    );
                    match try_offer(judge, *tail, &path, first_pass + accepted)? {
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
            }
            // A floor link can be blocked by a thin strip along the wall.
            // Offer a direct fed chord only from the previous accepted cut
            // at this depth. The planner must have kept its floor route,
            // and the live proof must pass for the direct chord itself.
            if !continuous
                && !cut_ok
                && refused_at.is_none()
                && !arrived
                && !heights.outside_only
                && !heights.full_retraction()
                && let Some((previous, route)) = tail.zip(stay_down)
                && previous.z_chart_depth == depth
                && route.last().is_some_and(|end| same_xy(*end, start))
                && floor_lead(judge, previous.xy(), start)
            {
                let path: Vec<_> = std::iter::once(at(start, depth, MoveKind::Lead))
                    .chain(
                        piece[1..]
                            .iter()
                            .map(|&point| at(point, depth, MoveKind::Cut)),
                    )
                    .collect();
                match try_offer(judge, *tail, &path, first_pass + accepted)? {
                    Ok(()) => {
                        *tail = path.last().copied();
                        cut_ok = true;
                        if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
                            eprintln!(
                                "wall floor lead accepted level={} from={:?} to={start:?}",
                                level.level,
                                previous.xy()
                            );
                        }
                    }
                    // Point zero is the lead itself. Any later refusal
                    // belongs to the original pass and can be split.
                    Err(refused) if refused > 0 => refused_at = Some(refused),
                    Err(_) => {}
                }
            }
            if cut_ok {
                accepted += 1;
                cut_any = true;
                continue;
            }
            // Never invent a new cutting chord, remove the roll-in, or
            // switch to the plain pass after a Continuous refusal.
            if continuous {
                unproved = unproved.union(&envelope(cut));
                whole = false;
                if admitted == Some(false) {
                    withheld += 1;
                }
                break;
            }
            // A corner revisit uses earlier chords of the same pass as
            // clearance and engagement evidence. Splitting may lose them.
            // Retry the original pass intact before any partial recovery.
            if refused_at.is_some()
                && let Some(base) = plain.take()
            {
                lost.push(piece);
                pieces.push_front(base.clone());
                continue;
            }
            if admitted == Some(false) {
                withheld += 1;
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
    check()?;
    if entries.next().is_some() {
        return Err("Level entry order does not match its passes".into());
    }
    let mut missed: Vec<Vec<Point>> = skipped
        .into_iter()
        .map(|n| passes[n].points.clone())
        .collect();
    missed.extend(skipped_orbits);
    missed.extend(lost);
    Ok(Driven {
        passes: accepted,
        missed,
        withheld,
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
    use chipwise_geom::{Aabb3, Point3, Unit3};
    use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;
    use chipwise_stockview::{AnalyticStock, DexelSettings, DexelStock, StockBlank};

    #[test]
    fn helix_takes_whole_chords_within_the_angle_and_keeps_its_floor_lap() {
        let orbit = [[0., 0.], [2., 0.], [2., 1.], [0., 1.], [0., 0.]];
        // A 7.5 mm run needs the final 1 + 2 mm chords in addition to a full lap.
        let angle = (1.0_f64 / 7.5).atan();
        let path = helix(&orbit, 1., 0., angle).unwrap();
        assert_eq!(path.len(), 1 + 6 + 4);
        assert_eq!(path[0].z_chart_depth, 1.);
        for edge in path[..=6].windows(2) {
            let run = (edge[1].x - edge[0].x).hypot(edge[1].y - edge[0].y);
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
            retract: None,
            feed: None,
            retraction: None,
            outside_only: false,
            ramp_angle: DEFAULT_RAMP_ANGLE,
            rates: super::super::rates(
                CLOCK.get_or_init(|| timer(15000.)),
                chipwise_cam::engine::OperationFrame {
                    frame: plane(0.),
                    axis: Unit3::Z,
                },
                3000.,
                [1000., 300., 500.],
            ),
            choices: None,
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
            RoughingPlanner::Continuous,
            &level(),
            &mut (),
            || false,
            |_, _, _| true,
            |_, _| panic!("unplanned rim lead"),
            |_, _| panic!("unplanned side lead"),
            |_, _, _| panic!("unplanned floor lead"),
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![
                crate::section::LevelPass {
                    points: original.clone(),
                    plain: Some(vec![[0., 0.], [3., 3.]]),
                },
                next.clone().into(),
                after.clone().into(),
                remote.clone().into(),
            ],
            vec![],
            vec![],
            &mut tail,
            heights(),
            0,
            &mut |_, _, path, _| {
                let cut = path.iter().position(|p| p.kind == MoveKind::Cut).unwrap();
                offers.push(path[cut..].iter().map(|p| p.xy()).collect::<Vec<_>>());
                if offers.len() == 1 {
                    Err(cut + 1)
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(offers, [original[1..].to_vec(), remote[1..].to_vec()]);
        assert_eq!(result.passes, 1);
        assert_eq!(result.missed, [original, next, after]);
        assert_eq!(tail.unwrap().xy(), remote[1]);
    }

    #[test]
    fn continuous_only_replaces_failed_travel_with_another_checked_arrival() {
        let first = vec![[0., 0.], [4., 0.]];
        let second = vec![[4., 1.], [5., 2.], [5., 5.]];
        let mut checked = Vec::new();
        let result = super::level(
            RoughingPlanner::Continuous,
            &level(),
            &mut (),
            || false,
            |_, _, _| true,
            |_, _| panic!("unplanned rim lead"),
            |_, _| panic!("unplanned side lead"),
            |_, _, _| panic!("unplanned floor lead"),
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![first, second.clone()],
            vec![],
            vec![None, Some(vec![second[0]])],
            &mut None,
            heights(),
            0,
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
                if checked.len() == 1 { Err(0) } else { Ok(()) }
            },
        )
        .unwrap();
        assert_eq!(checked, [MoveKind::Link, MoveKind::Retract]);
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
        let seconds = |link| rates.level_seconds(-5., &path, link);
        for (link, feed) in [(0..0, rates.feeds.cut), (0..2, rates.feeds.travel)] {
            let rate = chipwise_toolpath::Feed::PerMinute(feed);
            let legs = [
                ([-5., 1., 0.], [-5., 1., 8.], rate),
                ([-5., 1., 8.], [-5., 13., 8.], rate),
            ];
            assert_eq!(
                seconds(link.clone()),
                rates.timing.seconds(&legs, rates.feeds.travel)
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
                chipwise_toolpath::Feed::PerMinute(rates.feeds.travel),
            ),
        ];
        assert_eq!(
            seconds(1..2),
            rates.timing.seconds(&mixed, rates.feeds.travel)
        );
    }

    #[test]
    fn refused_corner_pass_retries_without_revisits_before_splitting() {
        let base = vec![[0., 0.], [2., 0.], [3., 1.], [3., 3.]];
        let mut proposal = base.clone();
        proposal.splice(3..3, [[3., 1.5], [2., 0.], [2.8, 0.5], [3., 1.]]);
        let mut offers = Vec::new();
        let result = super::level(
            RoughingPlanner::Wavefront,
            &level(),
            &mut (),
            || false,
            |_, _, _| true,
            |_, _| None,
            |_, _| None,
            |_, _, _| false,
            |_, _, _, [_, top]| top,
            |_| Some(Region2::default()),
            vec![crate::section::LevelPass {
                points: proposal.clone(),
                plain: Some(base.clone()),
            }],
            vec![],
            vec![],
            &mut None,
            heights(),
            0,
            &mut |_, _, path, _| {
                let cut = path.iter().position(|p| p.kind == MoveKind::Cut).unwrap();
                offers.push(path[cut..].iter().map(|p| p.xy()).collect::<Vec<_>>());
                if offers.len() == 1 { Err(cut) } else { Ok(()) }
            },
        )
        .unwrap();
        assert_eq!(offers, [proposal[1..].to_vec(), base[1..].to_vec()]);
        assert_eq!(result.passes, 1);
        // The real remaining stock determines what the retry left.
        assert_eq!(result.missed, [proposal]);
    }

    #[test]
    fn cancellation_during_an_offer_never_becomes_a_skipped_pass() {
        use std::cell::Cell;
        // Stop in an arrival, after an approved pass, or in a helix.
        // There must be no further offers, split retries or partial result.
        for (orbit, stop_at) in [(false, 1), (false, 2), (true, 1)] {
            let calls = Cell::new(0);
            let entries = if orbit {
                vec![HelixEntry {
                    before_pass: 0,
                    orbit: vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]],
                }]
            } else {
                vec![]
            };
            let result = super::level(
                RoughingPlanner::Wavefront,
                &level(),
                &mut (),
                || calls.get() >= stop_at,
                |_, _, _| true,
                |_, _| None,
                |_, _| None,
                |_, _, _| false,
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
                &mut |_, _, _, _| {
                    calls.set(calls.get() + 1);
                    if calls.get() >= stop_at {
                        Err(0)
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
        let rates = super::super::rates(&timing, frame, 3000., [1000., 300., 500.]);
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
        let fallback = order.iter().position(|&i| i == fastest_low).unwrap();
        choice.settle(&order, fallback);
        assert!(choice.holds(rates));
        let mut exact = choose(from, [0., 22.], -5., &level(), limits, None);
        exact.prefer_room(heights().rates, |_, _| panic!("exact travel"));
        assert!(exact.tight.is_empty());
    }

    #[test]
    fn a_wall_floor_lead_requires_its_planned_domain() {
        let exterior = vec![[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]];
        let exclusion = vec![[2.0, 1.0], [2.0, 3.0], [4.0, 3.0], [4.0, 1.0]];
        let domain = [exterior, exclusion];
        assert!(wall_chord_in_domain(&domain, [1.0, 0.5], [5.0, 0.5]));
        assert!(!wall_chord_in_domain(&domain, [1.0, 2.0], [5.0, 2.0]));
        assert!(!wall_chord_in_domain(&domain, [1.0, 0.5], [8.0, 0.5]));
    }

    #[test]
    fn a_refused_same_floor_arrival_can_feed_along_a_proved_wall() {
        use std::cell::Cell;

        let level = level();
        let from = [2.0, 0.0];
        let to = [2.0, 3.0];
        let end = [1.0, 4.0];
        let mut outside = heights();
        outside.outside_only = true;
        let mut full = heights();
        full.retraction = Some(Retraction::Full);
        for (heights, route, proof, expected_queries, expected_passes) in [
            (heights(), true, true, 1, 2),
            (heights(), true, false, 1, 1),
            (heights(), false, true, 0, 1),
            (outside, true, true, 0, 1),
            (full, true, true, 0, 1),
        ] {
            let mut accepted = Vec::<Vec<PathPoint>>::new();
            let queries = Cell::new(0);
            let driven = super::level(
                RoughingPlanner::Wavefront,
                &level,
                &mut accepted,
                || false,
                |_, _, _| true,
                |_, _| None,
                |_, _| None,
                |accepted, a, b| {
                    assert_eq!(accepted.len(), 1);
                    assert_eq!((a, b), (from, to));
                    queries.set(queries.get() + 1);
                    proof
                },
                |_, _, _, [_, top]| top,
                |_| Some(Region2::default()),
                vec![vec![[0.0, 0.0], from], vec![to, end]],
                vec![],
                vec![None, route.then(|| vec![[1.0, 2.0], to])],
                &mut None,
                heights,
                0,
                &mut |accepted, _, path, pass| {
                    if pass == 1 && !path.first().is_some_and(|p| p.kind == MoveKind::Lead) {
                        return Err(path
                            .iter()
                            .position(|p| p.xy() == to && p.z_chart_depth == level.depth)
                            .unwrap());
                    }
                    accepted.push(path.to_vec());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(queries.get(), expected_queries);
            assert_eq!(driven.passes, expected_passes);
            assert_eq!(driven.missed.len(), 2 - expected_passes);
            if expected_passes == 2 {
                assert_eq!(accepted[1].len(), 2);
                assert_eq!(accepted[1][0].kind, MoveKind::Lead);
                assert_eq!(accepted[1][0].xy(), to);
                assert_eq!(accepted[1][1].kind, MoveKind::Cut);
                assert_eq!(accepted[1][1].xy(), end);
            }
        }
    }

    #[test]
    fn finishing_chord_proves_one_relative_band() {
        let mut level = level();
        level.tool_radius = 1.0;
        level.stepover = 0.25;
        let stock = |y0, y1| {
            AnalyticStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::new(-1.0, y0, -0.2),
                    max: Point3::new(3.0, y1, 0.2),
                }),
                0.001,
            )
            .unwrap()
        };
        let frame = plane(0.0);
        let from = [0.0, 0.0];
        let to = [2.0, 0.0];
        let right = stock(-1.4, -0.9);
        let intrudes = stock(-1.4, -0.65);
        assert!(wall_band_clear(
            &right,
            &frame,
            from,
            to,
            &level,
            1.0,
            &|| false
        ));
        assert!(!wall_band_clear(
            &right,
            &frame,
            to,
            from,
            &level,
            1.0,
            &|| false
        ));
        assert!(!wall_band_clear(
            &intrudes,
            &frame,
            from,
            to,
            &level,
            1.0,
            &|| false
        ));
        assert!(!wall_band_clear(
            &right,
            &frame,
            from,
            to,
            &level,
            1.0,
            &|| true
        ));
    }

    #[test]
    fn an_outside_arrival_feeds_onto_the_rim_after_clearing_the_blank() {
        // Heat sink, 12 mm cutter. A link all the way to the first cut
        // took a sliver off the rim on the last 2% of the move (#394).
        let mut stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(0.0, 0.0, -28.0),
                max: Point3::new(65.0, 55.0, 0.0),
            }),
            0.01,
        )
        .unwrap();
        let outside =
            |stock: &AnalyticStock, point| outside_start(stock, &plane(-5.0), point, 6.0, 0.1);
        let start = [-4.03125, 13.73];
        let end = [-3.85, 14.07];
        let level = Level {
            tool_radius: 6.0,
            ..level()
        };
        for retraction in [None, Some(Retraction::Full)] {
            let mut refused_floor = false;
            let heights = Heights {
                retraction,
                ..heights()
            };
            let prior = [-8.0, 11.8];
            let mut tail = None;
            let result = super::level(
                RoughingPlanner::Wavefront,
                &level,
                &mut stock,
                || false,
                |_, _, _| true,
                outside,
                |_, _| None,
                |_, _, _| false,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![[-8.0, 8.0], prior], vec![start, end]],
                vec![],
                vec![None, Some(vec![prior, start])],
                &mut tail,
                heights,
                0,
                &mut |_, _, path, pass| {
                    if pass == 1 {
                        let (travel, cut) = path.split_at(path.len() - 2);
                        assert!(!travel.is_empty());
                        assert!(travel.iter().all(|point| point.x <= -6.0));
                        assert_eq!(cut[0].kind, MoveKind::Lead);
                        assert_eq!(cut[0].xy(), start);
                        assert_eq!(cut[1].kind, MoveKind::Cut);
                        assert_eq!(cut[1].xy(), end);
                        if travel.iter().all(|p| p.z_chart_depth == level.depth) {
                            // Refuse the shifted floor route. A lift must still
                            // land outside and feed to the same starting disc.
                            assert!(!refused_floor);
                            refused_floor = true;
                            return Err(0);
                        }
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(refused_floor, retraction.is_none());
            assert_eq!(result.passes, 2);
            assert!(result.missed.is_empty());
        }
        assert_eq!(outside(&stock, [10.0, 5.0]), None);
        // A clipped projection can put a grazing edge just outside
        // the disc. Reserve a cell there and leave clear air alone.
        assert!(outside(&stock, [-6.01, 5.0]).is_some());
        assert_eq!(outside(&stock, [-6.11, 5.0]), None);
        let corner = outside(&stock, [-3.0, -4.0]).unwrap();
        assert!((corner[0].hypot(corner[1]) - 6.1 - LINK_MARGIN).abs() < 1e-9);
    }

    #[test]
    fn round_bar_landing_follows_the_live_projection_at_depth() {
        let bar = AnalyticStock::new(
            StockBlank::Cylinder {
                start: Point3::new(-20.0, 0.0, 0.0),
                end: Point3::new(20.0, 0.0, 0.0),
                radius: 10.0,
            },
            0.01,
        )
        .unwrap();
        // At Z8, the half-width is six. A landing at Y9 is in the
        // bounding box. Below the axis it must also clear the widest lip.
        let land = |z, y| outside_start(&bar, &plane(z), [0.0, y], 3.0, 0.1);
        let [x, y] = land(8.0, 7.5).unwrap();
        assert!(x.abs() < 0.1 && (9.0..9.4).contains(&y));
        assert!(land(8.0, 10.5).is_none());
        assert!(land(-8.0, 7.5).is_none());
        assert!(land(-8.0, 11.5).unwrap()[1] > 13.0);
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

    /// A pass spanning this level either trims the side away or
    /// leaves a separate strip on the far side of the slot.
    fn slot(blank: &dyn StockView, x: f64) -> std::sync::Arc<dyn StockView> {
        let [from, to] = [-13.0, 13.0].map(|y| Point3::new(x, y, -5.0));
        cut(blank, from, to, 4.0)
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

    #[test]
    fn a_trimmed_rim_replaces_the_old_edge_but_a_second_island_blocks_the_lead() {
        let blank = slab();
        let trimmed = slot(&blank, 1.5);
        let land = |x| outside_start(trimmed.as_ref(), &plane(-5.0), [x, 0.0], 3.0, 0.1);
        assert_eq!(land(-1.0), None, "the initial rim is now air");
        let [x, y] = land(2.0).unwrap();
        assert!((0.1..0.5).contains(&x) && y.abs() < 0.1, "{x}, {y}");
        let split = slot(&blank, 4.0);
        assert_eq!(
            outside_start(split.as_ref(), &plane(-5.0), [5.0, 0.0], 3.0, 0.1),
            None
        );
    }

    #[test]
    fn a_pass_reads_the_preceding_pass_commit_on_the_same_level() {
        use std::sync::Arc;
        let mut stock: Arc<dyn StockView> = Arc::new(slab());
        let level = Level {
            tool_radius: 2.0,
            ..level()
        };
        let start = [-1.0, 0.0];
        let outside = |stock: &Arc<dyn StockView>, p| {
            outside_start(
                stock.as_ref(),
                &plane(level.depth),
                p,
                level.tool_radius,
                0.1,
            )
        };
        assert!(outside(&stock, start).is_some());
        let result = super::level(
            RoughingPlanner::Wavefront,
            &level,
            &mut stock,
            || false,
            |_, _, _| true,
            outside,
            |_, _| None,
            |_, _, _| false,
            |_, _, _, [_, top]| top,
            |_| None,
            vec![vec![[1.5, -13.0], [1.5, 13.0]], vec![start, [2.0, 0.0]]],
            vec![],
            vec![],
            &mut None,
            heights(),
            0,
            &mut |stock, _, path, pass| {
                if pass == 0 {
                    *stock = slot(stock.as_ref(), 1.5);
                } else {
                    assert!(!path.iter().any(|p| p.kind == MoveKind::Lead));
                    assert_eq!(path[path.len() - 2].xy(), start);
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(result.passes, 2);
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
                (0.75, MoveKind::Link),
                (2., MoveKind::Link),
                (9.75, MoveKind::Link)
            ]
        );
        assert!(offers[3..].iter().all(|&(z, _)| z >= 16.));
        let full = Heights {
            retraction: Some(Retraction::Full),
            ..low
        };
        assert!(crossings(full).iter().all(|&(z, _)| z >= 16.));
        let raised = Heights {
            retract: Some(11.),
            ..low
        };
        assert!(crossings(raised).iter().all(|&(z, _)| z >= 11.));
    }

    #[test]
    fn each_bend_in_a_floor_transfer_counts_and_an_unavailable_start_costs_no_leg() {
        let rates = heights().rates;
        let line = |x, y| at([x, y], -3., MoveKind::Link);
        let start = line(0., 0.);
        let turn = line(10., 0.);
        let end = line(10., 10.);
        let bent = rates.path_seconds(Some(start), &[turn, end]);
        let straight = rates.path_seconds(Some(start), &[line(20., 0.)]);
        assert!(bent > straight);
        assert_eq!(bent, rates.path_seconds(None, &[start, turn, end]));
        assert_eq!(rates.path_seconds(None, &[turn]), 0.);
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
            let floor = rates.path_seconds(from, &choice.floor.as_ref().unwrap().0);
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

    /// #575: an arrival stands through a feed edit until the way that won
    /// it changes. A pass ends at the origin, 5 mm deep, and the next
    /// starts 77.5 mm along X. At 1000 mm/s² the floor route takes
    /// 77.5/50 + 50/1000 = 1.6 s at 3000 mm/min. The quickest retract
    /// lifts 8 mm at the cut feed, v mm/s, crosses at 6000 mm/min, drops
    /// 7.5 mm at the travel feed and lands 0.5 mm at 300 mm/min:
    /// 8/v + v/1000 + 0.875 + 0.2 + 0.105 s. The two meet at v = 20, a cut
    /// feed of 1200 mm/min, below which the floor route goes first. The hop
    /// lifts 5.5 mm, crosses at the travel feed and drops 5 mm:
    /// 5.5/v + v/1000 + 1.6 + 0.15 + 0.105 s, quicker than the retract
    /// below 2.5/v = 0.675, a cut feed of 222.2 mm/min.
    #[test]
    fn a_feed_edit_keeps_an_arrival_until_its_winning_way_changes() {
        let clock = timer(6000.);
        // Vary the cut feed alone for the analytical crossover above.
        let rates = |cut| Rates {
            timing: &clock,
            feeds: super::super::prepared::Feeds {
                cut,
                ..heights().rates.feeds
            },
            ..heights().rates
        };
        let start = [77.5, 0.0];
        // The arrival at the second pass as the judge decided it, and
        // whether each way it was offered ran along the floor.
        let arrive = |cut: f64, refuse_floor: bool| {
            let choices = std::sync::Mutex::new(Vec::new());
            let heights = Heights {
                rates: rates(cut),
                choices: Some(&choices),
                ..heights()
            };
            let mut offered = Vec::new();
            let driven = super::level(
                RoughingPlanner::Wavefront,
                &level(),
                &mut (),
                || false,
                |_, _, _| true,
                |_, _| None,
                |_, _| None,
                |_, _, _| false,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![[-10.0, 0.0], [0.0, 0.0]], vec![start, [80.0, 0.0]]],
                vec![],
                vec![None, Some(vec![start])],
                &mut None,
                heights,
                0,
                &mut |_, _, path, pass| {
                    if pass == 1 {
                        let floor = path.iter().all(|point| point.z_chart_depth == -5.0);
                        offered.push(floor);
                        if floor && refuse_floor {
                            return Err(0);
                        }
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(driven.passes, 2);
            (choices.into_inner().unwrap().pop().unwrap(), offered)
        };
        // Either side of 1200 mm/min a fresh arrival tries the other way
        // first, and the one made on each side stands up to the crossover.
        let (floor, offered) = arrive(1199.0, false);
        assert_eq!(offered, [true]);
        assert!(floor.holds(rates(1199.0)) && floor.holds(rates(600.0)));
        assert!(!floor.holds(rates(1201.0)));
        let (lifted, offered) = arrive(1201.0, false);
        assert_eq!(offered, [false]);
        assert!(lifted.holds(rates(1201.0)) && lifted.holds(rates(4000.0)));
        // Increasing travel too makes the straight floor route faster.
        let faster_air =
            super::super::rates(&clock, heights().rates.frame, 3000., [4000., 300., 500.]);
        assert!(!lifted.holds(faster_air));
        assert!(!lifted.holds(rates(1199.0)));
        // A floor route the judge refused loses wherever it is tried, so
        // the retract that won still wins across 1200 mm/min. It stands
        // until the hop, which was not tried, would go before it.
        let (refused, offered) = arrive(1199.0, true);
        assert_eq!(offered, [true, false]);
        assert_ne!(refused.order(rates(1199.0)), refused.order(rates(1201.0)));
        assert!(refused.holds(rates(1201.0)) && refused.holds(rates(4000.0)));
        assert!(refused.holds(rates(223.0)));
        assert!(!refused.holds(rates(222.0)));
        // Undoing each edit finds the arrival as it was made.
        assert!(refused.holds(rates(1199.0)));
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
                RoughingPlanner::Wavefront,
                &level,
                &mut (),
                || false,
                |_, _, _| true,
                |_, _| None,
                |_, _| None,
                |_, _, _| false,
                |_, _, _, [_, top]| top,
                |_| None,
                vec![vec![orbit[0], [3.0, 0.0]]],
                vec![HelixEntry {
                    before_pass: 0,
                    orbit: orbit.clone(),
                }],
                vec![],
                &mut None,
                heights(),
                0,
                &mut |_, _, path, _| {
                    let Some(ramp) = path.iter().position(|p| p.kind == MoveKind::Ramp) else {
                        return Ok(());
                    };
                    // The arrival ends at the helix start.
                    let start = path[ramp - 1].z_chart_depth;
                    starts.push(start);
                    if refuse_low && near(start, low) {
                        // A way down to the start meets stock.
                        return Err(ramp - 1);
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
    /// travel feed and the helix keeps its slope. Where the stock proves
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
                RoughingPlanner::Wavefront,
                &level,
                &mut stock,
                || false,
                |_, _, _| true,
                |_, _| None,
                |_, _| None,
                |_, _, _| false,
                |stock, centre, reach, range| {
                    let lift = |[x, y]: Point, z| Some(Point3::new(x, y, z));
                    clear_above(stock.as_ref(), lift, centre, reach, 0.1, range)
                },
                |_| None,
                vec![vec![orbit[0], [10.0, 0.0]]],
                vec![HelixEntry {
                    before_pass: 0,
                    orbit: orbit.to_vec(),
                }],
                vec![],
                &mut None,
                heights(),
                0,
                &mut |_, _, path, _| {
                    if let Some(ramp) = path.iter().position(|p| p.kind == MoveKind::Ramp) {
                        if refuse_low && path[ramp - 1].z_chart_depth < top - 1e-6 {
                            return Err(ramp - 1);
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
        let slope = DEFAULT_RAMP_ANGLE.tan() + 1e-9;
        assert!(helix.windows(2).all(|w| {
            let run = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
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
            RoughingPlanner::Wavefront,
            level,
            &mut stock,
            || false,
            |_, _, _| true,
            |stock, start| outside_start(stock.as_ref(), &frame, start, radius, 0.1),
            |_, _| None,
            |_, _, _| false,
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
            &mut |stock, from, path, _| {
                if cancelled {
                    return Err(0);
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
                                | MoveKind::Link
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
                                return Err(index);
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

    #[test]
    fn a_shallow_rim_can_be_reached_from_the_cleared_corridor() {
        let level = Level {
            stepover: 0.5,
            ..level()
        };
        let frame = plane(level.depth + crate::tolerance::POSTED_TOLERANCE_MM);
        let pocket = |roof, floor, diameter| {
            let blank = DexelStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::new(-7.0, -9.0, -6.012475),
                    max: Point3::new(7.0, 9.0, roof),
                }),
                DexelSettings {
                    spacing: Some(0.025),
                    finish_tolerance: 0.01,
                },
            )
            .unwrap();
            cut(
                &blank,
                Point3::new(0.8, -12.0, floor),
                Point3::new(0.8, 12.0, floor),
                diameter,
            )
        };
        let land = |stock: &dyn StockView, to, roof| {
            side_lead(stock, &frame, to, &level, 0.04, roof, 0.5, || false)
        };
        let stock = pocket(-4.6, -5.15, 8.4);
        let start = [2.06, 0.0];
        assert!(outside_start(stock.as_ref(), &frame, start, level.tool_radius, 0.04).is_none());
        let landing = land(stock.as_ref(), start, -4.6)
            .expect("a shallow rim after a deeper cleared corridor");
        assert!(
            landing[0] < 2.0 && landing[0] > 1.7 && landing[1].abs() < 0.1,
            "{landing:?}"
        );
        assert!(land(stock.as_ref(), [2.3, 0.0], -4.6).is_none());
        let tall = pocket(-4.0, -5.15, 8.4);
        assert!(land(tall.as_ref(), start, -4.0).is_none());

        let same_floor = pocket(-4.6, -5.0, 8.4);
        let touches_floor = same_floor
            .occupied(Point3::new(0.0, 0.0, -5.05))
            .unwrap()
            .inside;
        let above_floor = same_floor
            .occupied(Point3::new(0.0, 0.0, -4.95))
            .unwrap()
            .inside;
        assert!(touches_floor && !above_floor);
        assert!(
            land(same_floor.as_ref(), start, -4.6).is_none(),
            "the remaining floor is inside the uncertainty of the lower cutter edge"
        );

        // Centre one Z row inside the lip so the reconstructed stock
        // can witness material between the two cutter tip planes.
        let lower = pocket(-4.612475, -5.15, 8.1);
        let lip = cut(
            lower.as_ref(),
            Point3::new(0.8, -12.0, -4.99995),
            Point3::new(0.8, 12.0, -4.99995),
            8.4,
        );
        assert!(
            lip.occupied(Point3::new(4.90, 0.0, -4.999975))
                .unwrap()
                .inside
        );
        let projected = lip.section_above(&frame, None, 0.04).unwrap();
        assert!(
            projected.region.signed_clearance(Point2::new(4.90, 0.0)) < 0.0,
            "the stock projection used to choose a launch reads air above the lip"
        );
        assert!(
            land(lip.as_ref(), start, -4.612475).is_none(),
            "material below the launch-read plane still controls engagement"
        );
    }

    /// Whether any accepted move removes stock on the way down.
    fn descends_cutting(offered: &Offered) -> bool {
        offered.iter().any(|(from, path)| {
            let mut previous = *from;
            path.iter().any(|&point| {
                let below = previous.is_some_and(|p| point.z_chart_depth < p.z_chart_depth);
                previous = Some(point);
                point.kind.is_entry()
                    || (below
                        && matches!(
                            point.kind,
                            MoveKind::Cut | MoveKind::Lead | MoveKind::WallContour
                        ))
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
        let descent = rates.path_seconds(Some(lift[n - 3]), &lift[n - 2..n - 1]);
        let drop = lift[n - 3].z_chart_depth - lift[n - 2].z_chart_depth;
        assert!(descent < drop / (rates.feeds.entry / 60.0) / 2.0);
    }
}
