//! Reconcile tool-centre wall dumps with the exact protected-stock guard.

use clipper2_rust::{EndType, FillRule, JoinType, PathsD, PointD, difference_d, inflate_paths_d};

use crate::section::{Point, Polylines, Section, segments};

use super::super::{
    Finish, Planner, Trial,
    contour::Contour,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
};
use super::{contour_edges, frame::Frame, passes};

pub(super) fn dump_tolerance(radius: f64) -> f64 {
    radius * 2e-4
}

pub(super) fn reconcile_domain(section: &mut Section, radius: f64) {
    if section.wall_offset_polylines.is_empty()
        || section
            .centre_domain_polylines
            .iter()
            .any(|ring| ring.len() < 3)
    {
        return;
    }
    let domain = &section.centre_domain_polylines;
    let paths = |rings: &Polylines| -> PathsD {
        rings
            .iter()
            .map(|ring| ring.iter().map(|&[x, y]| PointD::new(x, y)).collect())
            .collect()
    };
    let tolerance = dump_tolerance(radius);
    // Use the same safe side of the tolerance band for every wall dump.
    // The round-join sagitta is smaller than the nominal clearance margin.
    let padded = inflate_paths_d(
        &paths(&section.protected_polylines),
        radius + tolerance,
        JoinType::Round,
        EndType::Polygon,
        2.0,
        8,
        tolerance / 16.0,
    );
    let clipped: Polylines = difference_d(&paths(domain), &padded, FillRule::NonZero, 8)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
        .collect();
    let near = |rings: &Polylines, p: Point, within: f64| {
        segments(rings).any(|(a, b)| segment_distance(p, a, b) <= within)
    };
    let local = |source: &Polylines, target: &Polylines| {
        segments(source).all(|(a, b)| {
            [a, lerp(a, b, 0.5), b].into_iter().all(|p| {
                near(target, p, radius * 1e-8)
                    || (near(target, p, 2.0 * tolerance)
                        && near(&section.wall_offset_polylines, p, 2.0 * tolerance))
            })
        })
    };
    // Only repair a boundary that matches the dumped wall. In particular a
    // collapsed corridor or a missing offset does not become a valid wall.
    if !clipped.is_empty() && local(domain, &clipped) && local(&clipped, domain) {
        section.centre_domain_polylines = clipped;
    }
}

pub(super) fn certified_offset(planner: &Planner<'_>, contour: Contour) -> Option<Contour> {
    let legal = |c: &Contour| contour_edges(c).all(|(a, b)| planner.legal(a, b));
    if legal(&contour) {
        return Some(contour);
    }
    let tolerance = dump_tolerance(planner.radius);
    if !contour_edges(&contour).all(|(a, b)| {
        planner.field.legal(a, b)
            && planner
                .field
                .clears_protected(a, b, planner.radius - tolerance)
    }) {
        return None;
    }

    // The dump can undershoot the cutter radius. Parallel-shift the wall
    // by at most the dump tolerance in the normal direction, keeping the
    // existing chord certificate and independent replay at full radius.
    let points = &contour.points;
    let n = points.len();
    let mut normals = Vec::with_capacity(n);
    for (i, &p) in points.iter().enumerate() {
        let before = (contour.closed || i > 0).then(|| left(unit(sub(p, points[(i + n - 1) % n]))));
        let after = (contour.closed || i + 1 < n).then(|| left(unit(sub(points[(i + 1) % n], p))));
        let normal = match (before, after) {
            (Some(a), Some(b)) => {
                let sum = add(a, b);
                let projection = dot(sum, a);
                if projection <= 1e-8 {
                    return None;
                }
                scale(sum, 1.0 / projection)
            }
            (Some(normal), None) | (None, Some(normal)) => normal,
            (None, None) => return None,
        };
        normals.push(normal);
    }
    [tolerance, -tolerance].into_iter().find_map(|shift| {
        let corrected = Contour {
            points: points
                .iter()
                .zip(&normals)
                .map(|(&p, &normal)| add(p, scale(normal, shift)))
                .collect(),
            closed: contour.closed,
        };
        legal(&corrected).then_some(corrected)
    })
}

pub(super) fn covers(planner: &Planner<'_>, wall: &Contour, active: &[Point]) -> bool {
    // Screen a proposed wall substitution using just the wall sweep. Lead
    // geometry cannot rescue a tip that the exact wall itself cannot reach.
    let mut material = planner.material.clone();
    for (a, b) in contour_edges(wall) {
        let samples = (distance(a, b) / material.pitch).ceil().max(1.0) as usize;
        for i in 0..=samples {
            material.stamp(lerp(a, b, i as f64 / samples as f64));
        }
    }
    active
        .iter()
        .all(|&p| material.clear_capsule(p, p, planner.radius))
}

pub(super) fn coalesce_trial(
    planner: &mut Planner<'_>,
    trial: &mut Trial,
    finishing: bool,
    frame: Frame,
) {
    // Polygon clipping can introduce tiny edges where nearly coincident
    // boundaries intersect. Coalesce only inside the selected wall run,
    // keeping the approach, departure and live-stock result of the trial.
    let Some(start) = trial.wall_contour_start else {
        return;
    };
    let tolerance = dump_tolerance(planner.radius) / 8.0;
    let mut chain = trial.chain.clone();
    loop {
        let remove = (start + 1..chain.len().saturating_sub(1))
            .filter_map(|i| {
                let [a, b, c] = [chain[i - 1], chain[i], chain[i + 1]];
                (distance(a, b).min(distance(b, c)) < tolerance && planner.legal(a, c))
                    .then(|| (segment_distance(b, a, c), frame.key(b), i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let Some((_, _, index)) = remove else {
            break;
        };
        chain.remove(index);
    }
    if chain.len() == trial.chain.len() {
        return;
    }
    if let Ok(mut corrected) = passes::certify_with_join(planner, chain, finishing, trial.join)
        && corrected
            .material
            .residue_cells()
            .eq(trial.material.residue_cells())
    {
        corrected.wall_contour_start = Some(start);
        record_finishing_runs(&mut corrected, planner.spacing);
        if planner.finish_budget(&corrected) {
            *trial = corrected;
        }
    }
}

pub(super) fn subdivide(wall: &mut Contour, spacing: f64) {
    // The dump can encode a whole face as one chord. Subdivide along
    // that exact chord so the stock replay can separate loaded and
    // cleared stretches without rounding the corners of the offset.
    let points = contour_edges(wall).flat_map(|(a, b)| {
        let count = (distance(a, b) / (2.0 * spacing)).ceil().max(1.0) as usize;
        (0..count).map(move |i| lerp(a, b, i as f64 / count as f64))
    });
    wall.points = points
        .chain(wall.points.last().copied().filter(|_| !wall.closed))
        .collect();
}

pub(super) fn loaded_spans(
    planner: &Planner<'_>,
    wall: Contour,
    adjacent: impl Fn(Point, Point) -> bool,
) -> Vec<Contour> {
    let edges: Vec<_> = contour_edges(&wall).collect();
    let clear: Vec<_> = edges
        .iter()
        .map(|&(a, b)| {
            !adjacent(a, b)
                || planner
                    .material
                    .clear_capsule(a, b, passes::travel_radius(planner))
        })
        .collect();
    let first_clear = clear.iter().position(|&gap| gap);
    if first_clear.is_none() {
        return vec![wall];
    }
    // Starting in a cleared chord linearizes the closed contour without
    // choosing a seam in any of its loaded spans.
    let start = if wall.closed {
        first_clear.unwrap_or(0)
    } else {
        0
    };
    let mut spans = Vec::new();
    let mut chain = Vec::new();
    for (&(a, b), &gap) in edges
        .iter()
        .zip(&clear)
        .cycle()
        .skip(start)
        .take(edges.len())
    {
        if gap {
            if !chain.is_empty() {
                spans.push(Contour {
                    points: std::mem::take(&mut chain),
                    closed: false,
                });
            }
        } else {
            if chain.is_empty() {
                chain.push(a);
            }
            chain.push(b);
        }
    }
    if !chain.is_empty() {
        spans.push(Contour {
            points: chain,
            closed: false,
        });
    }
    spans
}

pub(super) fn record_finishing_runs(trial: &mut Trial, spacing: f64) {
    let Some(wall_start) = trial.wall_contour_start else {
        return;
    };
    if trial.finish.len() < 2 {
        return;
    }
    let stations: Vec<_> = trial
        .chain
        .windows(2)
        .enumerate()
        .skip(wall_start)
        .filter_map(|(i, chord)| {
            trial
                .finish
                .iter()
                .any(|stretch| chord == [stretch.from, stretch.to])
                .then_some(i)
        })
        .collect();
    for pair in stations.windows(2) {
        let gap = pair[0] + 1..pair[1];
        if gap.is_empty() || trial.clear_chords[gap.clone()].iter().any(|&clear| clear) {
            continue;
        }
        let chords = trial.chain[gap.start..=gap.end].windows(2);
        let length: f64 = chords
            .clone()
            .map(|chord| distance(chord[0], chord[1]))
            .sum();
        // A wall can have several short dump chords per contour station.
        // Keep a measured finishing run contiguous across one station so
        // the allowance covers sub-station variation in the stock samples.
        if length <= spacing {
            trial.finish.extend(chords.map(|chord| Finish {
                from: chord[0],
                to: chord[1],
                length_mm: distance(chord[0], chord[1]),
            }));
        }
    }
}
