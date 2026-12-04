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
        let request = choice::Request {
            from,
            to: target,
            depth: self.level.depth,
            radius: self.level.tool_radius,
            rapid_floor: self.rapid_floor,
            stock,
            section: &self.section,
            domain: self.domain,
        };
        let Some(path) = choice::choose(request, &mut self.router) else {
            return false;
        };
        output.extend(path);
        true
    }
}
