//! Tangent approaches and departures for split front windows.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use crate::section::Point;

use super::super::{
    Block, EPS, Join, Planner, Shape, Trial,
    geometry::{distance, sub, unit},
    material::Material,
    motion::roll,
};
use super::{
    arrival, closed,
    inventory::mark,
    passes::{self, Candidate, Ending},
};

// Radius in tool radii and spacing in body station spacings. Keep the
// requested roll first. Finer stations and nearby radii only retry failures.
const ARCS: [(f64, f64); 3] = [(0.5, 0.5), (0.375, 0.5), (0.625, 0.5)];

pub(super) fn begin(
    planner: &mut Planner<'_>,
    a: Point,
    b: Point,
) -> Result<(Trial, Ending), Block> {
    mark("split.roll_in");
    let mut failure = Block {
        at: a,
        reason: "split run has no cleared tangent roll-in",
    };
    let Some(current) = planner
        .path
        .last()
        .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS)
        .map(|p| p.xy())
    else {
        mark("split.roll_in_off_floor");
        return Err(failure);
    };
    if distance(a, b) < EPS {
        return Err(failure);
    }
    let current_clear =
        arrival::has_schedule(planner) || planner.pocket_link_clear(current, current);
    let tangent = unit(sub(b, a));
    for (variant, config) in ARCS.into_iter().enumerate() {
        let arc = match cleared_arc(planner, &planner.material, a, tangent, true, config) {
            Ok(arc) => arc,
            Err(stop) => {
                failure = stop.block(a, true);
                continue;
            }
        };
        let nearest = arc.ends.iter().copied().min_by(|&a, &b| {
            distance(current, arc.points[a]).total_cmp(&distance(current, arc.points[b]))
        });
        for end in nearest.into_iter().chain(
            arc.ends
                .first()
                .copied()
                .filter(|end| Some(*end) != nearest),
        ) {
            if !current_clear && arc.points[end] != current {
                mark("split.roll_in_current_not_clear");
                continue;
            }
            let route = arc.points[..=end].iter().copied().rev().collect::<Vec<_>>();
            let mut trial = empty_trial(planner, route[0]);
            if let Err(block) = append_arc(planner, &mut trial, &route) {
                mark_chord_refusal(block.reason, true);
                failure = block;
                // A farther point on this arc can change the path before
                // the first failing chord. All candidates are certified.
                continue;
            }
            if let Err(block) = certify_join(planner, &mut trial, true) {
                failure = block;
                continue;
            }
            trial.wall_front_lead = Some(trial.chain.len() - 1);
            if variant > 0 {
                mark("split.roll_in_alternate_arc");
            }
            if end != arc.ends[0] {
                mark("split.roll_in_alternate_anchor");
            }
            mark("split.roll_in_accepted");
            return Ok((trial, Ending::RollOff));
        }
    }
    Err(failure)
}

fn empty_trial(planner: &Planner<'_>, start: Point) -> Trial {
    // A roll may be wholly clear. The sustained-load minimum applies to
    // the completed run, after its body has been certified.
    Trial {
        chain: vec![start],
        lead: Vec::new(),
        return_link: Vec::new(),
        chord_bounds: Vec::new(),
        clear_chords: Vec::new(),
        join: Join::Lift(None),
        material: planner.material.clone(),
        engaged: 0.0,
        loaded: 0.0,
        work: 0.0,
        length: 0.0,
        finish: Vec::new(),
        blocked: None,
        corner: None,
        spiral: false,
        wall_contour_start: None,
        shape: Shape::Front,
        peak: 0.0,
        front: true,
        wall_front_lead: None,
    }
}

/// Certify and stamp a normal-engagement roll-out. Leave the body trial
/// alone when each candidate fails so callers can try a shorter prefix.
pub(super) fn departure(planner: &Planner<'_>, trial: &mut Trial) -> Result<(), Block> {
    mark("split.roll_out");
    let Some((at, tangent)) = departure_axis(trial) else {
        return Err(Block {
            at: trial.chain.first().copied().unwrap_or(planner.field.origin),
            reason: "split run has no departure tangent",
        });
    };
    let mut failure = Block {
        at,
        reason: "split run has no certified tangent roll-out",
    };
    for (variant, config) in ARCS.into_iter().enumerate() {
        let arc = match cleared_arc(planner, &trial.material, at, tangent, false, config) {
            Ok(arc) => arc,
            Err(stop) => {
                failure = stop.block(at, false);
                continue;
            }
        };
        let mut outgoing = trial.clone();
        if let Some(chord) = arc.points[..=arc.ends[0]]
            .windows(2)
            .find(|chord| super::crossings::crosses_prior(planner, &planner.cut_chords, chord))
        {
            mark("split.roll_out_prior_crossing");
            failure = Block {
                at: chord[1],
                reason: "split roll-out crosses a prior pass in the independent section chart",
            };
            continue;
        }
        // Every farther exit on this arc would repeat the same chords.
        if let Err(block) = append_arc(planner, &mut outgoing, &arc.points[..=arc.ends[0]]) {
            mark_chord_refusal(block.reason, false);
            failure = block;
            continue;
        }
        if !outgoing.finish.is_empty() && !planner.finish_budget(&outgoing) {
            mark("split.roll_out_allowance_refused");
            return Err(Block {
                at,
                reason: "split run exhausted its finishing length allowance",
            });
        }
        if variant > 0 {
            mark("split.roll_out_alternate_arc");
        }
        *trial = outgoing;
        mark("split.roll_out_arc_accepted");
        return Ok(());
    }
    Err(failure)
}

/// Recheck all emitted chords and the stay-down join after `departure`.
pub(super) fn finish(
    planner: &mut Planner<'_>,
    mut trial: Trial,
    start: Ending,
) -> Result<Candidate, Block> {
    // The lead length is local to the splitter. Wall-front tagging would
    // enable the wall air-span rule to choose a lift inside this run.
    trial.wall_front_lead = None;
    certify_join(planner, &mut trial, false)?;
    if planner
        .contour_air(&trial)
        .iter()
        .any(|&(_, _, down)| !down)
    {
        mark("split.roll_out_internal_lift_refused");
        return Err(Block {
            at: trial.chain[0],
            reason: "split run would lift across an internal clear span",
        });
    }
    mark("split.roll_out_accepted");
    Ok(Candidate {
        trial,
        endings: Some([start, Ending::RollOff]),
    })
}

fn certify_join(planner: &mut Planner<'_>, trial: &mut Trial, entering: bool) -> Result<(), Block> {
    let first = trial.chain[0];
    let current = planner
        .path
        .last()
        .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS);
    let refused = if entering {
        "split.roll_in_route_refused"
    } else {
        "split.roll_out_route_refused"
    };
    let unavailable = Block {
        at: first,
        reason: "split run has no certified stay-down route to the roll-in",
    };
    let Some(current) = current else {
        mark(refused);
        return Err(unavailable);
    };
    if current.xy() == first {
        trial.join = Join::Continue;
    } else if matches!(trial.join, Join::Lift(_)) && planner.pocket_link_clear(current.xy(), first)
    {
        trial.join = Join::Down;
    }
    if !arrival::has_schedule(planner) {
        planner.prefer_stay_down(trial, first);
    }
    let planned_stay_down = !matches!(trial.join, Join::Lift(_));
    closed::certify_travel(planner, trial, true);
    let downgraded = planned_stay_down && matches!(trial.join, Join::Lift(_));
    if downgraded {
        mark(if entering {
            "split.roll_in_section_route_refused"
        } else {
            "split.roll_out_section_route_refused"
        });
    }
    if let Err(block) = arrival::check(planner, trial) {
        mark(match (entering, block.reason) {
            (true, "pass exceeds climb or engagement in the posted section chart") => {
                "split.roll_in_posted_chord_refused"
            }
            (false, "pass exceeds climb or engagement in the posted section chart") => {
                "split.roll_out_posted_chord_refused"
            }
            _ => refused,
        });
        return Err(block);
    }
    if matches!(trial.join, Join::Lift(_)) {
        mark(refused);
        return Err(unavailable);
    }
    if downgraded {
        mark(if entering {
            "split.roll_in_schedule_route_restored"
        } else {
            "split.roll_out_schedule_route_restored"
        });
    }
    Ok(())
}

/// Check for a geometric exit before replaying a shortened body.
pub(super) fn has_clear_departure(planner: &Planner<'_>, trial: &Trial) -> bool {
    departure_axis(trial).is_some_and(|(at, tangent)| {
        ARCS.into_iter()
            .any(|config| cleared_arc(planner, &trial.material, at, tangent, false, config).is_ok())
    })
}

fn departure_axis(trial: &Trial) -> Option<(Point, Point)> {
    let [.., previous, at] = trial.chain.as_slice() else {
        return None;
    };
    Some((*at, unit(sub(*at, *previous))))
}

fn append_arc(planner: &Planner<'_>, trial: &mut Trial, route: &[Point]) -> Result<(), Block> {
    for &at in &route[1..] {
        planner
            .advance(trial, at, None, false)
            .map_err(|reason| Block { at, reason })?;
    }
    Ok(())
}

fn mark_chord_refusal(reason: &'static str, entering: bool) {
    mark(if entering {
        "split.roll_in_chord_refused"
    } else {
        "split.roll_out_chord_refused"
    });
    mark(match (entering, reason) {
        (true, "material intercepted on the left") => "split.roll_in_chord_climb_refused",
        (false, "material intercepted on the left") => "split.roll_out_chord_climb_refused",
        (true, "engagement above normal ceiling") => "split.roll_in_chord_load_refused",
        (false, "engagement above normal ceiling") => "split.roll_out_chord_load_refused",
        (true, "candidate crosses a committed cut outside a swept-clear link") => {
            "split.roll_in_chord_crossing_refused"
        }
        (false, "candidate crosses a committed cut outside a swept-clear link") => {
            "split.roll_out_chord_crossing_refused"
        }
        (true, _) => "split.roll_in_chord_geometry_refused",
        (false, _) => "split.roll_out_chord_geometry_refused",
    });
}

enum ArcStop {
    Geometry,
    Margin,
    Stock,
}

impl ArcStop {
    fn block(self, at: Point, entering: bool) -> Block {
        let (counter, reason) = match (entering, self) {
            (true, Self::Geometry) => (
                "split.roll_in_geometry_refused",
                "split roll-in reaches the interior chord limit before cleared stock",
            ),
            (true, Self::Margin) => (
                "split.roll_in_margin_refused",
                "split roll-in has no endpoint clear at the travel margin",
            ),
            (true, Self::Stock) => (
                "split.roll_in_stock_refused",
                "split roll-in has no endpoint in cleared stock",
            ),
            (false, Self::Geometry) => (
                "split.roll_out_geometry_refused",
                "split roll-out reaches the interior chord limit before cleared stock",
            ),
            (false, Self::Margin) => (
                "split.roll_out_margin_refused",
                "split roll-out has no endpoint clear at the travel margin",
            ),
            (false, Self::Stock) => (
                "split.roll_out_stock_refused",
                "split roll-out has no endpoint in cleared stock",
            ),
        };
        mark(counter);
        Block { at, reason }
    }
}

struct ClearedArc {
    points: Vec<Point>,
    ends: Vec<usize>,
}

fn cleared_arc(
    planner: &Planner<'_>,
    material: &Material,
    at: Point,
    tangent: Point,
    entering: bool,
    (radius, spacing): (f64, f64),
) -> Result<ClearedArc, ArcStop> {
    let radius = planner.radius * radius;
    let spacing = (planner.spacing * spacing).min(radius * FRAC_PI_2 * 0.5);
    // At 135° the roll has turned back toward its seam.
    let turn = FRAC_PI_2 + FRAC_PI_4;
    let angle = if entering { -turn } else { turn };
    let mut points = roll(at, tangent, radius, angle, spacing);
    if entering {
        points.reverse();
    }
    let clearance = passes::travel_radius(planner);
    let mut ends = Vec::new();
    for i in 1..points.len() {
        if !closed::interior_legal(planner, points[i - 1], points[i]) {
            if ends.is_empty() {
                return Err(ArcStop::Geometry);
            }
            break;
        }
        // Two chords preserve the fillet in the emitted path.
        if i >= 2 && material.clear_capsule(points[i], points[i], clearance) {
            ends.push(i);
            if !entering {
                break;
            }
        }
    }
    if !ends.is_empty() {
        return Ok(ClearedArc { points, ends });
    }
    Err(
        if points
            .iter()
            .skip(2)
            .any(|&p| material.clear_capsule(p, p, planner.radius))
        {
            ArcStop::Margin
        } else {
            ArcStop::Stock
        },
    )
}
