//! Checked approaches to wall vertices left between two finished strips.

use crate::section::{MoveKind, PassFamily, Point};

use super::super::{
    Join, Shape, Trial,
    geometry::{CutChords, dot, segment_distance},
};
use super::closed::{leads, prior_bodies};
use super::{Block, Planner, add, distance, left, lerp, remaining_after_pass, scale, sub, unit};

pub(super) struct Corner {
    pub(super) at: Point,
    pub(super) incoming: Point,
    pub(super) outgoing: Point,
}

pub(super) fn finish(planner: &mut Planner<'_>, corners: &[Corner], budget: &mut usize) {
    for corner in corners {
        finish_corner(planner, corner, budget);
    }
}

fn finish_corner(planner: &mut Planner<'_>, corner: &Corner, budget: &mut usize) {
    let inward = unit(sub(corner.outgoing, corner.incoming));
    let probe = super::add(corner.at, scale(inward, planner.step));
    let thin =
        planner.legal(probe, probe) && planner.material.clear_capsule(probe, probe, planner.radius);
    let pinched = dot(corner.incoming, corner.outgoing) < 0.0;
    if !pinched && !thin {
        return;
    }
    let mut remaining = planner.material.residue_cells().count();
    while *budget > 0
        && !planner
            .material
            .clear_capsule(corner.at, corner.at, planner.radius)
    {
        let prior = prior_bodies(planner, PassFamily::CornerPeel);
        let mut best = rounded(planner, corner, &prior, remaining, thin);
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
                    let approaches: Vec<_> =
                        leads(planner, &planner.material, goal, scale(arrival, -1.0), -1.0)
                            .collect();
                    for (mut route, _) in approaches {
                        route.reverse();
                        if route
                            .windows(2)
                            .any(|chord| crosses_prior(planner, &prior, chord))
                        {
                            continue;
                        }
                        // The arrival itself is the cut. The main chord
                        // checker measures its load and both stock sides.
                        let checked =
                            planner.try_chain(route.clone(), Join::Lift(None), false, Shape::Front);
                        let checked = match checked {
                            Ok(ref trial) if trial.blocked.is_none() => checked,
                            _ if thin => {
                                planner.try_chain(route, Join::Lift(None), true, Shape::Front)
                            }
                            _ => checked,
                        };
                        let Ok(mut trial) = checked else { continue };
                        if trial.blocked.is_some() || trial.chain.last() != Some(&goal) {
                            continue;
                        }
                        if !planner.finish_budget(&trial) {
                            continue;
                        }
                        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
                            continue;
                        };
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
        let Some((_, mut trial)) = best else { break };
        super::closed::certify_travel(planner, &mut trial, true);
        if let Err(block) = super::arrival::check(planner, &trial) {
            planner.stops.push(block);
            break;
        }
        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
            break;
        };
        planner.commit_as(trial, PassFamily::CornerPeel);
        *budget -= 1;
        remaining = after;
        if let Some(at) = planner.current() {
            planner.emit(at, planner.safe_z, MoveKind::Retract);
        }
    }
    if !planner
        .material
        .clear_capsule(corner.at, corner.at, planner.radius)
    {
        planner.stops.push(Block {
            at: corner.at,
            reason: if *budget == 0 {
                "pocket wall finishing reached its iteration limit"
            } else {
                "wall vertex had no certified climb approach from cleared stock"
            },
        });
    }
}

fn rounded(
    planner: &Planner<'_>,
    corner: &Corner,
    prior: &CutChords,
    remaining: usize,
    thin: bool,
) -> Option<(usize, Trial)> {
    let turn = dot(corner.incoming, corner.outgoing)
        .clamp(-1.0, 1.0)
        .acos();
    let normal = left(corner.incoming);
    let slope = (0.5 * turn).tan();
    let pinched = turn > std::f64::consts::FRAC_PI_2 + 0.1;
    let trims = if pinched {
        // A tiny radius change in a tight cusp moves the tangency
        // stations a long way. Sample along the walls directly.
        (1..=24).map(|i| i as f64 * 0.25 * planner.step).collect()
    } else {
        [0.04, 0.10, 0.20, 0.35, 0.55, 0.80]
            .map(|f| f * planner.step * slope)
            .to_vec()
    };
    for trim in trims {
        let radius = trim / slope;
        let start = sub(corner.at, scale(corner.incoming, trim));
        let departure = add(corner.at, scale(corner.outgoing, trim));
        let entry = sub(start, scale(corner.incoming, planner.step));
        let tail = add(departure, scale(corner.outgoing, planner.step));
        if !planner.legal(entry, start) || !planner.legal(departure, tail) {
            continue;
        }
        let stations = ((turn * radius / planner.material.pitch).ceil() as usize).max(4);
        let approaches: Vec<_> = leads(
            planner,
            &planner.material,
            entry,
            scale(corner.incoming, -1.0),
            -1.0,
        )
        .collect();
        for (mut route, _) in approaches {
            route.reverse();
            let nose = route.len() + stations / 2;
            route.push(start);
            route.extend((1..stations).map(|i| {
                let a = turn * i as f64 / stations as f64;
                add(
                    start,
                    scale(
                        add(
                            scale(corner.incoming, a.sin()),
                            scale(normal, 1.0 - a.cos()),
                        ),
                        radius,
                    ),
                )
            }));
            route.extend([departure, tail]);
            if route
                .windows(2)
                .any(|chord| crosses_prior(planner, prior, chord))
            {
                continue;
            }
            for finishing in [false, true]
                .into_iter()
                .filter(|&finishing| thin || !finishing)
            {
                if let Ok(mut trial) =
                    planner.try_chain(route.clone(), Join::Lift(None), finishing, Shape::Front)
                    && (trial.blocked.is_none() || pinched && trial.chain.len() > nose)
                    && planner.finish_budget(&trial)
                    && let Some(after) = remaining_after_pass(remaining, &trial.material)
                {
                    trial.blocked = None;
                    trial.front = true;
                    return Some((after, trial));
                }
            }
        }
    }
    None
}

fn crosses_prior(planner: &Planner<'_>, prior: &CutChords, chord: &[Point]) -> bool {
    let [a, b] = [chord[0], chord[1]];
    let tolerance = planner.radius * 1e-7;
    let touches_interior = |p, u, v| {
        distance(p, u) > tolerance
            && distance(p, v) > tolerance
            && segment_distance(p, u, v) <= tolerance
    };
    // An endpoint on another pass's interior can become a proper crossing
    // after serializing and reprojecting the two different chord spans.
    prior.crosses(a, b, planner.step)
        || prior.near(b, distance(a, b) + tolerance, planner.step).any(|[c, d]| {
            [c, d].into_iter().any(|p| touches_interior(p, a, b))
                || [a, b].into_iter().any(|p| touches_interior(p, c, d))
        })
}
