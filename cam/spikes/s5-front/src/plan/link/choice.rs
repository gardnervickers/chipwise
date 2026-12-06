//! Compare floor connections on the committed stock without stamping travel.

use crate::{
    certification::{SectionTravelStock, TravelDomain, posted_block_seconds},
    clearance::ClearedColumns,
    section::{MoveKind, PathPoint, Point},
    tolerance::posted_coordinate,
};

use super::{
    super::{
        EPS, LINK_MARGIN,
        geometry::{add, distance, left, scale, sub, unit},
        link::{at, lifted_path, path_seconds, short_floor_link},
    },
    stock_route::{Router, Search},
};

const MAX_FED_AIR_DIAMETERS: f64 = 4.0;
const PORTAL_DIRECTIONS: u32 = 16;
const PORTAL_LIMIT: usize = 4;

struct Choice {
    points: Vec<PathPoint>,
    seconds: f64,
    fed_air_mm: f64,
}

pub(super) struct Request<'a> {
    pub from: PathPoint,
    pub to: PathPoint,
    pub depth: f64,
    pub radius: f64,
    pub rapid_floor: f64,
    pub stock: &'a ClearedColumns,
    pub section: &'a SectionTravelStock,
    pub domain: &'a TravelDomain,
}

impl Request<'_> {
    fn inflated(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && self.stock.clear_link(a, b, self.depth)
            && self.section.clear(a, b)
    }

    fn fed_air(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && a.map(posted_coordinate) != b.map(posted_coordinate)
            && ((self.stock.retraces_cut(a, b, self.depth)
                && self.stock.retraces_posted_cut(a, b, self.depth))
                || (self.section.fed_travel_clear_at_true_radius(a, b)
                    && (self.stock.clear_link(a, b, self.depth)
                        || (self.stock.exterior_leg(a, b, self.depth)
                            && self.stock.posted_exterior_leg(a, b, self.depth))
                        || (self.stock.clear_fed_strip(a, b, self.depth)
                            && self.stock.clear_posted_fed_strip(a, b, self.depth)))))
    }

    fn price(&self, points: Vec<PathPoint>, stays_down: bool) -> Choice {
        let mut from = self.from;
        let mut fed_air_mm = 0.0;
        if stays_down {
            for &to in &points {
                if to.kind == MoveKind::Link && !self.stock.outside_blank(from.xy(), to.xy()) {
                    fed_air_mm += distance(from.xy(), to.xy());
                }
                from = to;
            }
        }
        let seconds = path_seconds(self.from, &points, self.stock);
        Choice {
            points,
            seconds,
            fed_air_mm,
        }
    }

    fn portals(&self, from: Point, toward: Point) -> Vec<Point> {
        if self.inflated(from, from) {
            return vec![from];
        }
        let basis = unit(sub(toward, from));
        let normal = left(basis);
        let mut points = Vec::new();
        for fraction in [1.0 / 12.0, 1.0 / 6.0, 1.0 / 3.0, 0.5, 1.0] {
            for i in 0..PORTAL_DIRECTIONS {
                let angle = f64::from(i) * std::f64::consts::TAU / f64::from(PORTAL_DIRECTIONS);
                let direction = add(scale(basis, angle.cos()), scale(normal, angle.sin()));
                let pose = add(from, scale(direction, self.radius * fraction));
                if self.inflated(pose, pose) && self.fed_air(from, pose) {
                    points.push(pose);
                }
            }
        }
        let time = |a, b| {
            posted_block_seconds(
                at(a, self.depth, MoveKind::Link),
                at(b, self.depth, MoveKind::Link),
                self.stock.model,
            )
        };
        let score = |p| time(from, p) + time(p, toward);
        points.sort_by(|&a, &b| score(a).total_cmp(&score(b)));
        points.truncate(PORTAL_LIMIT);
        points
    }

    fn floor_route(&self, route: &[Point], air_only: bool) -> Option<Choice> {
        let mut a = self.from.xy();
        let mut start = 0;
        let mut points = Vec::new();
        while start < route.len() {
            let next = (start..route.len()).rev().find(|&i| {
                a == route[i]
                    || ((!air_only || self.stock.outside_blank(a, route[i]))
                        && self.fed_air(a, route[i]))
            })?;
            let b = route[next];
            if a != b {
                let kind = if self.depth >= self.rapid_floor
                    && self.stock.outside_blank(a, b)
                    && self.stock.clear_link(a, b, self.depth)
                {
                    MoveKind::Rapid
                } else {
                    MoveKind::Link
                };
                points.push(at(b, self.depth, kind));
            }
            a = b;
            start = next + 1;
        }
        (a == self.to.xy() && !points.is_empty()).then(|| self.price(points, true))
    }

    fn air_loop(&self) -> Option<Choice> {
        let [a, b] = [self.from.xy(), self.to.xy()];
        let bounds = &self.stock.model;
        let margin = self.radius + 2.0 * LINK_MARGIN;
        let mut best = None::<Choice>;
        let mut offer = |points: &[Point]| {
            if let Some(choice) = self.floor_route(points, true)
                && best
                    .as_ref()
                    .is_none_or(|other| choice.seconds < other.seconds)
            {
                best = Some(choice);
            }
        };
        offer(&[b]);
        for axis in 0..2 {
            let cross = 1 - axis;
            let mut elbow = a;
            elbow[cross] = b[cross];
            offer(&[elbow, b]);
            for rail in [
                bounds.blank_min[cross] - margin,
                bounds.blank_max[cross] + margin,
            ] {
                let [mut first, mut last] = [a, b];
                first[cross] = rail;
                last[cross] = rail;
                offer(&[first, last, b]);
            }
        }
        best
    }
}

/// Certifies a planner's own floor route, returning it with its duration.
pub(super) fn proposed(query: Request<'_>, route: &[Point]) -> Option<(Vec<PathPoint>, f64)> {
    if query.from.z_chart_depth != query.depth || query.to.z_chart_depth != query.depth {
        return None;
    }
    let choice = query.floor_route(route, false);
    if choice.is_none() && std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
        // Report the first hop that fails, and which check refuses it.
        let mut a = query.from.xy();
        for (i, &b) in route.iter().enumerate() {
            if a != b && !query.fed_air(a, b) {
                eprintln!(
                    "proposed-link refused hop={i}/{} len={:.3} legal={} section={} clear_link={} strip={} exterior={} retrace={}",
                    route.len(),
                    distance(a, b),
                    query.domain.legal(a, b),
                    query.section.fed_travel_clear_at_true_radius(a, b),
                    query.stock.clear_link(a, b, query.depth),
                    query.stock.clear_fed_strip(a, b, query.depth),
                    query.stock.exterior_leg(a, b, query.depth),
                    query.stock.retraces_cut(a, b, query.depth),
                );
                break;
            }
            a = b;
        }
    }
    let choice = choice?;
    Some((choice.points, choice.seconds))
}

/// Prefer a certified floor transfer for nearby pocket stretches, using the
/// same floor-route budget as the ordinary motion-time choice.
/// At equal cost, keep the earlier candidate: floor, minimum lift, full retract.
pub(super) fn choose(
    query: Request<'_>,
    router: &mut Router,
    pocket_shortcut: bool,
    field_links: bool,
) -> Option<Vec<PathPoint>> {
    let Request {
        from,
        to,
        depth,
        radius,
        rapid_floor,
        stock,
        domain,
        ..
    } = query;
    let [a, b] = [from.xy(), to.xy()];
    let max_fed_mm = MAX_FED_AIR_DIAMETERS * 2.0 * radius;
    let at_floor = from.z_chart_depth == depth && to.z_chart_depth == depth && a != b;
    let floor_budget = if field_links {
        (4.0 * radius).min(30.0)
    } else {
        4.0 * radius
    };
    let nearby = distance(a, b) <= floor_budget;
    let within_floor_budget = |route: &Choice| {
        std::iter::once(from)
            .chain(route.points.iter().copied())
            .zip(route.points.iter())
            .map(|(a, b)| distance(a.xy(), b.xy()))
            .sum::<f64>()
            <= floor_budget
    };
    if field_links
        && nearby
        && at_floor
        && stock.outside_blank(a, a)
        && stock.outside_blank(b, b)
        && let Some(route) = query.air_loop().filter(within_floor_budget)
    {
        return Some(route.points);
    }
    let prefer_floor = (pocket_shortcut || field_links) && at_floor && nearby;
    if prefer_floor && query.fed_air(a, b) {
        return Some(vec![at(b, depth, MoveKind::Link)]);
    }
    let mut best: Option<Choice> = None;
    let offer = |best: &mut Option<Choice>, choice: Option<Choice>| {
        if let Some(choice) = choice
            && choice.fed_air_mm <= max_fed_mm
            && best
                .as_ref()
                .is_none_or(|best| choice.seconds + EPS < best.seconds)
        {
            *best = Some(choice);
        }
    };
    let mut shortcut = None;
    let mut floor_offer = |choice: Option<Choice>| {
        let choice = choice.filter(|route| !field_links || within_floor_budget(route));
        if prefer_floor
            && choice.as_ref().is_some_and(|route| {
                field_links || short_floor_link(from, &route.points, depth, radius)
            })
        {
            offer(&mut shortcut, choice);
        } else {
            offer(&mut best, choice);
        }
    };
    if at_floor && (!field_links || nearby) && domain.legal(a, a) && domain.legal(b, b) {
        let near = distance(a, b) <= max_fed_mm;
        let exterior = stock.outside_blank(a, b);
        let direct = (near || exterior) && query.fed_air(a, b);
        if direct {
            floor_offer(query.floor_route(&[b], false));
        } else {
            if let Search::Found(route) = router.with_retrace(stock, domain, a, b, depth, radius) {
                floor_offer(query.floor_route(&route, false));
            }
            for route in router.around_blank(stock, domain, a, b, depth, radius) {
                floor_offer(query.floor_route(&route, false));
            }
            if near {
                let first = query.portals(a, b);
                let last = query.portals(b, a);
                for &start in &first {
                    for &end in &last {
                        let route = if start == end || query.fed_air(start, end) {
                            Search::Found(vec![end])
                        } else {
                            router.search(stock, domain, start, end, depth, radius)
                        };
                        if let Search::Found(middle) = route {
                            let mut points = vec![start];
                            points.extend(middle);
                            points.push(b);
                            floor_offer(query.floor_route(&points, false));
                        }
                    }
                }
            }
        }
    }
    if let Some(shortcut) = shortcut {
        return Some(shortcut.points);
    }
    if stock.clear_arrival(b, to.z_chart_depth)
        && (!field_links || stock.clear_posted_axial(a, from.z_chart_depth))
    {
        let end_height = from.z_chart_depth.max(to.z_chart_depth);
        let minimum_lift = if at_floor {
            end_height + 1.0
        } else {
            end_height
        };
        let minimum = (stock.clear_height(a, b, LINK_MARGIN) + LINK_MARGIN).max(minimum_lift);
        let lift = |height, route| lifted_path(from, to, stock, height, rapid_floor, route);
        if field_links {
            let height = if nearby {
                minimum
            } else {
                minimum.max(stock.model.blank_max[2] + LINK_MARGIN)
            };
            let low = lift(height, vec![b]);
            if !nearby && rapid_floor > height {
                let rapid = lift(rapid_floor, vec![b]);
                if path_seconds(from, &rapid, stock) < path_seconds(from, &low, stock) {
                    return Some(rapid);
                }
            }
            return Some(low);
        }

        offer(&mut best, Some(query.price(lift(minimum, vec![b]), false)));
        let shelf = (stock
            .clear_height(a, a, LINK_MARGIN)
            .max(stock.clear_height(b, b, LINK_MARGIN))
            + LINK_MARGIN)
            .max(minimum_lift);
        if shelf + 0.2 < minimum
            && let Search::Found(route) =
                router.search(stock, domain, a, b, shelf - LINK_MARGIN, radius)
        {
            offer(&mut best, Some(query.price(lift(shelf, route), false)));
        }
        let full_height = rapid_floor.max(stock.model.blank_max[2] + LINK_MARGIN);
        if a != b && full_height > minimum + EPS {
            offer(
                &mut best,
                Some(query.price(lift(full_height, vec![b]), false)),
            );
        }
    }
    best.map(|choice| choice.points)
}
