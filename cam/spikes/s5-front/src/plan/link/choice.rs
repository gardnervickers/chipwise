//! Compare floor connections on the committed stock without stamping travel.

use std::sync::OnceLock;

use crate::{
    clearance::ClearedColumns,
    eval::{SectionTravelStock, TravelDomain, posted_block_seconds, posted_rapid_seconds},
    section::{MoveKind, PathPoint, Point},
    tolerance::posted_coordinate,
};

use super::{
    super::{
        EPS, LINK_MARGIN,
        geometry::{add, distance, left, scale, sub, unit},
        motion::{at, lifted_path},
    },
    stock_route::{Router, Search},
};

const MAX_FED_AIR_DIAMETERS: f64 = 4.0;
const PORTAL_DIRECTIONS: u32 = 16;
const PORTAL_LIMIT: usize = 4;

pub(in crate::plan) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::spike_flag("S5_LINK_CHOICE").is_some_and(|value| value == "1"))
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::plan) enum Kind {
    DirectFed,
    Routed,
    MinimumLift,
    FullRetract,
}

impl Kind {
    pub(in crate::plan) fn stays_down(self) -> bool {
        matches!(self, Self::DirectFed | Self::Routed)
    }

    pub(in crate::plan) fn reason(self) -> &'static str {
        match self {
            Self::DirectFed => "certified_direct_fed_air",
            Self::Routed => "certified_routed_fed_air",
            Self::MinimumLift => "minimum_lift_faster",
            Self::FullRetract => "full_retract_faster",
        }
    }
}

pub(in crate::plan) struct Choice {
    pub points: Vec<PathPoint>,
    pub kind: Kind,
    pub seconds: f64,
    pub fed_air_mm: f64,
    pub lower_shelf: bool,
}

pub(in crate::plan) struct Request<'a> {
    pub from: PathPoint,
    pub to: PathPoint,
    pub depth: f64,
    pub radius: f64,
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

    fn price(&self, kind: Kind, points: Vec<PathPoint>, lower_shelf: bool) -> Choice {
        let mut from = self.from;
        let mut seconds = 0.0;
        let mut fed_air_mm = 0.0;
        for &to in &points {
            seconds += posted_block_seconds(from, to, self.stock.model);
            if kind.stays_down() && to.kind == MoveKind::Link {
                fed_air_mm += distance(from.xy(), to.xy());
            }
            from = to;
        }
        Choice {
            points,
            kind,
            seconds,
            fed_air_mm,
            lower_shelf,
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

    fn floor_route(&self, route: &[Point]) -> Option<Choice> {
        let mut a = self.from.xy();
        let mut start = 0;
        let mut points = Vec::new();
        while start < route.len() {
            let next = (start..route.len())
                .rev()
                .find(|&i| a == route[i] || self.fed_air(a, route[i]))?;
            let b = route[next];
            if a != b {
                let kind =
                    if self.stock.outside_blank(a, b) && self.stock.clear_link(a, b, self.depth) {
                        MoveKind::Rapid
                    } else {
                        MoveKind::Link
                    };
                points.push(at(b, self.depth, kind));
            }
            a = b;
            start = next + 1;
        }
        (a == self.to.xy() && !points.is_empty()).then(|| self.price(Kind::Routed, points, false))
    }
}

/// Find the least exact-stop cost among certified same-floor travel options.
/// Pass the existing connection's cost to retain it when none of the offered
/// options improves it. Both poses must be at the exact certificate depth.
/// Each returned floor chord is proved removal-free.
pub(in crate::plan) fn choose(query: Request<'_>, existing_seconds: f64) -> Option<Choice> {
    choose_with_policy(query, existing_seconds, true)
}

/// Reuse the posted floor certificates when the caller treats axial travel
/// as a separate fallback.
pub(in crate::plan) fn choose_stay_down(query: Request<'_>) -> Option<Choice> {
    choose_with_policy(query, f64::INFINITY, false)
}

pub(in crate::plan) fn choose_with_policy(
    query: Request<'_>,
    existing_seconds: f64,
    allow_lift: bool,
) -> Option<Choice> {
    let Request {
        from,
        to,
        depth,
        radius,
        stock,
        domain,
        ..
    } = query;
    let [a, b] = [from.xy(), to.xy()];
    if from.z_chart_depth != depth
        || to.z_chart_depth != depth
        || a == b
        || !domain.legal(a, a)
        || !domain.legal(b, b)
    {
        return None;
    }
    let max_fed_mm = MAX_FED_AIR_DIAMETERS * 2.0 * radius;
    let mut best: Option<Choice> = None;
    let mut offer = |choice: Option<Choice>| {
        if let Some(choice) = choice
            && choice.fed_air_mm <= max_fed_mm
            && choice.seconds + EPS < best.as_ref().map_or(existing_seconds, |best| best.seconds)
        {
            best = Some(choice);
        }
    };
    let mut router = Router::default();
    let direct = distance(a, b) <= max_fed_mm && query.fed_air(a, b);
    if direct {
        offer(Some(query.price(
            Kind::DirectFed,
            vec![at(b, depth, MoveKind::Link)],
            false,
        )));
    }
    if posted_rapid_seconds(from, to) < existing_seconds {
        if !direct {
            if let Search::Found(route) = router.with_retrace(stock, domain, a, b, depth, radius) {
                offer(query.floor_route(&route));
            }
            for route in router.around_blank(stock, domain, a, b, depth, radius) {
                offer(query.floor_route(&route));
            }
            if distance(a, b) <= max_fed_mm {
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
                            offer(query.floor_route(&points));
                        }
                    }
                }
            }
        } else if stock.outside_blank(a, b) && stock.clear_link(a, b, depth) {
            offer(query.floor_route(&[b]));
        }
    }
    if allow_lift && stock.clear_arrival(b, depth) {
        let full_height = stock.model.blank_max[2] + LINK_MARGIN;
        let clear_height = stock.clear_height(a, b, LINK_MARGIN) + LINK_MARGIN;
        let minimum = if clear_height > depth || !query.section.clear(a, b) {
            clear_height.max(depth + 1.0)
        } else {
            depth
        };
        // A zero-height lift would bypass the floor domain and air-length
        // checks. Floor chords only enter through the floor candidates above.
        if minimum > depth + EPS {
            let path = lifted_path(from, to, stock, minimum, [b]);
            offer(Some(query.price(Kind::MinimumLift, path, false)));
        }
        let shelf = (stock
            .clear_height(a, a, LINK_MARGIN)
            .max(stock.clear_height(b, b, LINK_MARGIN))
            + LINK_MARGIN)
            .max(depth + 1.0);
        if shelf + 0.2 < minimum
            && let Search::Found(route) =
                router.search(stock, domain, a, b, shelf - LINK_MARGIN, radius)
        {
            let path = lifted_path(from, to, stock, shelf, route);
            offer(Some(query.price(Kind::MinimumLift, path, true)));
        }
        if full_height > depth + EPS {
            let path = lifted_path(from, to, stock, full_height, [b]);
            offer(Some(query.price(Kind::FullRetract, path, false)));
        }
    }
    best
}
