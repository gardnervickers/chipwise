//! Checked approaches to wall vertices left between two finished strips.

use super::inventory::mark;
use crate::section::{MoveKind, PassFamily, Point, segments};

use super::super::{
    Trial,
    geometry::{CutChords, add, distance, dot, left, lerp, scale, sub, unit},
};
use super::closed::{certify_span, leads, prior_bodies};
use super::crossings::crosses_prior;
use super::{Block, Planner, remaining_after_pass, wedge};

pub(super) struct Corner {
    pub(super) at: Point,
    pub(super) incoming: Point,
    pub(super) outgoing: Point,
}

pub(super) fn finish(planner: &mut Planner<'_>, corners: &[Corner], budget: &mut usize) {
    for corner in corners {
        // Extend a rounded peel only where its outgoing tangent shares a
        // dumped straight edge with the next corner.
        let outgoing_length = corners
            .iter()
            .filter_map(|end| {
                let length = dot(corner.outgoing, sub(end.at, corner.at));
                (length > planner.step
                    && dot(corner.outgoing, end.incoming) > 0.0
                    && segments(&planner.level.section.wall_offset_polylines).any(|(a, b)| {
                        crate::tolerance::on_wall_chord(corner.at, end.at, a, b, planner.radius)
                    })
                    && planner.legal(corner.at, end.at))
                .then_some(length)
            })
            .min_by(f64::total_cmp);
        finish_corner(planner, corner, budget, outgoing_length);
    }
}

fn finish_corner(
    planner: &mut Planner<'_>,
    corner: &Corner,
    budget: &mut usize,
    outgoing_length: Option<f64>,
) {
    mark("corner.candidate");
    let inward = unit(sub(corner.outgoing, corner.incoming));
    let probe = add(corner.at, scale(inward, planner.step));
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
        mark("corner.round");
        let prior = prior_bodies(planner, PassFamily::CornerPeel);
        // A wall endpoint can lie just outside the centre domain. Keep the
        // exact-wall trial and retry mixed wall/arc chords on the legal side.
        let roundoff = crate::tolerance::chart_roundoff(planner.radius);
        let band = crate::tolerance::band(&planner.level.section, planner.radius);
        let mut best = [0.0, roundoff, 2.0 * band].into_iter().find_map(|setback| {
            mark("corner.rounded_setback");
            let vertex = add(corner.at, scale(inward, setback));
            rounded(
                planner,
                corner,
                &prior,
                remaining,
                thin,
                vertex,
                outgoing_length,
            )
        });
        for fraction in [0.0, 0.15, 0.35, 0.60] {
            for direction in [scale(corner.incoming, -1.0), inward, corner.outgoing] {
                mark("corner.goal");
                let goal = add(corner.at, scale(direction, planner.step * fraction));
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
                        mark("corner.goal_approach");
                        let checked = certify_span(planner, route.clone(), false, true);
                        let checked = match checked {
                            Ok(ref trial) if trial.blocked.is_none() => checked,
                            _ if thin => {
                                mark("corner.goal_allowance");
                                certify_span(planner, route, true, true)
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
                            mark("corner.goal_ranked");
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
        let mut terminal = false;
        if best.is_none() {
            best = terminal_front(planner, corner, &prior, remaining);
            terminal = best.is_some();
        }
        let Some((_, mut trial)) = best else { break };
        super::closed::certify_travel(planner, &mut trial, true);
        if let Err(block) = super::arrival::check(planner, &mut trial)
            .and_then(|()| super::arrival::planar_load(planner, &trial))
        {
            mark("corner.selected_refused_by_replay");
            planner.stops.push(block);
            break;
        }
        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
            break;
        };
        let run = terminal.then(|| trial.chain.clone());
        if terminal && let Some(block) = trial.blocked {
            planner.stops.push(block);
        }
        mark(if terminal {
            "corner.terminal_committed"
        } else {
            "corner.peel_committed"
        });
        planner.commit_as(trial, PassFamily::CornerPeel);
        *budget -= 1;
        remaining = after;
        if let Some(run) = run {
            wedge::withdraw(planner, &run);
        } else if let Some(at) = planner.current() {
            planner.emit(at, planner.safe_z, MoveKind::Retract);
        }
    }
    if !planner
        .material
        .clear_capsule(corner.at, corner.at, planner.radius)
    {
        mark(if *budget == 0 {
            "corner.iteration_gap"
        } else {
            "corner.approach_gap"
        });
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

fn terminal_front(
    planner: &mut Planner<'_>,
    corner: &Corner,
    prior: &CutChords,
    remaining: usize,
) -> Option<(usize, Trial)> {
    let inward = unit(sub(corner.outgoing, corner.incoming));
    let mut best = None;
    mark("corner.terminal");
    let mut runs = Vec::new();
    for step in [0.0, 0.25, 0.5, 1.0] {
        mark("corner.terminal_inset");
        let end = add(corner.at, scale(inward, step * planner.step));
        if !planner.legal(end, end) || planner.material.clear_capsule(end, end, planner.radius) {
            continue;
        }
        for turn in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let tangent = unit(lerp(corner.incoming, scale(corner.outgoing, -1.0), turn));
            for (mut run, _) in leads(planner, &planner.material, end, scale(tangent, -1.0), -1.0) {
                run.reverse();
                runs.push(run);
            }
        }
    }
    if dot(corner.incoming, corner.outgoing) < -0.5 {
        mark("corner.cusp_bank");
        // Start toward the open end and approach the tip along the incoming
        // wall tangent. At a tight cusp the exact wall may meet two flanks.
        let normal = left(corner.incoming);
        for length in [0.5, 1.0, 2.0].map(|ratio| ratio * planner.radius) {
            let n = (length / planner.spacing).ceil().max(1.0) as usize;
            for station in [0.0, 0.125, 0.25, 0.5, 0.75, 1.0] {
                let end = add(corner.at, scale(inward, planner.step * station));
                if !planner.legal(end, end)
                    || planner.material.clear_capsule(end, end, planner.radius)
                {
                    continue;
                }
                for inset in [0.125, 0.25, 0.5, 0.75, 1.0].map(|ratio| ratio * planner.step) {
                    runs.push(
                        (0..=n)
                            .rev()
                            .map(|i| {
                                let t = i as f64 / n as f64;
                                add(
                                    end,
                                    add(
                                        scale(corner.incoming, -t * length),
                                        scale(normal, inset * t * t),
                                    ),
                                )
                            })
                            .collect(),
                    );
                }
            }
        }
        runs.extend(wedge::cross_fronts(planner, corner.at, inward));
        runs.extend(wedge::bank_fronts(planner, corner.at));
    }
    let mut allowance = None;
    for run in &runs {
        let mut run = run.as_slice();
        if let Some(crossing) = run
            .windows(2)
            .position(|chord| crosses_prior(planner, prior, chord))
        {
            run = &run[..=crossing];
        }
        let run = wedge::PreparedRun::new(planner, run);
        for finishing in [false, true] {
            mark(if finishing {
                "corner.terminal_allowance"
            } else {
                "corner.terminal_normal"
            });
            let report = if finishing && best.is_none() && allowance.is_none() {
                wedge::GapReport::Allowance
            } else {
                wedge::GapReport::Ignore
            };
            let outcome = run.certify(planner, finishing, report);
            if let Some(gap) = outcome
                .leftover
                .filter(|gap| gap.reason == wedge::ENGAGEMENT_AT_ALLOWANCE)
            {
                allowance.get_or_insert(gap);
            }
            if let Some(mut trial) = outcome.trial
                && trial
                    .chain
                    .windows(2)
                    .all(|chord| !crosses_prior(planner, prior, chord))
                && let Some(after) = remaining_after_pass(remaining, &trial.material)
                && best.as_ref().is_none_or(|(current, _)| after < *current)
            {
                mark("corner.terminal_ranked");
                trial.wall_contour_start = None;
                best = Some((after, trial));
            }
        }
    }
    if best.is_none() && dot(corner.incoming, corner.outgoing) < -0.5 {
        for run in wedge::shaving_runs(planner, corner.at, inward) {
            mark("corner.shaving");
            let run = wedge::PreparedRun::new(planner, &run);
            let outcome = run.certify(planner, false, wedge::GapReport::Ignore);
            if let Some(mut trial) = outcome.trial
                && trial
                    .chain
                    .windows(2)
                    .zip(&trial.clear_chords)
                    .all(|(chord, &clear)| clear || !crosses_prior(planner, prior, chord))
                && let Some(after) = remaining_after_pass(remaining, &trial.material)
                && best.as_ref().is_none_or(|(current, _)| after < *current)
            {
                trial.wall_contour_start = None;
                if super::arrival::planar_load(planner, &trial).is_ok() {
                    mark("corner.shaving_ranked");
                    best = Some((after, trial));
                }
            }
        }
    }
    if best.is_none()
        && let Some(gap) = allowance
    {
        mark("corner.terminal_allowance_gap");
        planner.stops.push(Block {
            at: gap.location,
            reason: gap.reason,
        });
    }
    best
}

fn rounded(
    planner: &mut Planner<'_>,
    corner: &Corner,
    prior: &CutChords,
    remaining: usize,
    thin: bool,
    vertex: Point,
    outgoing_length: Option<f64>,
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
        mark("corner.rounded_trim");
        let radius = trim / slope;
        let start = sub(vertex, scale(corner.incoming, trim));
        let departure = add(vertex, scale(corner.outgoing, trim));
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
            if let Some(crossing) = route
                .windows(2)
                .position(|chord| crosses_prior(planner, prior, chord))
            {
                route.truncate(crossing + 1);
            }
            if route.len() <= nose {
                continue;
            }
            for finishing in [false, true]
                .into_iter()
                .filter(|&finishing| thin || !finishing)
            {
                mark(if finishing {
                    "corner.rounded_allowance"
                } else {
                    "corner.rounded_normal"
                });
                if let Ok(mut trial) = certify_span(planner, route.clone(), finishing, true)
                    && (trial.blocked.is_none() || pinched && trial.chain.len() > nose)
                    && planner.finish_budget(&trial)
                    && let Some(after) = remaining_after_pass(remaining, &trial.material)
                {
                    trial.blocked = None;
                    trial.front = true;
                    if let Some(length) = outgoing_length
                        && trial.chain.last() == Some(&tail)
                    {
                        // The peel has a swept arrival and a forward heading
                        // on this face. Continue until the next corner's stock
                        // or the first blocked chord.
                        let additional = length - trim - 2.0 * planner.step;
                        let stations = (additional / planner.spacing).ceil() as usize;
                        let mut chain = trial.chain.clone();
                        for i in 1..=stations {
                            let next = add(
                                tail,
                                scale(corner.outgoing, additional * i as f64 / stations as f64),
                            );
                            if crosses_prior(
                                planner,
                                prior,
                                &[*chain.last().unwrap_or(&tail), next],
                            ) {
                                break;
                            }
                            chain.push(next);
                        }
                        if chain.len() > trial.chain.len()
                            && let Ok(mut extended) = certify_span(planner, chain, finishing, true)
                            && extended.chain.len() > trial.chain.len()
                            && planner.finish_budget(&extended)
                        {
                            mark("corner.rounded_extended");
                            extended.blocked = None;
                            extended.front = true;
                            return Some((extended.material.residue_cells().count(), extended));
                        }
                    }
                    mark("corner.rounded_accepted");
                    return Some((after, trial));
                }
            }
        }
    }
    None
}
