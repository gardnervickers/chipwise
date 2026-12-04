//! Recover a pass start using conservative, climb-certified lead cuts.

use crate::{
    clearance::ClearedColumns,
    section::{Level, MoveKind, PathPoint, Point},
};

use super::{
    EPS, LINK_MARGIN,
    geometry::{add, distance, dot, left, scale, sub, unit},
    link::{Connections, at},
};

#[path = "entry/staged_arrival.rs"]
mod staged;
use staged::LeadCheck;

pub(super) fn recover_open_lead(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut ClearedColumns,
    level: &Level,
    connections: &mut Connections<'_>,
) -> bool {
    let heading = unit(sub(next.xy(), end.xy()));
    let radius = level.tool_radius;
    let domain = connections.domain;
    let depth = end.z_chart_depth;
    let nearby = [
        (0.05, 0.0),
        (0.10, 0.0),
        (0.25, 0.0),
        (0.50, 0.0),
        (1.0, 0.0),
        (0.50, 0.06),
        (0.90, 0.12),
        (1.35, 0.25),
        (1.8, 0.35),
        (0.15, 0.08),
        (0.4, 0.20),
        (0.8, 0.38),
        (1.4, 0.68),
        (2.5, 1.0),
    ];
    let candidates = nearby.into_iter().map(|(back, side)| {
        add(
            sub(end.xy(), scale(heading, back * radius)),
            scale(left(heading), side * radius),
        )
    });
    let rails = stock.rail_arrivals(end.xy(), depth);
    let model = stock.model;
    let edge_starts = (0..2).flat_map(|axis| {
        let along = 1 - axis;
        [
            model.blank_min[axis] - radius - LINK_MARGIN,
            model.blank_max[axis] + radius + LINK_MARGIN,
        ]
        .into_iter()
        .filter(move |&boundary| (boundary - end.xy()[axis]).abs() <= 1.5 * radius)
        .flat_map(move |boundary| {
            [0.35, 0.7, 1.25, 2.0].into_iter().map(move |back| {
                let mut start = end.xy();
                start[axis] = boundary;
                start[along] -= heading[along].signum() * back * radius;
                start
            })
        })
    });
    let mut projected =
        std::iter::once_with(|| stock.nearby_floor_arrivals(end.xy(), heading, depth)).flatten();
    let alternate = [0.10, 0.28, 0.55, 0.85, 1.25]
        .into_iter()
        .flat_map(|offset| {
            [0.0, 0.40, -0.30, 0.75, -0.70, 1.2]
                .into_iter()
                .map(move |angle: f64| {
                    let direction = add(
                        scale(heading, angle.cos()),
                        scale(left(heading), -angle.sin()),
                    );
                    sub(end.xy(), scale(direction, offset * radius))
                })
        });
    let mut tried = Vec::new();
    let starts = rails.into_iter().chain(candidates).chain(edge_starts);
    // Evaluate likely departures first. The indexed sweep search can be
    // expensive and should run only after those departures fail.
    let mut choice = |start: Point, stock: &ClearedColumns| {
        if tried.contains(&start) {
            return None;
        }
        tried.push(start);
        let advance = sub(end.xy(), start);
        let length = distance(start, end.xy());
        if length < EPS
            || dot(heading, unit(advance)) < -0.05
            || !domain.legal(start, end.xy())
            || !stock.clear_arrival(start, depth)
        {
            return None;
        }
        let engaged = LeadCheck::new(stock, domain, level).check_climb(start, end.xy(), None)?;
        (engaged || stock.clear_link(start, end.xy(), depth)).then_some((start, engaged))
    };
    let selected = starts
        .into_iter()
        .find_map(|start| choice(start, stock))
        .or_else(|| projected.find_map(|start| choice(start, stock)))
        .or_else(|| alternate.into_iter().find_map(|start| choice(start, stock)));
    let Some((start, engaged)) = selected else {
        return false;
    };
    let start = at(start, depth, MoveKind::Rapid);
    if !connections.connect(output, start, stock) {
        return false;
    }
    if engaged {
        let cut = at(end.xy(), depth, MoveKind::Cut);
        stock.stamp(start, cut);
        output.push(cut);
    } else {
        return connections.connect(output, end, stock);
    }
    true
}

pub(super) fn recover_staged_lead(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut ClearedColumns,
    level: &Level,
    connections: &mut Connections<'_>,
) -> bool {
    let check = LeadCheck::new(stock, connections.domain, level);
    let Some(route) = check.staged(end.xy(), unit(sub(next.xy(), end.xy()))) else {
        return false;
    };
    for [start, finish] in [[route.start, route.prepass_end], [route.station, end.xy()]] {
        let start = at(start, end.z_chart_depth, MoveKind::Rapid);
        let finish = at(finish, end.z_chart_depth, MoveKind::Cut);
        if !connections.connect(output, start, stock) {
            return false;
        }
        stock.stamp(start, finish);
        output.push(finish);
    }
    true
}
