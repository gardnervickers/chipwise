//! Continue a pocket front through wall contact and recover its usable spans.

use super::inventory::mark;
use crate::section::{PassFamily, Point, segments};

use super::super::{
    Join, MAX_VERTICES, Shape, Trial,
    geometry::{CutChords, add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
};
use super::{
    Block, Contour, Planner,
    frame::Frame,
    passes::{self, Candidate, Ending},
    poisson::Component,
    remaining_after_pass, wall,
};

pub(super) const START_LIMIT: usize = 16;

pub(super) fn owns(planner: &Planner<'_>, component: &Component) -> bool {
    planner.reused_entry_chords > 0
        && component
            .points
            .iter()
            .all(|&p| planner.field.enclosed_at(p))
        && has_pocket_wall(planner)
}

fn has_pocket_wall(planner: &Planner<'_>) -> bool {
    let rings = &planner.level.section.centre_domain_polylines;
    let [ring] = rings.as_slice() else {
        return true;
    };
    let perimeter: f64 = segments(rings).map(|(a, b)| distance(a, b)).sum();
    let area = super::super::fronts_pde::area(ring).abs();
    // Preserve the continuous circular lap and the established rail for
    // a standalone channel narrower than one bank advance.
    perimeter - 2.0 * (std::f64::consts::PI * area).sqrt() > planner.material.pitch
        && 2.0 * area > planner.step * perimeter
}

pub(super) fn certify_travel(planner: &mut Planner<'_>, trial: &mut Trial, enclosed: bool) {
    passes::certify_travel(planner, trial);
    if trial.wall_contour_start.is_some() {
        super::arrival::certify_wall_travel(planner, trial);
    }
    if !enclosed {
        return;
    }

    // Check possible stock as well as sampled stock. In a pinched pocket
    // the planning chart and the independent replay can sample opposite
    // sides of a narrow remnant between previously swept chords.
    let radius = planner.radius + super::super::LINK_MARGIN;
    let start = trial.chain[0];
    if matches!(trial.join, Join::ClearRapid | Join::Down)
        && planner.current().is_some_and(|from| {
            std::iter::once(from)
                .chain(trial.return_link.iter().copied())
                .zip(trial.return_link.iter().copied().chain([start]))
                .any(|(a, b)| !planner.field.clear_link(a, b, radius))
        })
    {
        trial.join = Join::Lift(Some(start));
        trial.return_link.clear();
    }
    let mut field = planner.field.clone();
    for (chord, clear) in trial.chain.windows(2).zip(&mut trial.clear_chords) {
        *clear &= field.clear_link(chord[0], chord[1], radius);
        if !*clear {
            field.stamp(chord[0], chord[1], planner.radius);
        }
    }
}

pub(super) fn next(
    planner: &mut Planner<'_>,
    component: &Component,
    frame: Frame,
    remaining: usize,
) -> Option<Result<(Candidate, PassFamily), Block>> {
    mark("closed.next");
    if !owns(planner, component) {
        return None;
    }
    mark("closed.owned");
    let mut failure = Block {
        at: component.seed,
        reason: "no certified pocket front from the live bank",
    };
    for (advance, site) in [
        (0.45, "closed.level_45"),
        (0.25, "closed.level_25"),
        (0.10, "closed.level_10"),
    ] {
        mark(site);
        // Interior level sets of (R - distance_to_live_stock) / stepover.
        // Cleared centres are the zero boundary. Extrapolate the signed
        // values to reconstruct subcell contours, then clip at the unit
        // boundary on the exact wall. Interpolating across a wall would
        // bend the front back into a lap when the bank touches that wall.
        let iso = planner.radius - advance * planner.step;
        let mut contours: Vec<_> = super::super::contour::trace(&planner.field, iso)
            .iter()
            .flat_map(|c| {
                passes::clip(
                    planner,
                    c,
                    &planner.level.section.centre_domain_polylines,
                    0.0,
                    |a, b| planner.field.legal(a, b),
                )
            })
            .filter(|contour| {
                super::contour_edges(contour).any(|(a, b)| {
                    component
                        .points
                        .iter()
                        .any(|&p| segment_distance(p, a, b) <= 2.0 * planner.field.pitch)
                })
            })
            .collect();
        let current = planner.current();
        contours.sort_by(|a, b| super::compare_contours(a, b, current, planner.radius, frame));
        let mut best = None;
        for contour in contours {
            mark("closed.contour");
            let family = if contour.closed {
                PassFamily::OffsetRing
            } else {
                PassFamily::OneWayOffset
            };
            match prepare(planner, &contour, frame, component, remaining).and_then(
                |mut candidate| {
                    super::arrival::check(planner, &mut candidate.trial)?;
                    Ok(candidate)
                },
            ) {
                Ok(candidate) => {
                    mark("closed.contour_accepted");
                    let after = candidate.trial.material.residue_cells().count();
                    if best.as_ref().is_none_or(|(prior, _, _)| after < *prior) {
                        best = Some((after, candidate, family));
                    }
                }
                Err(block) => failure = block,
            }
        }
        if let Some((_, candidate, family)) = best {
            mark("closed.advance_selected");
            return Some(Ok((candidate, family)));
        }
    }
    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
        eprintln!(
            "pocket normal advance at {:?}: {}",
            failure.at, failure.reason
        );
    }
    Some(Err(failure))
}

pub(super) fn entry_resolved(
    planner: &Planner<'_>,
    centre: Point,
    radius: f64,
    wall: f64,
    resolved: f64,
) -> bool {
    let needs_wall_contact = has_pocket_wall(planner)
        && planner.field.enclosed_at(centre)
        && planner
            .level
            .section
            .centre_domain_polylines
            .iter()
            .flatten()
            .any(|&p| distance(p, centre) - wall > planner.step);
    if needs_wall_contact {
        wall - radius <= planner.material.pitch
    } else {
        wall - radius <= planner.step
            || planner
                .material
                .clear_capsule(centre, centre, planner.radius + resolved)
    }
}

fn prepare(
    planner: &mut Planner<'_>,
    contour: &Contour,
    frame: Frame,
    component: &Component,
    remaining: usize,
) -> Result<Candidate, Block> {
    let failure = if contour.closed {
        mark("closed.lap");
        match passes::prepare(planner, contour, false, false, frame) {
            Ok(candidate)
                if remaining_after_pass(remaining, &candidate.trial.material).is_some() && {
                    let prior = prior_bodies(planner, PassFamily::OffsetRing);
                    candidate.trial.chain.windows(2).all(|w| {
                        interior_legal(planner, w[0], w[1])
                            && !prior.crosses(w[0], w[1], planner.step)
                    })
                } =>
            {
                mark("closed.lap_accepted");
                return Ok(candidate);
            }
            Ok(_) => "closed lap crosses a prior ring or removes too little stock",
            Err(block) => block.reason,
        }
    } else {
        "open pocket front has no certified approach from cleared stock"
    };

    let Some(mut body) = contour.resample(planner.spacing, MAX_VERTICES) else {
        mark("closed.resample_refused");
        return Err(Block {
            at: component.seed,
            reason: failure,
        });
    };
    body.smooth(3);
    prepare_spans(planner, &body, false, false, remaining).map_err(|block| {
        if block.reason == NO_SPAN {
            Block {
                at: component.seed,
                reason: failure,
            }
        } else {
            block
        }
    })
}

const NO_SPAN: &str = "pocket front has no certified loaded span with a cleared arrival";

pub(super) fn prior_bodies(planner: &Planner<'_>, family: PassFamily) -> CutChords {
    let mut chords = CutChords::default();
    for pass in planner
        .pass_tags
        .iter()
        .filter(|pass| pass.family == family)
    {
        for index in pass.first_chord..=pass.last_chord {
            if !planner
                .lead_tags
                .iter()
                .any(|tag| (tag.first_chord..=tag.last_chord).contains(&index))
            {
                chords.insert(
                    planner.path[index - 1].xy(),
                    planner.path[index].xy(),
                    planner.step,
                );
            }
        }
    }
    chords
}

fn prepare_spans(
    planner: &mut Planner<'_>,
    body: &Contour,
    finishing: bool,
    wall: bool,
    remaining: usize,
) -> Result<Candidate, Block> {
    mark("closed.spans");
    let family = if wall {
        PassFamily::WallOffset
    } else if body.closed {
        PassFamily::OffsetRing
    } else {
        PassFamily::OneWayOffset
    };
    let prior = prior_bodies(planner, family);
    let n = body.points.len();
    let starts = if body.closed { n } else { n.saturating_sub(1) };
    let stride = starts.div_ceil(START_LIMIT).max(1);
    let mut stations: Vec<_> = (0..starts).step_by(stride).collect();
    if let Some(current) = planner.current().filter(|_| body.closed) {
        stations.sort_by(|&a, &b| {
            distance(current, body.points[a]).total_cmp(&distance(current, body.points[b]))
        });
    }

    let mut best = None;
    let mut failure = Block {
        at: body.points.first().copied().unwrap_or(planner.field.origin),
        reason: NO_SPAN,
    };
    for i in stations {
        let at = body.points[i];
        let tangent = unit(sub(body.points[(i + 1) % n], at));
        let count = if body.closed { n } else { n - i - 1 };
        let approaches: Vec<_> =
            leads(planner, &planner.material, at, scale(tangent, -1.0), -1.0).collect();
        for (mut route, start) in approaches {
            mark("closed.span_approach");
            route.reverse();
            let lead_chords = route.len() - 1;
            // The exporter's lead tag needs two chords. A shorter approach
            // is counted as part of the cutting family.
            if lead_chords == 1 && prior.crosses(route[0], route[1], planner.step) {
                continue;
            }
            let mut previous = at;
            for p in body.points.iter().copied().cycle().skip(i + 1).take(count) {
                if prior.crosses(previous, p, planner.step) {
                    mark("closed.span_clipped_at_crossing");
                    break;
                }
                route.push(p);
                previous = p;
            }
            let mut trial = match certify_span(planner, route, finishing, wall) {
                Ok(trial) => trial,
                Err(block) => {
                    failure = block;
                    continue;
                }
            };
            if let Some(block) = trial.blocked.take() {
                failure = block;
            }
            let Some(after) = remaining_after_pass(remaining, &trial.material) else {
                continue;
            };
            if trial.chain.len() <= lead_chords + 1 {
                continue;
            }
            if finishing && !planner.finish_budget(&trial) {
                continue;
            }
            let full = trial.chain.last() == Some(&body.points[(i + count) % n]);
            let (trial, end) = if wall {
                mark("closed.departure_lift");
                (trial, Ending::Lift)
            } else {
                depart(planner, trial, finishing, &prior)
            };
            let mut trial = trial;
            trial.front = true;
            trial.wall_front_lead = (lead_chords > 0).then_some(lead_chords);
            trial.wall_contour_start = wall.then_some(lead_chords);
            if let Err(block) = super::arrival::check(planner, &mut trial) {
                failure = block;
                continue;
            }
            let candidate = Candidate {
                trial,
                endings: Some([start, end]),
            };
            mark("closed.span_accepted");
            if full && end != Ending::Lift && (!body.closed && i == 0) {
                mark("closed.span_full_selection");
                return Ok(candidate);
            }
            if best.as_ref().is_none_or(|(prior, _)| after < *prior) {
                best = Some((after, candidate));
            }
        }
    }
    if best.is_some() {
        mark("closed.span_ranked_selection");
    }
    best.map(|(_, candidate)| candidate).ok_or(failure)
}

fn interior_legal(planner: &Planner<'_>, a: Point, b: Point) -> bool {
    // Closed banks keep the strict chord check after smoothing and lead-in.
    // The dumped wall runs use the wall certificate's tolerance.
    planner.field.legal(a, b) && planner.field.clears_protected(a, b, planner.radius)
}

pub(super) fn certify_span(
    planner: &mut Planner<'_>,
    mut chain: Vec<Point>,
    finishing: bool,
    wall: bool,
) -> Result<Trial, Block> {
    mark("closed.span_certificate");
    let limit = if wall {
        None
    } else {
        chain
            .windows(2)
            .position(|w| !interior_legal(planner, w[0], w[1]))
            .map(|i| (i + 1, chain[i + 1]))
    };
    if let Some((end, _)) = limit {
        mark("closed.span_clipped_at_wall");
        chain.truncate(end);
    }
    // The caller rejects intersections between distinct cutting passes in
    // this family. Approaches can join the bank across other families, with
    // the complete chain still subject to the live-stock chord certificate.
    let history = std::mem::take(&mut planner.cut_chords);
    let checked = planner.try_chain(chain, Join::Lift(None), finishing, Shape::Front);
    planner.cut_chords = history;
    let mut trial = checked?;
    mark("closed.span_certificate_accepted");
    if let Some((_, at)) = limit {
        trial.blocked.get_or_insert(Block {
            at,
            reason: "centre-domain or protected-stock chord limit",
        });
    }
    Ok(trial)
}

fn depart(
    planner: &Planner<'_>,
    trial: Trial,
    finishing: bool,
    prior: &CutChords,
) -> (Trial, Ending) {
    let end = trial.chain[trial.chain.len() - 1];
    let incoming = unit(sub(end, trial.chain[trial.chain.len() - 2]));
    for (route, kind) in leads(planner, &trial.material, end, incoming, 1.0) {
        mark("closed.departure");
        let mut outgoing = trial.clone();
        if route.windows(2).all(|chord| {
            interior_legal(planner, chord[0], chord[1])
                && !prior.crosses(chord[0], chord[1], planner.step)
        }) && route
            .iter()
            .skip(1)
            .all(|&p| planner.advance(&mut outgoing, p, None, finishing).is_ok())
            && (!finishing || planner.finish_budget(&outgoing))
        {
            mark("closed.departure_accepted");
            return (outgoing, kind);
        }
    }
    (trial, Ending::Lift)
}

pub(super) fn leads<'a>(
    planner: &'a Planner<'_>,
    material: &'a Material,
    start: Point,
    tangent: Point,
    side: f64,
) -> impl Iterator<Item = (Vec<Point>, Ending)> + 'a {
    let clearance = passes::travel_radius(planner);
    let cleared = move |p| material.clear_capsule(p, p, clearance);
    let methods = [
        (0.0, Ending::Tangent),
        (2.0, Ending::RollOff),
        (1.0, Ending::RollOff),
        (0.5, Ending::RollOff),
        (0.25, Ending::RollOff),
    ];
    methods.into_iter().filter_map(move |(radius, kind)| {
        if cleared(start) {
            return (kind == Ending::Tangent).then_some((vec![start], Ending::Cleared));
        }
        let radius = radius * planner.radius;
        let normal = scale(left(tangent), side);
        let length = if radius == 0.0 {
            2.0 * planner.radius
        } else {
            std::f64::consts::FRAC_PI_2 * radius
        };
        let samples = (length / (0.5 * planner.spacing)).ceil() as usize;
        let mut route = vec![start];
        let mut previous = start;
        for i in 1..=samples {
            let s = length * i as f64 / samples as f64;
            let next = if radius == 0.0 {
                add(start, scale(tangent, s))
            } else {
                let (sin, cos) = (s / radius).sin_cos();
                add(
                    start,
                    add(
                        scale(tangent, radius * sin),
                        scale(normal, radius * (1.0 - cos)),
                    ),
                )
            };
            if !planner.legal(previous, next) {
                return None;
            }
            route.push(next);
            if cleared(next) {
                return Some((route, kind));
            }
            previous = next;
        }
        None
    })
}

/// A live wall strip can fall between the final field stations. Test exact
/// wall chords after the sampled bank stops, including each side of a corner.
pub(super) fn finish_walls(planner: &mut Planner<'_>, frame: Frame) -> bool {
    if planner.reused_entry_chords == 0 {
        return super::wedge::finish_exterior_rim(planner, frame);
    }
    if !has_pocket_wall(planner) {
        return false;
    }
    mark("closed.pocket_wall_finish");
    let mut budget = super::COMPONENT_ITERATION_LIMIT;
    while budget > 0 && finish_pocket_walls(planner, frame, &mut budget) {}
    false
}

fn finish_pocket_walls(planner: &mut Planner<'_>, frame: Frame, budget: &mut usize) -> bool {
    mark("closed.pocket_wall_round");
    let mut spans = Vec::new();
    let mut tips = Vec::new();
    for mut wall in wall::contours_at_spacing(planner, 0.5 * planner.spacing) {
        let side = super::contour_edges(&wall).find_map(|(a, b)| {
            let p = lerp(a, b, 0.5);
            let offset = scale(left(unit(sub(b, a))), planner.material.pitch);
            let [left, right] = [add(p, offset), sub(p, offset)];
            let [left_legal, right_legal] = [left, right].map(|q| planner.field.legal(q, q));
            (left_legal != right_legal)
                .then_some((left_legal, if left_legal { left } else { right }))
        });
        let Some((forward, inside)) = side else {
            continue;
        };
        if !planner.field.enclosed_at(inside) {
            continue;
        }
        if !forward {
            wall.points.reverse();
        }
        let n = wall.points.len();
        let mut corners: Vec<_> = (0..n)
            .filter(|&i| {
                if !wall.closed && (i == 0 || i + 1 == n) {
                    return true;
                }
                let incoming = unit(sub(wall.points[i], wall.points[(i + n - 1) % n]));
                let outgoing = unit(sub(wall.points[(i + 1) % n], wall.points[i]));
                dot(incoming, outgoing) < std::f64::consts::FRAC_1_SQRT_2
            })
            .collect();
        for &i in &corners {
            if !wall.closed && (i == 0 || i + 1 == n) {
                continue;
            }
            let at = wall.points[i];
            let incoming = unit(sub(at, wall.points[(i + n - 1) % n]));
            let outgoing = unit(sub(wall.points[(i + 1) % n], at));
            if dot(left(incoming), outgoing) > 0.0 {
                tips.push(super::closed_corner::Corner {
                    at,
                    incoming,
                    outgoing,
                });
            }
        }
        if wall.closed {
            if let Some(&first) = corners.first() {
                corners.push(first + n);
            } else {
                corners.extend([0, n]);
            }
        }
        spans.extend(corners.windows(2).map(|pair| {
            Contour {
                points: wall
                    .points
                    .iter()
                    .copied()
                    .cycle()
                    .skip(pair[0])
                    .take(pair[1] - pair[0] + 1)
                    .collect(),
                closed: false,
            }
        }));
    }

    let mut remaining = planner.material.residue_cells().count();
    while *budget > 0 {
        let current = planner.current();
        spans.sort_by(|a, b| super::compare_contours(a, b, current, planner.radius, frame));
        let mut next = None;
        for span in &spans {
            for strip in loaded_strips(planner, span) {
                mark("closed.wall_strip");
                let candidate = prepare_spans(planner, &strip, false, true, remaining)
                    .or_else(|_| {
                        mark("closed.wall_strip_allowance");
                        prepare_spans(planner, &strip, true, true, remaining)
                    })
                    .or_else(|block| {
                        let Some(inset) = inset_straight_strip(planner, &strip) else {
                            return Err(block);
                        };
                        mark("closed.wall_strip_inset");
                        prepare_spans(planner, &inset, false, true, remaining).or_else(|_| {
                            mark("closed.wall_strip_inset_allowance");
                            prepare_spans(planner, &inset, true, true, remaining)
                        })
                    });
                match candidate {
                    Ok(candidate) => {
                        next = Some(candidate);
                        break;
                    }
                    Err(block) if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() => {
                        eprintln!(
                            "pocket terminal wall at {:?}: {} (span {:?} to {:?})",
                            block.at,
                            block.reason,
                            strip.points.first(),
                            strip.points.last()
                        );
                    }
                    Err(_) => {}
                }
            }
            if next.is_some() {
                break;
            }
        }
        let Some(Candidate { mut trial, endings }) = next else {
            break;
        };
        certify_travel(planner, &mut trial, true);
        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
            break;
        };
        mark("closed.wall_strip_committed");
        planner.commit_as(trial, PassFamily::WallOffset);
        *budget -= 1;
        remaining = after;
        if endings.is_some_and(|[_, end]| end == Ending::Lift)
            && let Some(at) = planner.current()
        {
            planner.emit(at, planner.safe_z, crate::section::MoveKind::Retract);
        }
    }
    for span in &spans {
        let Some(&end) = span.points.last() else {
            continue;
        };
        if *budget == 0
            || planner.material.clear_capsule(end, end, planner.radius)
            || !tips
                .iter()
                .any(|tip| distance(tip.at, end) <= planner.material.pitch)
        {
            continue;
        }
        let prior = prior_bodies(planner, PassFamily::WallOffset);
        mark("closed.wall_wedge");
        let mut outcome = super::wedge::certify(planner, &span.points, false);
        if outcome.trial.is_none() {
            mark("closed.wall_wedge_allowance");
            outcome = super::wedge::certify(planner, &span.points, true);
        }
        if let Some(gap) = outcome.leftover.filter(|gap| gap.area_mm2 > 0.0) {
            planner.stops.push(Block {
                at: gap.location,
                reason: gap.reason,
            });
        }
        if let Some(trial) = outcome.trial
            && trial.chain.windows(2).all(|chord| {
                planner
                    .field
                    .clears_protected(chord[0], chord[1], planner.radius)
                    && !super::crossings::crosses_prior(planner, &prior, chord)
            })
            && let Some(after) = remaining_after_pass(remaining, &trial.material)
        {
            mark("closed.wall_wedge_committed");
            let route = trial.chain.clone();
            planner.commit_as(trial, PassFamily::WallOffset);
            super::wedge::withdraw(planner, &route);
            remaining = after;
            *budget -= 1;
        }
    }
    let before = *budget;
    super::closed_corner::finish(planner, &tips, budget);
    *budget < before
}

fn inset_straight_strip(planner: &Planner<'_>, strip: &Contour) -> Option<Contour> {
    let [first, .., last] = strip.points.as_slice() else {
        return None;
    };
    let band = crate::tolerance::band(&planner.level.section, planner.radius);
    if distance(*first, *last) <= planner.step
        || strip.points.iter().any(|&p| {
            segment_distance(p, *first, *last) > crate::tolerance::chart_roundoff(planner.radius)
        })
    {
        return None;
    }
    let offset = scale(left(unit(sub(*last, *first))), 2.0 * band);
    Some(Contour {
        points: strip
            .points
            .iter()
            .map(|&point| add(point, offset))
            .collect(),
        closed: false,
    })
}

fn loaded_strips(planner: &Planner<'_>, span: &Contour) -> Vec<Contour> {
    let radius = planner.radius;
    let clearance = passes::travel_radius(planner);
    let mut strips = Vec::new();
    let mut points = Vec::new();
    for chord in span.points.windows(2) {
        let [a, b] = [chord[0], chord[1]];
        let normal = scale(left(unit(sub(b, a))), planner.step);
        let p = add(lerp(a, b, 0.5), normal);
        if planner.field.legal(p, p)
            && planner.material.clear_capsule(p, p, radius)
            && !planner.material.clear_capsule(a, b, radius)
            && !planner.material.clear_capsule(a, b, clearance)
        {
            if points.is_empty() {
                points.push(a);
            }
            points.push(b);
        } else if !points.is_empty() {
            strips.push(Contour {
                points: std::mem::take(&mut points),
                closed: false,
            });
        }
    }
    if !points.is_empty() {
        strips.push(Contour {
            points,
            closed: false,
        });
    }
    strips
}
