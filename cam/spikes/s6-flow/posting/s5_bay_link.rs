//! Prefer a certified floor return, with a direct clearance lift as fallback.

use std::time::Instant;

use crate::{
    clearance::ClearedColumns,
    eval::posted_block_seconds,
    plan::link::choice::{Request, choose_stay_down},
    section::PathPoint,
};

use super::super::{
    Connections, EPS, LINK_MARGIN, Lift, MoveKind, append, distance, lifted_path, same_pose,
};

pub(super) fn connect(
    connections: &mut Connections<'_>,
    output: &mut Vec<PathPoint>,
    target: PathPoint,
    stock: &ClearedColumns,
    source_chord: usize,
) -> bool {
    let from = *output.last().unwrap();
    if same_pose(from, target) {
        return true;
    }
    if from.z_chart_depth != connections.depth || target.z_chart_depth != connections.depth {
        return connections.connect(output, target, stock, source_chord);
    }

    let started = Instant::now();
    connections.record_travel_stock(output);
    let section = connections.travel_stock.as_ref().unwrap();
    let route = choose_stay_down(Request {
        from,
        to: target,
        depth: connections.depth,
        radius: connections.radius,
        stock,
        section,
        domain: connections.domain,
    });
    if let Some(route) = route {
        let mut previous = from;
        let mut fed = false;
        for point in route.points {
            if point.kind == MoveKind::Link {
                fed = true;
                if !stock.clear_link(previous.xy(), point.xy(), connections.depth) {
                    connections.boundary_fed_chords.push(output.len());
                }
            }
            output.push(point);
            previous = point;
        }
        connections.seconds += route.seconds;
        connections.fed += usize::from(fed);
        connections.rapid += usize::from(!fed);
        connections.routing_ms += started.elapsed().as_secs_f64() * 1000.0;
        return true;
    }
    if !stock.clear_arrival(target.xy(), target.z_chart_depth) {
        connections.routing_ms += started.elapsed().as_secs_f64() * 1000.0;
        return false;
    }

    let depth = connections.depth;
    let transit_z =
        (stock.clear_height(from.xy(), target.xy(), LINK_MARGIN) + LINK_MARGIN).max(depth + 1.0);
    let mut path = lifted_path(from, target, stock, transit_z, [target.xy()]);
    // A long return gets its own inflated clearance proof at the raised
    // height. The approach and departure retain the original axial policy.
    if distance(from.xy(), target.xy()) > 4.0 * 2.0 * connections.radius
        && stock.clear_link(from.xy(), target.xy(), transit_z)
        && let Some(across) = path.iter_mut().find(|point| point.xy() != from.xy())
    {
        across.kind = MoveKind::Rapid;
    }
    let lift_s = std::iter::once(from)
        .chain(path.iter().copied())
        .zip(path.iter().copied())
        .filter(|(a, b)| (a.z_chart_depth - b.z_chart_depth).abs() > EPS || a.xy() != b.xy())
        .map(|(a, b)| posted_block_seconds(a, b, stock.model))
        .sum();
    connections.lifts.push(Lift {
        source_chord,
        from,
        to: target,
        transit_z,
        reason: "no_certified_floor_return_within_four_diameters",
        failing_point: None,
        stay_down_s: None,
        lift_s,
    });
    connections.seconds += lift_s;
    connections.routing_ms += started.elapsed().as_secs_f64() * 1000.0;
    append(output, path);
    true
}
