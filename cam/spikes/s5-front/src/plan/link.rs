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

use super::{EPS, LINK_MARGIN};
use stock_route::Router;

pub(super) fn short_floor_link(
    from: PathPoint,
    path: &[PathPoint],
    depth: f64,
    radius: f64,
) -> bool {
    let to = path.last().copied().unwrap_or(from);
    from.z_chart_depth == depth
        && (to.x - from.x).hypot(to.y - from.y) <= 4.0 * radius
        && path
            .iter()
            .all(|p| p.kind == MoveKind::Link && p.z_chart_depth == depth)
}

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

pub(crate) fn lifted_path(
    from: PathPoint,
    target: PathPoint,
    stock: &ClearedColumns,
    transit: f64,
    rapid_floor: f64,
    across: impl IntoIterator<Item = Point>,
) -> Vec<PathPoint> {
    let mut path = Vec::with_capacity(5);
    let mut append = |point| {
        if !same_pose(path.last().copied().unwrap_or(from), point) {
            path.push(point);
        }
    };
    append(at(from.xy(), transit, MoveKind::Retract));
    let kind = if transit >= rapid_floor {
        MoveKind::Rapid
    } else {
        MoveKind::Link
    };
    for b in across {
        append(at(b, transit, kind));
    }
    // Use axial rapid descent only above the inflated stock certificate.
    let approach = if stock.outside_blank(target.xy(), target.xy()) {
        stock.clear_height(target.xy(), target.xy(), LINK_MARGIN) + LINK_MARGIN
    } else {
        stock.model.blank_max[2] + LINK_MARGIN
    };
    append(at(
        target.xy(),
        target.z_chart_depth.max(transit.min(approach)),
        MoveKind::Rapid,
    ));
    append(at(target.xy(), target.z_chart_depth, MoveKind::Link));
    path
}

/// Cutting air beats retracting: a stay-down route may take this much
/// longer than a lift and still be chosen.
const STAY_DOWN_BIAS: f64 = 1.5;

pub(crate) fn path_seconds(from: PathPoint, path: &[PathPoint], stock: &ClearedColumns) -> f64 {
    std::iter::once(from)
        .chain(path.iter().copied())
        .zip(path.iter().copied())
        .map(|(a, b)| posted_block_seconds(a, b, stock.model))
        .sum()
}

pub(super) struct Connections<'a> {
    pub(super) domain: &'a TravelDomain,
    section: SectionTravelStock,
    cursor: usize,
    level: &'a Level,
    rapid_floor: f64,
    router: Router,
    field_links: bool,
}

impl<'a> Connections<'a> {
    pub(super) fn new(
        level: &'a Level,
        domain: &'a TravelDomain,
        rapid_floor: f64,
    ) -> Result<Self, String> {
        Ok(Self {
            domain,
            section: SectionTravelStock::new(level, &[])?,
            cursor: 0,
            level,
            rapid_floor,
            router: Router::default(),
            field_links: false,
        })
    }

    pub(super) fn with_field_links(mut self, enabled: bool) -> Self {
        self.field_links = enabled;
        self
    }

    pub(super) fn connect(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &ClearedColumns,
    ) -> bool {
        self.connect_pass(output, target, stock, false)
    }

    pub(super) fn connect_pass(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &ClearedColumns,
        pocket_shortcut: bool,
    ) -> bool {
        self.connect_pass_proposed(output, target, stock, pocket_shortcut, None)
    }

    /// As `connect_pass`, but a certified `proposed` floor route wins unless
    /// the ordinary choice is more than `STAY_DOWN_BIAS` times faster.
    pub(super) fn connect_pass_proposed(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &ClearedColumns,
        pocket_shortcut: bool,
        proposed: Option<&[Point]>,
    ) -> bool {
        for chord in output[self.cursor..].windows(2) {
            self.section.stamp(chord[0], chord[1]);
        }
        self.cursor = output.len().saturating_sub(1);

        let from = *output.last().expect("connection needs an anchor");
        if same_pose(from, target) {
            return true;
        }
        let request = || choice::Request {
            from,
            to: target,
            depth: self.level.depth,
            radius: self.level.tool_radius,
            rapid_floor: self.rapid_floor,
            stock,
            section: &self.section,
            domain: self.domain,
        };
        let stay_down = proposed.and_then(|route| choice::proposed(request(), route));
        let chosen = choice::choose(
            request(),
            &mut self.router,
            pocket_shortcut,
            self.field_links,
        );
        if std::env::var_os("CHIPWISE_CAM_LINK_DEBUG").is_some() {
            eprintln!(
                "proposed-link level={} offered={} certified={} seconds={:?} other={:?}",
                self.level.level,
                proposed.is_some(),
                stay_down.is_some(),
                stay_down.as_ref().map(|s| s.1),
                chosen
                    .as_ref()
                    .map(|other| path_seconds(from, other, stock)),
            );
        }
        let path = match (stay_down, chosen) {
            (Some((route, seconds)), other)
                if other.as_ref().is_none_or(|other| {
                    seconds <= STAY_DOWN_BIAS * path_seconds(from, other, stock)
                }) =>
            {
                route
            }
            (_, Some(other)) => other,
            (_, None) => return false,
        };
        output.extend(path);
        true
    }

    /// The destination floor is the deepest point of the diagonal. Its
    /// inflated, cleared corridor bounds the complete interlevel sweep.
    pub(super) fn stay_down_to_level(
        &self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &ClearedColumns,
    ) -> bool {
        let from = *output.last().expect("level has a previous pose");
        if same_pose(from, target) {
            return true;
        }
        let [a, b] = [from.xy(), target.xy()];
        let depth = from.z_chart_depth.min(target.z_chart_depth);
        if (a[0] - b[0]).hypot(a[1] - b[1]) > (4.0 * self.level.tool_radius).min(30.0)
            || !self.domain.legal(a, b)
            || !stock.clear_link(a, b, depth)
        {
            return false;
        }
        output.push(PathPoint {
            kind: MoveKind::Link,
            ..target
        });
        true
    }

    /// A loaded lead can end at a station without a proved axial exit.
    /// Try earlier cleared stations on this floor before abandoning the cut.
    pub(super) fn find_retract_column(
        &mut self,
        output: &mut Vec<PathPoint>,
        stock: &ClearedColumns,
    ) -> bool {
        let Some(&from) = output.last() else {
            return true;
        };
        let depth = from.z_chart_depth;
        if stock.clear_posted_axial(from.xy(), depth) {
            return true;
        }
        let max_distance = (4.0 * self.level.tool_radius).min(30.0);
        let mut targets: Vec<_> = output
            .iter()
            .rev()
            .copied()
            .filter(|point| {
                point.z_chart_depth == depth
                    && point.xy() != from.xy()
                    && (point.x - from.x).hypot(point.y - from.y) <= max_distance
            })
            .collect();
        targets.sort_by(|a, b| {
            (a.x - from.x)
                .hypot(a.y - from.y)
                .total_cmp(&(b.x - from.x).hypot(b.y - from.y))
        });
        targets.dedup_by_key(|point| point.xy());
        targets.into_iter().any(|target| {
            stock.clear_posted_axial(target.xy(), depth)
                && self.connect_pass(output, target, stock, true)
        })
    }

    pub(super) fn rewind(&mut self) {
        *self = Self::new(self.level, self.domain, self.rapid_floor)
            .expect("level already supports clearance tracking")
            .with_field_links(self.field_links);
    }

    /// Full clearance transfer followed by a stock-checked, fed axial entry.
    pub(super) fn enter_from_above(
        &self,
        output: &mut Vec<PathPoint>,
        end: PathPoint,
        stock: &ClearedColumns,
    ) -> bool {
        let from = *output.last().expect("entry needs an anchor");
        if !stock.clear_posted_axial(from.xy(), from.z_chart_depth)
            || !stock.clear_posted_axial(end.xy(), end.z_chart_depth)
        {
            return false;
        }
        let high = self
            .rapid_floor
            .max(stock.model.blank_max[2] + LINK_MARGIN)
            .max(from.z_chart_depth)
            .max(end.z_chart_depth);
        let approach = at(end.xy(), high, MoveKind::Rapid);
        output.extend(lifted_path(
            from,
            approach,
            stock,
            high,
            self.rapid_floor,
            [end.xy()],
        ));
        if high > end.z_chart_depth {
            output.push(PathPoint {
                kind: MoveKind::Link,
                ..end
            });
        }
        true
    }
}
