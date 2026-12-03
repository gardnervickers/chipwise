//! Checked approaches to wall vertices left between two finished strips.

use crate::section::{MoveKind, PassFamily, Point};

use super::{
    add, distance, left, lerp, scale, sub, unit, Planner, COMPONENT_ITERATION_LIMIT,
    passes, remaining_after_pass,
};
use super::closed::{leads, prior_bodies};
use super::super::{Join, Shape, Trial, contour::tangent_runup, geometry::{CutChords, dot}};

pub(super) struct Corner {
    pub(super) at: Point,
    pub(super) incoming: Point,
    pub(super) outgoing: Point,
}

pub(super) fn finish(planner: &mut Planner<'_>, corners: &[Corner]) {
    for corner in corners {
        finish_corner(planner, corner);
    }
}

fn finish_corner(planner: &mut Planner<'_>, corner: &Corner) {
    let inward = unit(sub(corner.outgoing, corner.incoming));
    let probe = super::add(corner.at, scale(inward, planner.step));
    let thin = planner.legal(probe, probe)
        && planner.material.clear_capsule(probe, probe, planner.radius);
    let pinched = dot(corner.incoming, corner.outgoing) < 0.0;
    if !pinched && (!planner.legal(probe, probe)
        || !planner.material.clear_capsule(probe, probe, planner.radius)
    ) {
        return;
    }
    let mut remaining = planner.material.residue_cells().count();
    for _ in 0..COMPONENT_ITERATION_LIMIT {
        if planner.material.clear_capsule(corner.at, corner.at, planner.radius) {
            break;
        }
        let prior = prior_bodies(planner, PassFamily::CornerPeel);
        let mut best = if thin { rounded(planner, corner, &prior, remaining) } else { None };
        for fraction in [0.0, 0.15, 0.35, 0.60] {
            for direction in [scale(corner.incoming, -1.0), inward, corner.outgoing] {
                let goal = super::add(corner.at, scale(direction, planner.step * fraction));
                if !planner.legal(goal, goal)
                    || planner.material.clear_capsule(goal, goal, planner.radius)
                {
                    continue;
                }
                for turn in [0.0, 0.25, 0.50, 0.75, 1.0] {
                    let arrival = unit(lerp(corner.incoming, scale(corner.outgoing, -1.0), turn));
                    let approaches: Vec<_> = leads(planner, &planner.material, goal, scale(arrival, -1.0), -1.0).collect();
                    for (mut route, _) in approaches {
                        route.reverse();
                        if route.windows(2).any(|chord| prior.crosses(chord[0], chord[1], planner.step)) {
                            continue;
                        }
                        // The arrival itself is the cut. The main chord
                        // checker measures its load and both stock sides.
                        let checked = planner.try_chain(route.clone(), Join::Lift(None), false, Shape::Front);
                        let checked = match checked {
                            Ok(ref trial) if trial.blocked.is_none() => checked,
                            _ if thin => planner.try_chain(route, Join::Lift(None), true, Shape::Front),
                            _ => checked,
                        };
                        let Ok(mut trial) = checked else { continue };
                        if trial.blocked.is_some() || trial.chain.last() != Some(&goal) {
                            continue;
                        }
                        if !planner.finish_budget(&trial) {
                            continue;
                        }
                        let Some(after) = remaining_after_pass(remaining, &trial.material) else { continue };
                        if best.as_ref().is_none_or(|(prior, _)| after < *prior) {
                            trial.front = true;
                            best = Some((after, trial));
                        }
                    }
                }
            }
            if best.as_ref().is_some_and(|(_, trial)| {
                distance(*trial.chain.last().unwrap_or(&probe), corner.at) <= planner.material.pitch
            }) {
                break;
            }
        }
        if best.is_none() && pinched {
            best = across_pinched_tip(planner, corner.at, inward, &prior, remaining);
        }
        let Some((_, mut trial)) = best else { break };
        passes::certify_travel(planner, &mut trial);
        let Some(after) = remaining_after_pass(remaining, &trial.material) else { break };
        planner.commit_as(trial, PassFamily::CornerPeel);
        remaining = after;
        if let Some(at) = planner.current() {
            planner.emit(at, planner.safe_z, MoveKind::Retract);
        }
    }
}

fn across_pinched_tip(
    planner: &Planner<'_>,
    tip: Point,
    inward: Point,
    prior: &CutChords,
    remaining: usize,
) -> Option<(usize, Trial)> {
    let across = scale(left(inward), -1.0);
    let mut rest: Vec<_> = planner.material.residue_near(tip, planner.radius)
        .filter(|&p| distance(p, tip) <= planner.radius)
        .collect();
    if rest.is_empty() {
        return None;
    }
    // This bank is unresolved by the lattice near the intersection of the
    // walls. Prioritize a legal chord by its swept area at the apex.
    let mut goals = Vec::new();
    for along in [0.0, 0.25, 0.50, 0.80, 1.15, 1.60, 2.25, 3.0] {
        for lateral in [0.0, -0.20, 0.20, -0.45, 0.45, -0.75, 0.75] {
            let end = add(tip, scale(add(scale(inward, along), scale(across, lateral)), planner.step));
            if !planner.legal(end, end) {
                continue;
            }
            let coverage = rest.iter().filter(|&&p| distance(p, end) <= planner.radius).count();
            if coverage > 0 {
                goals.push((coverage, end));
            }
        }
    }
    rest.clear();
    goals.sort_by_key(|(coverage, _)| std::cmp::Reverse(*coverage));
    for (_, end) in goals.into_iter().take(10) {
        let mut starts: Vec<_> = planner.cut_chords.near(end, planner.radius, planner.step)
            .filter_map(|[a, start]| {
                let length = distance(start, end);
                if !(planner.spacing..=planner.radius).contains(&length)
                    || !planner.material.clear_capsule(start, start, passes::travel_radius(planner))
                    || !planner.legal(start, end)
                {
                    return None;
                }
                let heading = unit(sub(start, a));
                let approach = unit(sub(end, start));
                (dot(approach, across) > 0.15).then_some((length, start, heading, approach))
            })
            .collect();
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut tested = Vec::new();
        for (length, start, heading, approach) in starts {
            if tested.iter().any(|&p| distance(start, p) < planner.material.pitch) {
                continue;
            }
            if tested.len() == 12 {
                break;
            }
            tested.push(start);
            let chord = vec![start, end];
            let runup = tangent_runup(start, heading, end, approach, (length / planner.spacing).ceil() as usize);
            for route in [chord, runup] {
                if route.windows(2).any(|w| prior.crosses(w[0], w[1], planner.step)) {
                    continue;
                }
                if let Ok(mut trial) = planner.try_chain(route, Join::Lift(None), false, Shape::Front)
                    && trial.blocked.is_none()
                    && let Some(after) = remaining_after_pass(remaining, &trial.material)
                {
                    trial.front = true;
                    return Some((after, trial));
                }
            }
        }
    }
    None
}

fn rounded(
    planner: &Planner<'_>,
    corner: &Corner,
    prior: &CutChords,
    remaining: usize,
) -> Option<(usize, Trial)> {
    let turn = dot(corner.incoming, corner.outgoing).clamp(-1.0, 1.0).acos();
    let normal = left(corner.incoming);
    for fraction in [0.04, 0.10, 0.20, 0.35, 0.55, 0.80] {
        let radius = fraction * planner.step;
        let trim = radius * (0.5 * turn).tan();
        let start = sub(corner.at, scale(corner.incoming, trim));
        let departure = add(corner.at, scale(corner.outgoing, trim));
        let entry = sub(start, scale(corner.incoming, planner.step));
        let tail = add(departure, scale(corner.outgoing, planner.step));
        if !planner.legal(entry, start) || !planner.legal(departure, tail) {
            continue;
        }
        let stations = ((turn * radius / planner.material.pitch).ceil() as usize).max(4);
        for (mut route, _) in leads(
            planner, &planner.material, entry, scale(corner.incoming, -1.0), -1.0,
        ) {
            route.reverse();
            route.push(start);
            route.extend((1..stations).map(|i| {
                let a = turn * i as f64 / stations as f64;
                add(start, scale(add(scale(corner.incoming, a.sin()), scale(normal, 1.0 - a.cos())), radius))
            }));
            route.extend([departure, tail]);
            if route.windows(2).any(|chord| prior.crosses(chord[0], chord[1], planner.step)) {
                continue;
            }
            for finishing in [false, true] {
                if let Ok(mut trial) = planner.try_chain(route.clone(), Join::Lift(None), finishing, Shape::Front)
                    && trial.blocked.is_none()
                    && planner.finish_budget(&trial)
                    && let Some(after) = remaining_after_pass(remaining, &trial.material)
                {
                    trial.front = true;
                    return Some((after, trial));
                }
            }
        }
    }
    None
}
