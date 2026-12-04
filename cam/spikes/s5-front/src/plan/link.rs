//! Assemble removal-free travel between the ordered cuts.

#[path = "link/choice.rs"]
mod choice;
#[path = "stock_route.rs"]
mod stock_route;

use crate::{
    certification::{SectionTravelStock, TravelDomain, posted_block_seconds},
    clearance::ClearedColumns,
    section::{Level, MoveKind, PathPoint, Point},
};

use super::{EPS, LINK_MARGIN, geometry::distance};
use stock_route::{Router, Search};

pub(super) fn at([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
    }
}

fn same_pose(a: PathPoint, b: PathPoint) -> bool {
    a.xy() == b.xy() && (a.z_chart_depth - b.z_chart_depth).abs() <= EPS
}

fn lifted_path(
    from: PathPoint,
    target: PathPoint,
    stock: &ClearedColumns,
    transit: f64,
    across: impl IntoIterator<Item = Point>,
) -> Vec<PathPoint> {
    let stock_top = stock.model.blank_max[2] + LINK_MARGIN;
    // Near an earlier cutter column, only the suffix above the inflated
    // stock certificate can be a rapid.
    let rapid_axial_z = |p| {
        if stock.outside_blank(p, p) {
            stock.clear_height(p, p, LINK_MARGIN) + LINK_MARGIN
        } else {
            stock_top
        }
    };
    let mut path = Vec::with_capacity(5);
    let release = rapid_axial_z(from.xy());
    if from.z_chart_depth < release {
        path.push(at(from.xy(), transit.min(release), MoveKind::Link));
    }
    path.push(at(from.xy(), transit, MoveKind::Retract));
    let mut a = from.xy();
    for b in across {
        let kind = if transit >= stock_top || stock.outside_blank(a, b) {
            MoveKind::Rapid
        } else {
            MoveKind::Link
        };
        path.push(at(b, transit, kind));
        a = b;
    }
    let approach = rapid_axial_z(target.xy());
    if target.z_chart_depth < approach {
        path.push(at(target.xy(), transit.min(approach), MoveKind::Rapid));
        path.push(at(target.xy(), target.z_chart_depth, MoveKind::Link));
    } else {
        path.push(at(target.xy(), target.z_chart_depth, MoveKind::Rapid));
    }
    path
}

pub(super) struct Connections<'a> {
    pub(super) domain: &'a TravelDomain,
    section: SectionTravelStock,
    cursor: usize,
    level: &'a Level,
    router: Router,
}

impl<'a> Connections<'a> {
    pub(super) fn new(level: &'a Level, domain: &'a TravelDomain) -> Result<Self, String> {
        Ok(Self {
            domain,
            section: SectionTravelStock::new(level, &[])?,
            cursor: 0,
            level,
            router: Router::default(),
        })
    }

    pub(super) fn connect(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &ClearedColumns,
    ) -> bool {
        for chord in output[self.cursor..].windows(2) {
            self.section.stamp(chord[0], chord[1]);
        }
        self.cursor = output.len().saturating_sub(1);

        let from = *output.last().expect("connection needs an anchor");
        if same_pose(from, target) {
            return true;
        }
        let Some((path, seconds)) = self.connection(from, target, stock) else {
            return false;
        };
        let request = choice::Request {
            from,
            to: target,
            depth: self.level.depth,
            radius: self.level.tool_radius,
            stock,
            section: &self.section,
            domain: self.domain,
        };
        for point in choice::choose(request, seconds).unwrap_or(path) {
            if !same_pose(*output.last().unwrap(), point) {
                output.push(point);
            }
        }
        true
    }

    fn connection(
        &mut self,
        from: PathPoint,
        to: PathPoint,
        stock: &ClearedColumns,
    ) -> Option<(Vec<PathPoint>, f64)> {
        let radius = self.level.tool_radius;
        let depth = self.level.depth;
        let [a, b] = [from.xy(), to.xy()];
        let rate_path = |points: &[PathPoint]| {
            std::iter::once(from)
                .chain(points.iter().copied())
                .zip(points.iter().copied())
                .map(|(a, b)| posted_block_seconds(a, b, stock.model))
                .sum::<f64>()
        };
        let lift = stock.clear_arrival(b, to.z_chart_depth).then(|| {
            let end_height = from.z_chart_depth.max(to.z_chart_depth);
            let clear = stock.clear_height(a, b, LINK_MARGIN) + LINK_MARGIN;
            let section_blocks =
                self.section.at_plane(end_height) && a != b && !self.section.clear(a, b);
            let transit = if clear > end_height || section_blocks {
                clear.max(end_height + 1.0)
            } else {
                end_height
            };
            let direct = lifted_path(from, to, stock, transit, [b]);
            let direct_time = rate_path(&direct);
            let shelf = (stock
                .clear_height(a, a, LINK_MARGIN)
                .max(stock.clear_height(b, b, LINK_MARGIN))
                + LINK_MARGIN)
                .max(end_height + 1.0);
            if shelf + 0.2 < transit
                && let Search::Found(route) =
                    self.router
                        .search(stock, self.domain, a, b, shelf - LINK_MARGIN, radius)
            {
                let lower = lifted_path(from, to, stock, shelf, route);
                let lower_time = rate_path(&lower);
                if lower_time < direct_time {
                    return (lower, lower_time);
                }
            }
            (direct, direct_time)
        });
        if (from.z_chart_depth - depth).abs() > EPS || (to.z_chart_depth - depth).abs() > EPS {
            return lift;
        }

        let clear = |a, b| {
            self.domain.legal(a, b)
                && self.section.clear(a, b)
                && (stock.clear_link(a, b, depth)
                    || stock.retraces_cut(a, b, depth)
                    || stock.clear_fed_strip(a, b, depth)
                    || stock.exterior_leg(a, b, depth))
        };
        let edges = |route: &[Point]| {
            std::iter::once(a)
                .chain(route.iter().copied())
                .zip(route.iter().copied())
                .collect::<Vec<_>>()
        };
        let kind = |a, b| {
            if stock.outside_blank(a, b) && stock.clear_link(a, b, depth) {
                MoveKind::Rapid
            } else {
                MoveKind::Link
            }
        };
        let rate_route = |route: &[Point]| {
            edges(route)
                .into_iter()
                .map(|(a, b)| {
                    posted_block_seconds(
                        at(a, depth, MoveKind::Link),
                        at(b, depth, kind(a, b)),
                        stock.model,
                    )
                })
                .sum::<f64>()
        };
        let mut search = if clear(a, b) {
            Search::Found(vec![b])
        } else {
            self.router
                .with_retrace(stock, self.domain, a, b, depth, radius)
        };
        if distance(a, b) > radius && !stock.outside_blank(a, b) {
            let section_clear = |route: &[Point]| {
                edges(route)
                    .into_iter()
                    .all(|(a, b)| self.section.clear(a, b))
            };
            for route in self
                .router
                .around_blank(stock, self.domain, a, b, depth, radius)
            {
                if section_clear(&route)
                    && !matches!(&search, Search::Found(prior) if section_clear(prior) && rate_route(prior) <= rate_route(&route))
                {
                    search = Search::Found(route);
                }
            }
        }
        if let Search::Found(route) = search
            && edges(&route).into_iter().all(|(a, b)| clear(a, b))
        {
            let path: Vec<_> = edges(&route)
                .into_iter()
                .map(|(a, b)| at(b, depth, kind(a, b)))
                .collect();
            let seconds = rate_path(&path);
            if lift
                .as_ref()
                .is_none_or(|(_, lift_time)| seconds <= *lift_time)
            {
                return Some((path, seconds));
            }
        }
        lift
    }
}
