//! Grow a circular entry's cleared boundary to a size the field can resolve.

use std::f64::consts::TAU;

use crate::section::{PassFamily, PathPoint, Point, segments};

use super::super::{
    Join, Planner,
    geometry::{add, distance, dot, left, scale, segment_distance, sub},
};
use super::{FIELD_PITCH_RADIUS, SHORT_FRONT_DIAMETERS, passes, remaining_after_pass};

// Each admitted coil grows by at least one material pitch. This is the
// number of such advances that can fit inside the resolved footprint.
const ENTRY_COIL_LIMIT: usize = 64;

pub(super) fn grow(planner: &mut Planner<'_>, entry: &[PathPoint]) {
    let Some(centre) = orbit_centre(entry, planner.material.pitch) else {
        return;
    };
    let field_pitch = FIELD_PITCH_RADIUS * planner.radius;
    // The initial cleared feature must span at least four samples. Also
    // leave room for a first field lap as long as the usual tip threshold.
    let resolved_radius =
        (2.0 * field_pitch).max(SHORT_FRONT_DIAMETERS * 2.0 * planner.radius / TAU);
    let wall = segments(&planner.level.section.centre_domain_polylines)
        .map(|(a, b)| segment_distance(centre, a, b))
        .fold(f64::INFINITY, f64::min);
    if !wall.is_finite() {
        return;
    }
    let mut remaining = planner.material.residue_cells().count();
    for _ in 0..ENTRY_COIL_LIMIT {
        let Some(start) = planner.current() else {
            return;
        };
        let radial = sub(start, centre);
        let radius = distance(start, centre);
        if radius <= planner.material.pitch
            || super::closed::entry_resolved(planner, centre, radius, wall, resolved_radius)
        {
            return;
        }
        let outward = scale(radial, radius.recip());
        // Counterclockwise travel leaves the stock outside the orbit on
        // the right. A source descent with a different arrival goes to the field.
        let tangent = left(outward);
        let Some(incoming) = planner.heading() else {
            return;
        };
        if dot(tangent, incoming) < 0.985 {
            return;
        }
        let maximum = wall - radius;
        let minimum = planner.material.pitch;
        // Intersect the moving cutter with the circular edge of its previous
        // sweep. The same angle needs less radial advance on a tight orbit.
        let projected = planner.radius * planner.aim.to_radians().cos();
        let swept = radius + planner.radius;
        let at_aim =
            (swept.powi(2) - planner.radius.powi(2) + projected.powi(2)).sqrt() - projected;
        let mut advance = (at_aim - radius).min(maximum);
        let mut lower = 0.0;
        let mut upper = maximum;
        let mut best = None;
        for _ in 0..3 {
            if advance < minimum {
                break;
            }
            let points = coil(
                centre,
                start,
                outward,
                tangent,
                radius,
                advance,
                planner.spacing,
            );
            let result = passes::certify_with_join(planner, points, false, Join::Continue);
            match result {
                Ok(trial) if remaining_after_pass(remaining, &trial.material).is_some() => {
                    let measured = trial.peak;
                    let error = (measured - planner.aim).abs();
                    if best.as_ref().is_none_or(|(prior, _)| error < *prior) {
                        best = Some((error, trial));
                    }
                    if error <= planner.aim * 0.04 {
                        break;
                    }
                    let radial_load = |angle: f64| 1.0 - angle.to_radians().cos();
                    let prediction = advance * radial_load(planner.aim) / radial_load(measured);
                    if measured < planner.aim {
                        lower = advance;
                        advance = prediction.min((lower + upper) * 0.5);
                    } else {
                        upper = advance;
                        advance = prediction.max((lower + upper) * 0.5);
                    }
                }
                result => {
                    let reason = result.err().map_or(
                        "wavefront entry coil removes less than the minimum live stock area",
                        |block| block.reason,
                    );
                    if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                        eprintln!("wavefront entry coil advance={advance:.6}: {reason}");
                    }
                    upper = advance;
                    advance = (lower + upper) * 0.5;
                }
            }
        }
        let Some((_, mut trial)) = best else {
            return;
        };
        let prior = super::closed::prior_bodies(planner, PassFamily::Spiral);
        if trial.chain.windows(2).any(|chord| super::crossings::crosses_prior(planner, &prior, chord)) {
            return;
        }
        if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
            eprintln!(
                "wavefront entry coil radius={radius:.6} -> {:.6} peak={:.3} length={:.3}",
                trial.chain.last().map_or(radius, |&p| distance(p, centre)),
                trial.peak,
                trial.length
            );
        }
        trial.spiral = true;
        passes::certify_travel(planner, &mut trial);
        if trial.clear_chords.contains(&true)
            && let Err(block) = super::arrival::check(planner, &mut trial)
        {
            planner.stops.push(block);
            return;
        }
        let Some(after) = remaining_after_pass(remaining, &trial.material) else {
            return;
        };
        planner.commit_as(trial, PassFamily::Spiral);
        remaining = after;
    }
}

pub(super) fn coil(
    centre: Point,
    start: Point,
    outward: Point,
    tangent: Point,
    radius: f64,
    advance: f64,
    spacing: f64,
) -> Vec<Point> {
    // Bound the angular spacing as well as chord length so a tight orbit
    // retains the tangency required at the next coil.
    let chord = (0.65 * spacing).min(0.15 * radius);
    let samples = (TAU * (radius + advance) / chord).ceil() as usize;
    std::iter::once(start)
        .chain((1..=samples).map(|i| {
            let phase = i as f64 / samples as f64;
            let (sin, cos) = (TAU * phase).sin_cos();
            let direction = add(scale(outward, cos), scale(tangent, sin));
            let rise = phase * phase * (3.0 - 2.0 * phase);
            add(centre, scale(direction, radius + advance * rise))
        }))
        .collect()
}

pub(super) fn orbit_centre(entry: &[PathPoint], pitch: f64) -> Option<Point> {
    // Least-squares circle in centred coordinates. Chronological entry order
    // supplies only the incoming tangent, and does not choose a fitted station.
    let count = entry.len() as f64;
    let mean = scale(
        entry.iter().fold([0.0; 2], |sum, p| add(sum, p.xy())),
        count.recip(),
    );
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    let mut rhs = [0.0; 2];
    for p in entry {
        let q = sub(p.xy(), mean);
        xx += q[0] * q[0];
        xy += q[0] * q[1];
        yy += q[1] * q[1];
        rhs = add(rhs, scale(q, 0.5 * dot(q, q)));
    }
    let determinant = xx * yy - xy * xy;
    if determinant <= (xx + yy).powi(2) * 1e-8 {
        return None;
    }
    let offset = [
        (yy * rhs[0] - xy * rhs[1]) / determinant,
        (xx * rhs[1] - xy * rhs[0]) / determinant,
    ];
    let centre = add(mean, offset);
    let radius = distance(centre, entry.last()?.xy());
    entry
        .iter()
        .all(|p| (distance(centre, p.xy()) - radius).abs() <= pitch)
        .then_some(centre)
}
