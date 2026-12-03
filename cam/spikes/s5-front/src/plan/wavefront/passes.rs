//! Turn oriented level sets into certified passes through live stock.

use std::cell::Cell;

use crate::section::{LeadTag, MoveKind, Point, segments};

use super::super::{
    Block, Join, LINK_MARGIN, Planner, Shape, Trial,
    contour::{Contour, signed_curvature, tangent_runup},
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
};
use super::{frame::Frame, wall, wall_lead::Boundary};

pub(super) fn clip(
    planner: &Planner<'_>,
    contour: &Contour,
    boundary: &crate::section::Polylines,
    boundary_tolerance: f64,
    admissible: impl Fn(Point, Point) -> bool,
) -> Vec<Contour> {
    let points = &contour.points;
    let edges = segments(boundary);
    let mut open = Vec::new();
    let mut chain = Vec::new();
    let tolerance = planner.radius * 1e-8;
    let mut broken = false;
    let count = if contour.closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    if count == 0 {
        return open;
    }
    for (a, b) in points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(count)
    {
        let mut cuts = vec![0.0, 1.0];
        let heading = sub(b, a);
        let length_squared = dot(heading, heading);
        if length_squared <= tolerance.powi(2) {
            continue;
        }
        if !admissible(a, b) {
            for (c, d) in edges.clone() {
                cuts.extend(
                    super::super::field::intersection_parameters(a, b, c, d)
                        .into_iter()
                        .flatten(),
                );
                // Clipping must also split at the ends of a boundary
                // segment if the source is just outside and parallel.
                cuts.extend([c, d].into_iter().filter_map(|p| {
                    if boundary_tolerance == 0.0 || segment_distance(p, a, b) > boundary_tolerance {
                        return None;
                    }
                    let t = dot(sub(p, a), heading) / length_squared;
                    (0.0..1.0).contains(&t).then_some(t)
                }));
            }
        }
        cuts.sort_by(f64::total_cmp);
        for span in cuts.windows(2) {
            let [c, d] = [lerp(a, b, span[0]), lerp(a, b, span[1])];
            if distance(c, d) <= tolerance {
                continue;
            }
            if admissible(c, d) {
                if chain.last().is_none_or(|&p| distance(p, c) > tolerance) {
                    chain.push(c);
                }
                chain.push(d);
            } else {
                broken = true;
                if chain.len() > 1 {
                    open.push(Contour {
                        points: std::mem::take(&mut chain),
                        closed: false,
                    });
                }
            }
        }
    }
    if chain.len() > 1 {
        if contour.closed && !broken {
            chain.pop();
            open.push(Contour {
                points: chain,
                closed: true,
            });
        } else if contour.closed
            && open
                .first()
                .and_then(|span| span.points.first())
                .zip(chain.last())
                .is_some_and(|(&a, &b)| distance(a, b) <= tolerance)
        {
            chain.extend(open.remove(0).points.into_iter().skip(1));
            open.push(Contour {
                points: chain,
                closed: false,
            });
        } else {
            open.push(Contour {
                points: chain,
                closed: false,
            });
        }
    }
    open
}

pub(super) fn certify(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    finishing: bool,
) -> Result<Trial, Block> {
    certify_with_join(planner, chain, finishing, Join::Lift(None))
}

pub(super) fn certify_with_join(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    finishing: bool,
    join: Join,
) -> Result<Trial, Block> {
    let trial = certify_prefix(planner, chain, finishing, join)?;
    if let Some(block) = trial.blocked {
        return Err(block);
    }
    Ok(trial)
}

pub(super) fn certify_prefix(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    finishing: bool,
    join: Join,
) -> Result<Trial, Block> {
    if chain.len() < 2 {
        return Err(Block {
            at: chain.first().copied().unwrap_or(planner.field.origin),
            reason: "wavefront has no usable chord",
        });
    }
    // The same chord guard owns geometry, climb and engagement. The old
    // paths only inform the link planner when the chosen trial is committed.
    let history = std::mem::take(&mut planner.cut_chords);
    let result = planner.try_chain(chain, join, finishing, Shape::Front);
    planner.cut_chords = history;
    let mut trial = result?;
    trial.front = true;
    Ok(trial)
}

pub(super) fn certify_travel(planner: &Planner<'_>, trial: &mut Trial) -> Option<usize> {
    certify_travel_with(planner, trial, None)
}

pub(super) fn certify_open_travel(planner: &mut Planner<'_>, trial: &mut Trial) {
    let travel = super::arrival::unposted_travel(planner);
    certify_travel_with(planner, trial, travel);
}

fn certify_travel_with(
    planner: &Planner<'_>,
    trial: &mut Trial,
    mut section: Option<super::arrival::SectionTravel>,
) -> Option<usize> {
    // A chord labelled as air must remain clear when sampled in the
    // section chart. Allow for a stock sample moving between two cells
    // as the planning and replay lattices rotate relative to one another.
    let radius = travel_radius(planner);
    let start = trial.chain[0];
    planner.prefer_stay_down(trial, start);
    if matches!(trial.join, Join::ClearRapid | Join::Down)
        && planner.current().is_some_and(|from| {
            std::iter::once(from)
                .chain(trial.return_link.iter().copied())
                .zip(trial.return_link.iter().copied().chain([start]))
                .any(|(a, b)| !planner.material.clear_capsule(a, b, radius))
        })
    {
        trial.join = Join::Lift(Some(start));
        trial.return_link.clear();
    }

    let mut material = planner.material.clone();
    let mut after_lead = None;
    for (i, (chord, clear)) in trial
        .chain
        .windows(2)
        .zip(&mut trial.clear_chords)
        .enumerate()
    {
        let [a, b] = [chord[0], chord[1]];
        // Test against committed stock plus earlier chords of this pass.
        // A cleared chord is travel even when the whole contour is a lap.
        *clear = section.as_ref().map_or_else(
            || material.clear_capsule(a, b, radius),
            |section| section.clear(a, b) && material.clear_capsule(a, b, planner.radius),
        );
        if !*clear {
            if let Some(section) = &mut section {
                section.stamp(a, b);
            }
            let samples = (distance(a, b) / material.pitch).ceil().max(1.0) as usize;
            material.stamp(a);
            for i in 1..=samples {
                material.stamp(lerp(a, b, i as f64 / samples as f64));
            }
        }
        if trial.wall_front_lead == Some(i + 1) {
            after_lead = Some(material.residue_cells().count());
        }
    }
    trial.material = material;
    after_lead
}

pub(super) fn travel_radius(planner: &Planner<'_>) -> f64 {
    planner.radius + LINK_MARGIN + planner.material.pitch * std::f64::consts::SQRT_2
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Cleared,
    Tangent,
    RollOff,
    Retrace,
    Lift,
    WallLead(usize),
}

impl Ending {
    fn rank(self) -> usize {
        match self {
            Self::Cleared | Self::Tangent => 0,
            Self::RollOff | Self::Retrace | Self::WallLead(_) => 1,
            Self::Lift => 3,
        }
    }
}

fn wall_leads_enabled() -> bool {
    std::env::var_os("S5_WALL_LEADS").is_some_and(|value| value == "1")
}

pub(super) fn has_wall_lead(endings: [Ending; 2]) -> bool {
    endings.iter().any(|end| matches!(end, Ending::WallLead(_)))
}

pub(super) struct Candidate {
    pub(super) trial: Trial,
    pub(super) endings: Option<[Ending; 2]>,
}

pub(super) fn prepare(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
    frame: Frame,
) -> Result<Candidate, Block> {
    if contour.closed {
        let lap = closed(planner, contour, finishing, wall, frame);
        if lap.is_err()
            && !wall
            && wall_leads_enabled()
            && let Some(candidate) = open_at_wall_contacts(planner, contour, frame)
        {
            return Ok(candidate);
        }
        return lap;
    }
    if !wall {
        let points = &contour.points;
        let back = pre_wall_turn(planner, points.iter().rev().copied());
        let front = pre_wall_turn(planner, points.iter().copied());
        if (front != 0 || back != 0) && front + back + 1 < points.len() {
            let body = Contour {
                points: points[front..points.len() - back].to_vec(),
                closed: false,
            };
            if let Ok(candidate) = prepare_open(planner, &body, finishing, false, false, frame) {
                return Ok(candidate);
            }
        }
    }
    prepare_open(planner, contour, finishing, wall, true, frame)
}

fn pre_wall_turn(planner: &Planner<'_>, mut from_wall: impl Iterator<Item = Point>) -> usize {
    let Some(wall) = from_wall.next() else {
        return 0;
    };
    if planner.pocket_link_clear(wall, wall)
        || !segments(&planner.level.section.centre_domain_polylines)
            .any(|(a, b)| segment_distance(wall, a, b) <= planner.material.pitch)
    {
        return 0;
    }
    let mut next = wall;
    let mut travel = 0.0;
    let mut points = from_wall.peekable();
    let mut trim = 0;
    while let Some(point) = points.next() {
        travel += distance(point, next);
        if travel > planner.radius * super::FIELD_PITCH_RADIUS {
            break;
        }
        trim += 1;
        // Marching squares uses a cell adjacent to the wall to locate
        // this turn. Take the departure tangent from the body beyond
        // that cell, where the wall interpolation cannot rotate it.
        if let Some(&previous) = points.peek()
            && signed_curvature(previous, point, next).abs() * planner.radius > 1.0
        {
            let mut body = point;
            let mut run = 0.0;
            for p in points {
                run += distance(body, p);
                trim += 1;
                if run >= planner.radius * super::FIELD_PITCH_RADIUS {
                    return trim;
                }
                body = p;
            }
            return 0;
        }
        next = point;
    }
    0
}

fn prepare_open(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
    allow_lift: bool,
    frame: Frame,
) -> Result<Candidate, Block> {
    let points = if wall {
        contour.points.clone()
    } else {
        let Some(mut resampled) = contour.resample(planner.spacing, super::super::MAX_VERTICES)
        else {
            return Err(Block {
                at: centroid(&contour.points),
                reason: "front did not resolve to a usable chain",
            });
        };
        resampled.smooth(1);
        resampled.points
    };
    let mut failure = Block {
        at: centroid(&points),
        reason: "front has no certified approach from cleared stock",
    };
    let experiment = !wall && allow_lift && wall_leads_enabled();
    let trace = std::env::var_os("S5_TRACE_WALL_LEAD_STARTS").is_some();
    let start_observations = ApproachObservations::default();
    let end_observations = ApproachObservations::default();
    let mut starts = departures(
        planner,
        points.iter().rev().copied().collect(),
        wall,
        -1.0,
        (experiment || trace).then_some(&start_observations),
        trace,
    );
    let ends = departures(
        planner,
        points.clone(),
        wall,
        1.0,
        experiment.then_some(&end_observations),
        false,
    );
    // Exhaust tangent pairs before considering roll-offs or the wall stop.
    for start in &mut starts {
        start.route.reverse();
    }
    for rank in 0..=4 {
        for start in &starts {
            for end in &ends {
                if start.kind == Ending::Lift
                    || (!allow_lift && end.kind == Ending::Lift)
                    || start.kind.rank() + end.kind.rank() != rank
                    || start.trim + end.trim + 1 >= points.len()
                {
                    continue;
                }
                match certify(planner, open_chain(&points, start, end), finishing) {
                    Ok(trial) if !finishing || planner.finish_budget(&trial) => {
                        if planner.pocket_link_clear(trial.chain[0], trial.chain[0]) {
                            if experiment
                                && end.kind == Ending::Lift
                                && let Some(candidate) = wall_lead_pass(
                                    planner,
                                    &points[start.trim..],
                                    Some(start),
                                    frame,
                                    [false, end_observations.leaves_domain.get()],
                                )
                            {
                                return Ok(candidate);
                            }
                            if !wall
                                && let Some(candidate) = alternate_approach(
                                    planner, &points, &starts, start, end, &trial, finishing,
                                )
                            {
                                return Ok(candidate);
                            }
                            return Ok(Candidate {
                                trial,
                                endings: Some([start.kind, end.kind]),
                            });
                        }
                        if trace {
                            start_observations.note_start(planner, trial.chain[0]);
                        }
                    }
                    Ok(_) => {}
                    Err(block) => failure = block,
                }
            }
        }
    }
    if trace {
        eprintln!(
            "s5_start_refusal level={} wall={wall} lift={allow_lift} domain={} margin_only={} ordinary_start={} reason={}",
            planner.level.level,
            start_observations.leaves_domain.get(),
            start_observations.margin_only.get(),
            starts.iter().any(|start| start.kind != Ending::Lift),
            failure.reason,
        );
    }
    if experiment
        && let Some(candidate) = wall_lead_pass(
            planner,
            &points,
            None,
            frame,
            [
                start_observations.leaves_domain.get(),
                end_observations.leaves_domain.get(),
            ],
        )
    {
        return Ok(candidate);
    }
    Err(failure)
}

fn lead_boundary<'a>(
    planner: &Planner<'_>,
    rings: &'a crate::section::Polylines,
    frame: Frame,
) -> Boundary<'a> {
    Boundary {
        rings,
        band: crate::tolerance::band(&planner.level.section, planner.radius),
        spacing: planner.material.pitch * 0.5,
        radius: planner.radius,
        frame,
    }
}

fn wall_lead_pass(
    planner: &mut Planner<'_>,
    points: &[Point],
    ordinary_start: Option<&Departure>,
    frame: Frame,
    [start_left_domain, end_left_domain]: [bool; 2],
) -> Option<Candidate> {
    let [first, second, ..] = points else {
        return None;
    };
    let [.., before_end, end] = points else {
        return None;
    };
    let inset = wall::interior_boundary(planner);
    let boundary = lead_boundary(planner, &inset, frame);
    let legal = |a, b| planner.legal(a, b) && wall::field_clear(planner, a, b);
    let mut approach = if let Some(start) = ordinary_start {
        start.route.clone()
    } else if planner.pocket_link_clear(*first, *first) {
        vec![*first]
    } else {
        let mut lead = boundary.walk(*first, *second, start_left_domain, legal, |p| {
            planner.pocket_link_clear(p, p)
        })?;
        lead.reverse();
        lead
    };
    let wall_start = ordinary_start.is_none() && approach.len() > 1;
    let body = &points[1..];
    if wall_start {
        round_join(&mut approach, body, &boundary, legal);
    }
    let (mut trial, approach_chords) = certify_wall_approach(planner, approach, body, wall_start)?;
    // The exit walks to clearance on the sweep of the approach and body.
    let mut exit_chords = 0;
    if !trial
        .material
        .clear_capsule(*end, *end, travel_radius(planner))
    {
        let legal = |a, b| planner.legal(a, b) && wall::field_clear(planner, a, b);
        let exit = boundary.walk(*end, *before_end, end_left_domain, legal, |p| {
            trial.material.clear_capsule(p, p, travel_radius(planner))
        })?;
        let mut chain = trial.chain;
        let exit = exit[1..].to_vec();
        let body_chords = chain.len() - 1;
        let exit_start = round_join(&mut chain, &exit, &boundary, legal);
        chain.extend(exit);
        trial = certify_prefix(planner, chain, false, Join::Lift(None)).ok()?;
        // A refused chord is never emitted. Retain a prefix only when the
        // complete body and an already-clear departure survived.
        let &last = trial.chain.last()?;
        if trial.chain.len() <= body_chords
            || !trial
                .material
                .clear_capsule(last, last, travel_radius(planner))
        {
            return None;
        }
        trial.blocked = None;
        exit_chords = (trial.chain.len() - 1).saturating_sub(exit_start);
    }
    let start = if wall_start {
        Ending::WallLead(approach_chords)
    } else {
        ordinary_start.map_or(Ending::Cleared, |start| start.kind)
    };
    let end = if exit_chords > 0 {
        Ending::WallLead(exit_chords)
    } else {
        Ending::Cleared
    };
    let endings = [start, end];
    has_wall_lead(endings).then_some(Candidate {
        trial,
        endings: Some(endings),
    })
}

fn certify_wall_approach(
    planner: &mut Planner<'_>,
    mut lead: Vec<Point>,
    body: &[Point],
    wall_start: bool,
) -> Option<(Trial, usize)> {
    let lead_chords = lead.len() - 1;
    lead.extend_from_slice(body);
    let failed = match certify(planner, lead.clone(), false) {
        Ok(trial) => return Some((trial, lead_chords)),
        Err(block) => block.at,
    };
    let blocked = lead[..=lead_chords].iter().position(|&p| p == failed)?;
    if !wall_start || blocked < 2 {
        return None;
    }

    // A failed wall chord is a hard end to the approach. If the certified
    // prefix already met the body, resume there and discard the intervening
    // part of the lead and the earlier part of the body.
    for i in (0..blocked - 1).rev() {
        let [a, b] = [lead[i], lead[i + 1]];
        let contact = lead[lead_chords..]
            .windows(2)
            .enumerate()
            .filter_map(|(j, chord)| {
                let stations =
                    super::super::field::intersection_parameters(a, b, chord[0], chord[1])?;
                Some((stations[0].max(stations[1]), lead_chords + j + 1))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        if let Some((station, body_from)) = contact {
            let mut trimmed = lead[..=i].to_vec();
            let contact = lerp(a, b, station);
            if distance(a, contact) > super::super::EPS {
                trimmed.push(contact);
            }
            let lead_chords = trimmed.len() - 1;
            trimmed.extend_from_slice(&lead[body_from..]);
            return certify(planner, trimmed, false)
                .ok()
                .map(|trial| (trial, lead_chords));
        }
    }
    None
}

fn round_join(
    incoming: &mut Vec<Point>,
    outgoing: &[Point],
    boundary: &Boundary<'_>,
    legal: impl Fn(Point, Point) -> bool,
) -> usize {
    let end = incoming.len() - 1;
    let ([.., a, corner], [b, ..]) = (incoming.as_slice(), outgoing) else {
        return end;
    };
    let curve = super::wall_lead::fillet([*a, *corner, *b], boundary.radius, boundary.band, legal);
    if !curve.is_empty() {
        incoming.pop();
        incoming.extend(curve);
        return end - 1;
    }
    end
}

fn open_at_wall_contacts(
    planner: &mut Planner<'_>,
    contour: &Contour,
    frame: Frame,
) -> Option<Candidate> {
    let inset = wall::interior_boundary(planner);
    let boundary = lead_boundary(planner, &inset, frame);
    let points = &contour.points;
    let contacts: Vec<_> = points
        .iter()
        .enumerate()
        .filter(|(_, p)| boundary.touches(**p))
        .map(|(i, _)| i)
        .collect();
    if !contacts
        .iter()
        .any(|&i| planner.pocket_link_clear(points[i], points[i]))
    {
        return None;
    }
    let mut spans = contacts
        .iter()
        .copied()
        .zip(contacts.iter().copied().cycle().skip(1))
        .map(|(start, end)| {
            let count = (end + points.len() - start) % points.len();
            let count = if count == 0 { points.len() } else { count };
            let span: Vec<_> = points
                .iter()
                .copied()
                .cycle()
                .skip(start)
                .take(count + 1)
                .collect();
            let length: f64 = span.windows(2).map(|w| distance(w[0], w[1])).sum();
            (length, frame.key(points[start]), span)
        })
        .collect::<Vec<_>>();
    spans.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    spans
        .into_iter()
        .find_map(|(_, _, points)| wall_lead_pass(planner, &points, None, frame, [false; 2]))
}

pub(super) fn tag_wall_leads(
    planner: &mut Planner<'_>,
    chain: &[Point],
    first: usize,
    ends: [Ending; 2],
) {
    let emitted = &planner.path[first.saturating_sub(1)..];
    for (side, ending) in ends.into_iter().enumerate() {
        let Ending::WallLead(count) = ending else {
            continue;
        };
        if count == 0 || count >= chain.len() {
            continue;
        }
        let offset = if side == 0 {
            0
        } else {
            chain.len() - 1 - count
        };
        let lead = &chain[offset..=offset + count];
        if let Some(index) = emitted.windows(lead.len()).position(|span| {
            span.iter().zip(lead).all(|(p, q)| p.xy() == *q)
                && span[1..]
                    .iter()
                    .all(|p| p.z_chart_depth == planner.level.depth)
        }) {
            let first_chord = first.saturating_sub(1) + index + 1;
            // The emitter may post a long, swept-clear span as a rapid.
            // Lead tags describe only lateral cut and fed travel chords.
            let mut start = None;
            for chord in first_chord..=first_chord + count {
                if chord < first_chord + count
                    && matches!(
                        planner.path[chord].kind,
                        MoveKind::Cut | MoveKind::WallContour | MoveKind::Lead | MoveKind::Link
                    )
                {
                    start.get_or_insert(chord);
                } else if let Some(first_chord) = start.take() {
                    planner.lead_tags.push(LeadTag {
                        first_chord,
                        last_chord: chord - 1,
                    });
                }
            }
        }
    }
}

fn open_chain(points: &[Point], start: &Departure, end: &Departure) -> Vec<Point> {
    let mut chain = start.route.clone();
    chain.extend_from_slice(&points[start.trim + 1..points.len() - end.trim - 1]);
    chain.extend_from_slice(&end.route);
    chain
}

fn alternate_approach(
    planner: &mut Planner<'_>,
    points: &[Point],
    starts: &[Departure],
    start: &Departure,
    end: &Departure,
    initial: &Trial,
    finishing: bool,
) -> Option<Candidate> {
    let prior = super::closed::prior_bodies(planner, crate::section::PassFamily::OneWayOffset);
    let crosses = |planner: &Planner<'_>, chain: &[Point]| {
        chain
            .windows(2)
            .any(|pair| super::crossings::crosses_prior(planner, &prior, pair))
    };
    if !crosses(planner, &start.route) {
        return None;
    }
    // Preserve the whole cut. An alternate clears every cell the original
    // approach and body clear, and reaches the same departure.
    const APPROACH_TRIALS_PER_KIND: usize = 12;
    let mut trials = [0; 2];
    for alternate in starts {
        let kind = usize::from(alternate.kind == Ending::RollOff);
        if alternate.kind == Ending::Lift
            || alternate.trim + end.trim + 1 >= points.len()
            || trials[kind] == APPROACH_TRIALS_PER_KIND
        {
            continue;
        }
        let chain = open_chain(points, alternate, end);
        if crosses(planner, &chain)
            || !chain
                .windows(2)
                .all(|pair| super::wall::field_clear(planner, pair[0], pair[1]))
        {
            continue;
        }
        trials[kind] += 1;
        if let Ok(trial) = certify(planner, chain, finishing)
            && (!finishing || planner.finish_budget(&trial))
            && planner.pocket_link_clear(trial.chain[0], trial.chain[0])
            && trial
                .material
                .residue_points()
                .all(|point| initial.material.occupied(point))
        {
            return Some(Candidate {
                trial,
                endings: Some([alternate.kind, end.kind]),
            });
        }
    }
    None
}

struct Departure {
    trim: usize,
    route: Vec<Point>,
    kind: Ending,
}

#[derive(Default)]
struct ApproachObservations {
    leaves_domain: Cell<bool>,
    margin_only: Cell<bool>,
}

impl ApproachObservations {
    fn note_start(&self, planner: &Planner<'_>, point: Point) {
        if !self.margin_only.get()
            && planner.legal(point, point)
            && !planner
                .material
                .clear_capsule(point, point, planner.radius + LINK_MARGIN)
            && planner.material.clear_capsule(point, point, planner.radius)
        {
            self.margin_only.set(true);
        }
    }
}

fn departures(
    planner: &Planner<'_>,
    points: Vec<Point>,
    wall: bool,
    cleared_side: f64,
    observations: Option<&ApproachObservations>,
    trace: bool,
) -> Vec<Departure> {
    let mut candidates = Vec::new();
    let Some(&endpoint) = points.last() else {
        return candidates;
    };
    if planner.pocket_link_clear(endpoint, endpoint) {
        return vec![Departure {
            trim: 0,
            route: vec![endpoint],
            kind: Ending::Cleared,
        }];
    }
    let observe_start = |point| {
        if trace && let Some(observations) = observations {
            observations.note_start(planner, point);
        }
    };
    let domain_failure = || {
        if let Some(observations) = observations {
            observations.leaves_domain.set(true);
        }
    };
    observe_start(endpoint);
    for (trim, i) in (1..points.len()).rev().enumerate() {
        let [from, at] = [points[i - 1], points[i]];
        let tangent = unit(sub(at, from));
        if !wall && points_toward_wall(planner, at, tangent) {
            if observations.is_some_and(|state| !state.leaves_domain.get())
                && !planner.legal(at, add(at, scale(tangent, 3.0 * planner.radius)))
            {
                domain_failure();
            }
            continue;
        }
        let curvature = i
            .checked_sub(2)
            .map(|previous| signed_curvature(points[previous], from, at));
        for route in tangent_exit_observed(planner, at, tangent, observe_start, domain_failure)
            .into_iter()
            .chain(curvature.filter(|_| !wall).and_then(|curvature| {
                let sagitta = curvature.abs() * planner.radius.powi(2) * 0.5;
                (sagitta >= planner.material.pitch)
                    .then(|| {
                        curved_exit(
                            planner,
                            at,
                            tangent,
                            curvature,
                            observe_start,
                            domain_failure,
                        )
                    })
                    .flatten()
            }))
        {
            candidates.push(Departure {
                trim,
                route,
                kind: Ending::Tangent,
            });
        }
    }
    for (trim, pair) in points.windows(2).rev().enumerate() {
        let [from, at] = [pair[0], pair[1]];
        let tangent = unit(sub(at, from));
        if let Some(route) = trace_roll_off(
            planner,
            at,
            tangent,
            cleared_side,
            |p| {
                observe_start(p);
                planner.pocket_link_clear(p, p)
            },
            domain_failure,
        ) {
            candidates.push(Departure {
                trim,
                route,
                kind: Ending::RollOff,
            });
        }
    }
    candidates.push(Departure {
        trim: 0,
        route: vec![endpoint],
        kind: Ending::Lift,
    });
    candidates
}

fn points_toward_wall(planner: &Planner<'_>, at: Point, tangent: Point) -> bool {
    let offsets = || {
        segments(&planner.level.section.centre_domain_polylines).filter_map(move |(a, b)| {
            let d = sub(b, a);
            let length_squared = dot(d, d);
            (length_squared > 0.0).then(|| {
                let t = (dot(sub(at, a), d) / length_squared).clamp(0.0, 1.0);
                sub(lerp(a, b, t), at)
            })
        })
    };
    let nearest = offsets()
        .map(|offset| distance(offset, [0.0; 2]))
        .fold(f64::INFINITY, f64::min);
    nearest <= planner.radius
        && offsets().any(|offset| {
            distance(offset, [0.0; 2]) <= nearest + planner.material.pitch
                && dot(tangent, unit(offset)) > super::FIELD_PITCH_RADIUS
        })
}

pub(super) fn tangent_exit(
    planner: &Planner<'_>,
    start: Point,
    tangent: Point,
) -> Option<Vec<Point>> {
    tangent_exit_observed(planner, start, tangent, |_| {}, || {})
}

fn tangent_exit_observed(
    planner: &Planner<'_>,
    start: Point,
    tangent: Point,
    observe_start: impl Fn(Point),
    domain_failure: impl Fn(),
) -> Option<Vec<Point>> {
    let length = 3.0 * planner.radius;
    let samples = (length / (planner.material.pitch * 0.5)).ceil() as usize;
    let at = |i| add(start, scale(tangent, length * i as f64 / samples as f64));
    // An illegal prefix of a straight ray stays illegal as it grows.
    // Find the last legal station before looking for the cleared centre.
    let (mut legal, mut beyond) = (0, samples + 1);
    while beyond - legal > 1 {
        let middle = (legal + beyond) / 2;
        if planner.legal(start, at(middle)) {
            legal = middle;
        } else {
            beyond = middle;
        }
    }
    let clear = (1..=legal)
        .find(|&i| {
            let p = at(i);
            observe_start(p);
            planner
                .material
                .clear_capsule(p, p, planner.radius + LINK_MARGIN)
        })
        .or_else(|| {
            if legal < samples {
                domain_failure();
            }
            None
        })?;
    let end = at(clear);
    let previous = at(clear - 1);
    let mut route: Vec<_> = (0..clear).map(at).collect();
    append_breaks(
        planner,
        &mut route,
        end,
        clearance_breaks(planner, previous, end),
    );
    route.push(end);
    Some(route)
}

fn curved_exit(
    planner: &Planner<'_>,
    start: Point,
    tangent: Point,
    curvature: f64,
    observe_start: impl Fn(Point),
    domain_failure: impl Fn(),
) -> Option<Vec<Point>> {
    let limit = (std::f64::consts::FRAC_PI_2 / curvature.abs()).min(3.0 * planner.radius);
    trace_exit(
        planner,
        start,
        limit,
        |s| {
            let (sine, cosine) = (s * curvature).sin_cos();
            add(
                start,
                add(
                    scale(tangent, sine / curvature),
                    scale(left(tangent), (1.0 - cosine) / curvature),
                ),
            )
        },
        observe_start,
        domain_failure,
    )
}

fn trace_exit(
    planner: &Planner<'_>,
    start: Point,
    length: f64,
    point: impl Fn(f64) -> Point,
    observe_start: impl Fn(Point),
    domain_failure: impl Fn(),
) -> Option<Vec<Point>> {
    let mut route = vec![start];
    let mut previous = start;
    // Sample the approach to clearance at the same scale as the stock
    // certificate so one chord cannot straddle a long transition.
    let intervals = (length / (planner.material.pitch * 0.5)).ceil() as usize;
    for i in 1..=intervals {
        let next = point(length * i as f64 / intervals as f64);
        if !planner.legal(previous, next) {
            domain_failure();
            return None;
        }
        observe_start(next);
        if planner
            .material
            .clear_capsule(next, next, planner.radius + LINK_MARGIN)
        {
            // Resolve the transition within the last chord using the stock
            // raster. The cutter-radius boundary ends removal. The inflated
            // boundary is where the existing travel certificate can take over.
            append_breaks(
                planner,
                &mut route,
                next,
                clearance_breaks(planner, previous, next),
            );
            route.push(next);
            return Some(route);
        }
        route.push(next);
        previous = next;
    }
    None
}

fn clearance_breaks(planner: &Planner<'_>, from: Point, clear_end: Point) -> [Point; 2] {
    [planner.radius, planner.radius + super::super::LINK_MARGIN].map(|radius| {
        let (mut active, mut clear) = (0.0, 1.0);
        for _ in 0..6 {
            let t = (active + clear) * 0.5;
            if planner
                .material
                .clear_capsule(lerp(from, clear_end, t), clear_end, radius)
            {
                clear = t;
            } else {
                active = t;
            }
        }
        lerp(from, clear_end, clear)
    })
}

fn append_breaks(planner: &Planner<'_>, route: &mut Vec<Point>, end: Point, breaks: [Point; 2]) {
    let tolerance = planner.radius * 1e-8;
    for boundary in breaks {
        if route
            .last()
            .is_some_and(|&p| distance(p, boundary) > tolerance)
            && distance(boundary, end) > tolerance
        {
            route.push(boundary);
        }
    }
}

pub(super) fn wall_roll_off(planner: &Planner<'_>, trial: &Trial) -> Option<Vec<Point>> {
    let [.., previous, at] = trial.chain.as_slice() else {
        return None;
    };
    trace_roll_off(
        planner,
        *at,
        unit(sub(*at, *previous)),
        1.0,
        |p| trial.material.clear_capsule(p, p, travel_radius(planner)),
        || {},
    )
}

fn roll_off(planner: &Planner<'_>, start: Point, tangent: Point, side: f64) -> Option<Vec<Point>> {
    trace_roll_off(
        planner,
        start,
        tangent,
        side,
        |p| planner.pocket_link_clear(p, p),
        || {},
    )
}

fn trace_roll_off(
    planner: &Planner<'_>,
    start: Point,
    tangent: Point,
    side: f64,
    cleared: impl Fn(Point) -> bool,
    domain_failure: impl Fn(),
) -> Option<Vec<Point>> {
    // Spread the lateral move into the cleared swath over a shallow turn.
    let radius = 2.0 * planner.radius;
    let n = (std::f64::consts::PI * radius / planner.spacing).ceil() as usize;
    let normal = scale(left(tangent), side);
    let mut route = vec![start];
    let mut previous = start;
    for i in 1..=n {
        let angle = std::f64::consts::PI * i as f64 / n as f64;
        let (sine, cosine) = angle.sin_cos();
        let next = add(
            start,
            add(
                scale(tangent, radius * sine),
                scale(normal, radius * (1.0 - cosine)),
            ),
        );
        if !planner.legal(previous, next) {
            domain_failure();
            return None;
        }
        route.push(next);
        if cleared(next) {
            return Some(route);
        }
        previous = next;
    }
    None
}

fn closed(
    planner: &mut Planner<'_>,
    contour: &Contour,
    finishing: bool,
    wall: bool,
    frame: Frame,
) -> Result<Candidate, Block> {
    let points = &contour.points;
    let mut failure = Block {
        at: centroid(points),
        reason: "closed front has no certified full lap with cleared leads",
    };
    let axis = frame.primary();
    let extent = points
        .iter()
        .map(|&p| distance(p, frame.centre))
        .fold(0.0_f64, f64::max);
    let target = planner
        .wavefront_pose()
        .unwrap_or_else(|| add(frame.centre, scale(axis, extent)));
    let tolerance = frame.tolerance();
    let key = |p: Point| {
        (
            (distance(p, target) / tolerance).round() as i64,
            frame.key(p),
        )
    };
    let mut stations = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .enumerate()
        .map(|(i, (a, b))| {
            let d = sub(b, a);
            let t = (dot(sub(target, a), d) / dot(d, d)).clamp(0.0, 1.0);
            (i, a, b, t)
        })
        .filter(|&(_, a, b, _)| distance(a, b) > tolerance)
        .flat_map(|(i, a, b, t)| [(i, a, b, t), (i, a, b, 0.5)])
        .collect::<Vec<_>>();
    stations.sort_by_cached_key(|&(_, a, b, t)| key(lerp(a, b, t)));
    // A finer dump must not use the seam budget on a cluster of stations
    // whose actual offsets are indistinguishable on the stock raster.
    let mut distinct = Vec::with_capacity(super::super::MAX_STARTS);
    for station @ (_, a, b, t) in stations {
        let p = lerp(a, b, t);
        if distinct
            .iter()
            .all(|(_, q)| distance(p, *q) > planner.material.pitch)
        {
            distinct.push((station, p));
            if distinct.len() == super::super::MAX_STARTS {
                break;
            }
        }
    }
    let mut stations: Vec<_> = distinct.into_iter().map(|(station, _)| station).collect();
    let mut forward_stations = Vec::new();
    if wall && planner.current().is_some() {
        forward_stations.clone_from(&stations);
        stations.sort_by_cached_key(|&(seam, a, b, t)| {
            let at = lerp(a, b, t);
            let next = if distance(at, b) <= tolerance {
                points[(seam + 2) % points.len()]
            } else {
                b
            };
            // Rank the approach in cleared space. The seam on the exact
            // offset can be much farther along than the tool's actual start.
            let heading = unit(sub(at, next));
            let approach = if planner.pocket_link_clear(at, at) {
                Some(at)
            } else {
                tangent_exit(planner, at, heading).and_then(|route| route.last().copied())
            };
            (approach.is_none(), approach.map_or(key(at), key), key(at))
        });
    }
    #[derive(Clone, Copy)]
    enum WallApproach {
        Tangent,
        Blend,
    }
    let candidates = [WallApproach::Tangent, WallApproach::Blend]
        .into_iter()
        .flat_map(|method| {
            forward_stations
                .iter()
                .copied()
                .map(move |station| (Some(method), station))
        })
        .chain(stations.into_iter().map(|station| (None, station)));
    for (method, (seam, a, b, t)) in candidates {
        let at = lerp(a, b, t);
        let mut lap = vec![at];
        lap.extend(
            points
                .iter()
                .copied()
                .cycle()
                .skip(seam + 1)
                .take(points.len()),
        );
        lap.push(at);
        lap.dedup_by(|a, b| distance(*a, *b) <= tolerance);
        let periodic = !wall && planner.field.enclosed_at(at);
        if periodic {
            lap.pop();
        }
        let lap = Contour {
            points: lap,
            closed: periodic,
        };
        let mut lap = if wall {
            lap
        } else {
            let Some(mut lap) = lap.resample(planner.spacing, super::super::MAX_VERTICES) else {
                continue;
            };
            if periodic {
                smooth_cycle(&mut lap.points);
            } else {
                lap.smooth(1);
            }
            lap
        };
        let Some(&at) = lap.points.first() else {
            continue;
        };
        if periodic {
            lap.points.push(at);
        }
        let Some(first) = lap.points.get(1) else {
            continue;
        };
        if let Some(method) = method {
            let route = match method {
                WallApproach::Tangent => {
                    forward_runup(planner, at, unit(sub(*first, at))).map(|approach| (approach, 0))
                }
                WallApproach::Blend => blend_lap(planner, &lap.points).and_then(|mut blend| {
                    // Use the same taper as the field spiral, then finish
                    // the entire exact lap from where the taper reaches it.
                    let wall_start = blend
                        .iter()
                        .zip(&lap.points)
                        .skip(1)
                        .position(|(a, b)| a == b)?
                        + 1;
                    blend.truncate(wall_start + 1);
                    Some((blend, wall_start))
                }),
            };
            let Some((mut approach, wall_start)) = route else {
                continue;
            };
            let first_wall_chord = approach.len() - 1;
            // The continuation into the wall must pass the normal ceiling.
            // Only the exact offset itself is eligible for finishing.
            let safe_approach = certify_with_join(planner, approach.clone(), false, Join::Continue);
            if let Err(block) = safe_approach {
                failure = block;
                continue;
            }
            approach.extend(lap.points.iter().skip(wall_start + 1).copied());
            approach.extend(lap.points[1..wall_start + 1].iter().copied());
            match certify_with_join(planner, approach, finishing, Join::Continue) {
                Ok(mut trial)
                    if (!finishing || planner.finish_budget(&trial))
                        && trial.finish.iter().all(|stretch| {
                            !trial.chain[..=first_wall_chord.min(trial.chain.len() - 1)]
                                .windows(2)
                                .any(|pair| pair == [stretch.from, stretch.to])
                        }) =>
                {
                    trial.wall_contour_start = Some(first_wall_chord);
                    return Ok(Candidate {
                        trial,
                        endings: None,
                    });
                }
                Ok(trial) => {
                    failure = super::wall::finishing_block(&trial, at);
                }
                Err(block) => {
                    if block.reason == "minimum three-point cutting radius"
                        && distance(block.at, at) > 2.0 * planner.radius
                    {
                        return Err(block);
                    }
                    failure = block;
                }
            }
            continue;
        }
        if !wall && let Some(blend) = blend_lap(planner, &lap.points) {
            match certify_with_join(planner, blend, finishing, Join::Continue) {
                Ok(mut trial) if !finishing || planner.finish_budget(&trial) => {
                    trial.spiral = true;
                    return Ok(Candidate {
                        trial,
                        endings: None,
                    });
                }
                Err(block) => failure = block,
                Ok(_) => {}
            }
        }
        let routes = |heading, side| {
            if planner.pocket_link_clear(at, at) {
                return vec![vec![at]];
            }
            tangent_exit(planner, at, heading)
                .into_iter()
                .chain(roll_off(planner, at, heading, side))
                .collect::<Vec<_>>()
        };
        let starts = routes(unit(sub(at, *first)), -1.0);
        for start in &starts {
            let mut chain = start.iter().rev().copied().collect::<Vec<_>>();
            chain.extend(lap.points.iter().skip(1).copied());
            match certify(planner, chain, finishing) {
                Ok(mut trial) if !finishing || planner.finish_budget(&trial) => {
                    if wall {
                        let first_wall_chord = start.len() - 1;
                        trial.wall_contour_start = Some(first_wall_chord);
                    }
                    return Ok(Candidate {
                        trial,
                        endings: None,
                    });
                }
                Ok(trial) if wall => failure = super::wall::finishing_block(&trial, at),
                Ok(_) => {}
                Err(block) => {
                    failure = block;
                    if matches!(
                        block.reason,
                        "engagement above normal ceiling" | "engagement above finishing ceiling"
                    ) && distance(block.at, at) > planner.radius
                    {
                        return Err(block);
                    }
                    if wall
                        && block.reason == "minimum three-point cutting radius"
                        && distance(block.at, at) > 2.0 * planner.radius
                    {
                        return Err(block);
                    }
                }
            }
        }
    }
    Err(failure)
}

fn smooth_cycle(points: &mut [Point]) {
    // Paired Laplacian steps damp cell-scale oscillation while preserving
    // the curvature of a well resolved loop. Treat the seam as any other
    // station so the lap has the same tangent on both sides of it.
    let n = points.len();
    let mut prior = points.to_vec();
    for _ in 0..4 {
        for weight in [0.5, -0.52] {
            prior.copy_from_slice(points);
            for (i, point) in points.iter_mut().enumerate() {
                let mean = lerp(prior[(i + n - 1) % n], prior[(i + 1) % n], 0.5);
                *point = lerp(prior[i], mean, weight);
            }
        }
    }
}

fn blend_lap(planner: &Planner<'_>, points: &[Point]) -> Option<Vec<Point>> {
    let current = planner.current()?;
    let incoming = pass_heading(planner)?;
    let start = *points.first()?;
    let next = *points.get(1)?;
    let forward = unit(sub(next, start));
    let leftward = left(forward);
    let offset = sub(current, start);
    let shift = dot(offset, leftward);
    if dot(incoming, forward) < 0.985
        || shift <= 0.0
        || shift > planner.step * 1.6
        || dot(offset, forward).abs() > planner.spacing
    {
        return None;
    }
    let along = sub(offset, scale(leftward, shift));
    let length = 2.0 * planner.radius;
    let mut run = 0.0;
    let mut chain = vec![current];
    for ((&a, &b), &c) in points
        .windows(2)
        .map(|w| (&w[0], &w[1]))
        .zip(points.iter().skip(2).chain([&next]))
    {
        run += distance(a, b);
        let t = (run / length).min(1.0);
        let taper = (1.0 - t).powi(2) * (1.0 + 2.0 * t);
        let normal = left(unit(sub(c, a)));
        chain.push(add(b, scale(add(along, scale(normal, shift)), taper)));
    }
    Some(chain)
}

fn pass_heading(planner: &Planner<'_>) -> Option<Point> {
    planner.heading().or_else(|| {
        let last = planner.path.last()?;
        let prior = planner
            .path
            .iter()
            .rev()
            .skip(1)
            .find(|p| distance(p.xy(), last.xy()) > planner.radius * 1e-8)?;
        (last.kind == MoveKind::Link).then(|| unit(sub(last.xy(), prior.xy())))
    })
}

pub(super) fn merge_tip(planner: &mut Planner<'_>, tip: &Candidate) -> Option<Candidate> {
    let start = *tip.trial.chain.first()?;
    let outgoing = unit(sub(*tip.trial.chain.get(1)?, start));
    let mut chain = forward_runup(planner, start, outgoing)?;
    chain.extend(tip.trial.chain.iter().copied().skip(1));
    let trial = certify_with_join(planner, chain, false, Join::Continue).ok()?;
    Some(Candidate {
        trial,
        endings: tip.endings,
    })
}

fn forward_runup(planner: &Planner<'_>, start: Point, outgoing: Point) -> Option<Vec<Point>> {
    let current = planner.current()?;
    let incoming = pass_heading(planner)?;
    let shift = distance(current, start);
    if shift > 2.0 * planner.radius
        || !(planner.pocket_link_clear(current, current)
            || (planner.field.enclosed_at(current)
                && planner
                    .material
                    .clear_capsule(current, current, planner.radius)))
    {
        return None;
    }
    if shift <= planner.radius * 1e-8 {
        return Some(vec![current]);
    }
    let direct = unit(sub(start, current));
    if dot(incoming, direct) <= 0.0 || dot(outgoing, direct) <= 0.0 {
        return None;
    }
    let intervals = (shift / planner.spacing).ceil().max(2.0) as usize;
    let runup = tangent_runup(current, incoming, start, outgoing, intervals);
    let mut route = vec![current];
    for pair in runup.windows(2) {
        let [from, to] = [pair[0], pair[1]];
        let from_clear = planner.pocket_link_clear(from, from);
        let to_clear = planner.pocket_link_clear(to, to);
        match (from_clear, to_clear) {
            (true, false) => {
                let [normal, inflated] = clearance_breaks(planner, to, from);
                append_breaks(planner, &mut route, to, [inflated, normal]);
            }
            (false, true) => {
                append_breaks(planner, &mut route, to, clearance_breaks(planner, from, to));
            }
            _ => {}
        }
        route.push(to);
    }
    Some(route)
}

fn centroid(points: &[Point]) -> Point {
    scale(
        points.iter().copied().fold([0.0; 2], add),
        (points.len().max(1) as f64).recip(),
    )
}
