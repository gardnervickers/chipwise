//! Recover a pass start using conservative, climb-certified lead cuts.

use chipwise_ops_prismatic::adaptive::DEFAULT_RAMP_ANGLE;

use crate::{
    certification::TravelDomain,
    clearance::ClearedColumns,
    section::{Level, MoveKind, PathPoint, Point},
    tolerance::POSTED_TOLERANCE_MM,
};

use super::{
    EPS, LINK_MARGIN,
    geometry::{add, distance, dot, left, scale, sub, unit},
    helix::HelixEntry,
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
    let checkpoint = output.len();
    let start = at(start, depth, MoveKind::Rapid);
    if !connections.connect(output, start, stock) {
        return false;
    }
    if engaged {
        let cut = at(end.xy(), depth, MoveKind::Cut);
        stock.stamp(start, cut);
        output.push(cut);
    } else if !connections.connect(output, end, stock) {
        output.truncate(checkpoint);
        connections.rewind();
        return false;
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
    let checkpoint = output.len();
    let mut trial = stock.clone();
    for [start, finish] in [[route.start, route.prepass_end], [route.station, end.xy()]] {
        let start = at(start, end.z_chart_depth, MoveKind::Rapid);
        let finish = at(finish, end.z_chart_depth, MoveKind::Cut);
        if !connections.connect(output, start, &trial) {
            output.truncate(checkpoint);
            connections.rewind();
            return false;
        }
        trial.stamp(start, finish);
        output.push(finish);
    }
    *stock = trial;
    true
}

/// Search outward from the pass start for a legal, shallow ramp. Its starting
/// cylinder must be clear, and the swept approach stays within this layer.
pub(super) fn recover_ramp(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut ClearedColumns,
    level: &Level,
    connections: &Connections<'_>,
) -> bool {
    let depth = end.z_chart_depth;
    let radius = level.tool_radius;
    let heading = unit(sub(next.xy(), end.xy()));
    let neighbours = stock.nearby_floor_arrivals(end.xy(), heading, depth);
    let radial = [0.25, 0.5, 1.0, 2.0, 3.0, 4.0]
        .into_iter()
        .flat_map(|length| {
            [
                0.0, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0, 120.0, -120.0, 150.0, -150.0, 180.0,
            ]
            .into_iter()
            .map(move |angle: f64| {
                let (sin, cos) = angle.to_radians().sin_cos();
                let direction = add(scale(heading, cos), scale(left(heading), sin));
                sub(end.xy(), scale(direction, radius * length))
            })
        });
    let mut starts: Vec<_> = neighbours.into_iter().chain(radial).collect();
    starts.sort_by(|&a, &b| distance(a, end.xy()).total_cmp(&distance(b, end.xy())));
    starts.into_iter().any(|start| {
        if !connections.domain.legal(start, end.xy()) {
            return false;
        }
        let clear = stock.clear_height(start, end.xy(), LINK_MARGIN);
        if clear > level.top + POSTED_TOLERANCE_MM {
            return false;
        }
        let top = clear.max(depth) + POSTED_TOLERANCE_MM;
        let rise = top - depth;
        if rise > distance(start, end.xy()) * DEFAULT_RAMP_ANGLE.tan()
            || rise + LINK_MARGIN >= stock.model.flute_length_mm
            || !stock.clear_posted_axial(start, top)
        {
            return false;
        }
        let start = at(start, top, MoveKind::Link);
        if !connections.enter_from_above(output, start, stock) {
            return false;
        }
        let end = at(end.xy(), depth, MoveKind::Ramp);
        stock.stamp(start, end);
        output.push(end);
        true
    })
}

pub(super) fn recover_plunge(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    stock: &ClearedColumns,
    connections: &Connections<'_>,
) -> bool {
    connections.domain.legal(end.xy(), end.xy())
        && stock.clear_posted_axial(end.xy(), end.z_chart_depth)
        && connections.enter_from_above(output, end, stock)
}

/// Try a short helix whose landing phase is the pass start. The orbit sits
/// on the cleared side of the pass and stays inside this layer's entry band.
pub(super) fn recover_helix(
    output: &mut Vec<PathPoint>,
    end: PathPoint,
    next: PathPoint,
    stock: &mut ClearedColumns,
    level: &Level,
    domain: &TravelDomain,
    rapid_floor: f64,
) -> bool {
    let heading = unit(sub(next.xy(), end.xy()));
    let landing = end.xy();
    let radius = level.tool_radius * 0.5;
    for angle in [0.0_f64, 30.0, -30.0, 60.0, -60.0] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let inward = add(scale(left(heading), cos), scale(heading, sin));
        let centre = add(landing, scale(inward, radius));
        let phase = (-inward[1]).atan2(-inward[0]);
        let chord_angle = 2.0 * (1.0 - 0.008 / radius).clamp(-1.0, 1.0).acos();
        let count = (std::f64::consts::TAU / chord_angle).ceil().max(12.0) as usize;
        let mut orbit = vec![landing];
        orbit.extend((1..count).map(|i| {
            let (sin, cos) = (phase + std::f64::consts::TAU * i as f64 / count as f64).sin_cos();
            add(centre, [radius * cos, radius * sin])
        }));
        orbit.push(landing);
        if orbit.windows(2).any(|edge| {
            !domain.legal(edge[0], edge[1])
                || stock.clear_height(edge[0], edge[1], LINK_MARGIN)
                    > level.top + POSTED_TOLERANCE_MM
        }) {
            continue;
        }
        let entry = HelixEntry {
            before_pass: 0,
            orbit,
        };
        if matches!(
            entry.append(output, level, stock, domain, rapid_floor),
            Ok(true)
        ) {
            return true;
        }
    }
    false
}

pub(super) fn checks_climb(
    from: PathPoint,
    to: PathPoint,
    stock: &ClearedColumns,
    level: &Level,
    domain: &TravelDomain,
) -> bool {
    LeadCheck::new(stock, domain, level)
        .check_climb(from.xy(), to.xy(), None)
        .is_some()
}
