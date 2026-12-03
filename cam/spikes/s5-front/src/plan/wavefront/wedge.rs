//! Certify the usable prefix of a directed wall run into a dead end.

use crate::section::Point;

use super::super::{
    Block, Planner, Trial,
    geometry::{add, distance, lerp, scale, segment_distance},
    material::Material,
};
use super::{arrival, closed, passes};

pub(super) struct Outcome {
    pub(super) trial: Option<Trial>,
    pub(super) leftover: Option<Leftover>,
}

pub(super) struct Leftover {
    pub(super) location: Point,
    pub(super) area_mm2: f64,
    pub(super) reason: &'static str,
}

/// The caller supplies the wall or front piece in climb order, starting on
/// the cleared side. It owns pass tags and the withdrawal after the last cut.
/// Finishing may spend only the planner's existing finishing allowance.
pub(super) fn certify(planner: &mut Planner<'_>, run: &[Point], finishing: bool) -> Outcome {
    let clearance = passes::travel_radius(planner);
    let Some(&first) = run.first().filter(|_| run.len() >= 2) else {
        return Outcome {
            trial: None,
            leftover: None,
        };
    };
    let pitch = planner.material.pitch;
    let points: Vec<_> = std::iter::once(first)
        .chain(run.windows(2).flat_map(|chord| {
            let [a, b] = [chord[0], chord[1]];
            let count = (distance(a, b) / (2.0 * pitch)).ceil().max(1.0) as usize;
            (1..=count).map(move |i| lerp(a, b, i as f64 / count as f64))
        }))
        .collect();
    let clear = |p| planner.legal(p, p) && planner.material.clear_capsule(p, p, clearance);
    let loaded = |a, b| !planner.material.clear_capsule(a, b, planner.radius);
    let start = points
        .windows(2)
        .rposition(|chord| loaded(chord[0], chord[1]))
        .and_then(|last_loaded| points[..=last_loaded].iter().rposition(|&p| clear(p)));
    let checked = start
        .ok_or(Block {
            at: first,
            reason: "wedge wall run has no cleared start on its climb side",
        })
        .and_then(|i| closed::certify_span(planner, points[i..].to_vec(), finishing, true))
        .and_then(|mut trial| {
            if !planner.finish_budget(&trial) {
                return Err(Block {
                    at: first,
                    reason: "wedge exhausted its finishing length allowance",
                });
            }
            trial.front = true;
            trial.wall_contour_start = Some(0);
            closed::certify_travel(planner, &mut trial, true);
            arrival::check(planner, &trial)?;
            Ok(trial)
        });
    match checked {
        Ok(trial) => {
            let leftover = trial.blocked.map_or_else(
                || {
                    measure(
                        &trial.material,
                        &points,
                        "stock remains beside the certified wedge run",
                    )
                },
                |block| measure(&trial.material, &points, block.reason),
            );
            Outcome {
                trial: Some(trial),
                leftover,
            }
        }
        Err(block) => Outcome {
            trial: None,
            leftover: measure(&planner.material, &points, block.reason),
        },
    }
}

fn measure(material: &Material, points: &[Point], reason: &'static str) -> Option<Leftover> {
    let end = *points.last()?;
    let radius = material.radius;
    let first = points
        .iter()
        .rposition(|&p| distance(p, end) > 2.0 * radius)
        .unwrap_or(0);
    let (count, sum) = material
        .residue_near(end, 3.0 * radius)
        .filter(|&point| {
            points[first..]
                .windows(2)
                .any(|chord| segment_distance(point, chord[0], chord[1]) <= radius)
        })
        .fold((0, [0.0; 2]), |(count, sum), point| {
            (count + 1, add(sum, point))
        });
    (count > 0).then(|| Leftover {
        location: scale(sum, 1.0 / count as f64),
        area_mm2: count as f64 * material.pitch.powi(2),
        reason,
    })
}

/// A terminal run may retreat on its own swath if the inflated capsule
/// still clears live stock. Otherwise its withdrawal is axial at the end.
pub(super) fn withdraw(planner: &mut Planner<'_>, run: &[Point]) {
    let clearance = passes::travel_radius(planner);
    if planner.current() == run.last().copied() {
        for chord in run.windows(2).rev() {
            let [to, from] = [chord[0], chord[1]];
            if !planner.field.clear_link(from, to, clearance)
                || !planner.material.clear_capsule(from, to, clearance)
                || !arrival::clear_link(planner, from, to)
            {
                break;
            }
            planner.emit(to, planner.level.depth, crate::section::MoveKind::Link);
        }
    }
    if let Some(at) = planner.current() {
        planner.emit(at, planner.safe_z, crate::section::MoveKind::Retract);
    }
}
