// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar/envelope.rs, commit d05c0df.
// See LICENSE.camlib.md in the plane2d directory.

//! Conservative simplification before erosion: hulls of almost-convex linear
//! holes, then local removal of tiny convex corners of the region on every
//! straight-line loop. Both only shrink machining space (protected material
//! grows), never the reverse. Retained vertices are exact input vertices; each
//! replaced chain has a reported Hausdorff bound. This is not input repair.
use super::{
    Boundary, Component,
    constructed::{RingLinks, orient, position},
    contour::line_closest,
};

fn turn(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    orient(position(a), position(b), position(c))
}

fn envelope(boundary: &Boundary, budget: f64) -> Option<(Boundary, f64)> {
    let v = &boundary.vertices;
    if v.len() < 4 || v.iter().any(|p| p[2] != 0.) {
        return None;
    }
    let mut sorted: Vec<_> = (0..v.len()).collect();
    sorted.sort_unstable_by(|&i, &j| {
        v[i][0]
            .total_cmp(&v[j][0])
            .then(v[i][1].total_cmp(&v[j][1]))
    });
    let mut hull = Vec::new();
    for &i in &sorted {
        while hull.len() >= 2 && turn(v[hull[hull.len() - 2]], v[hull[hull.len() - 1]], v[i]) <= 0.
        {
            hull.pop();
        }
        hull.push(i);
    }
    let lower = hull.len();
    for &i in sorted.iter().rev().skip(1) {
        while hull.len() > lower
            && turn(v[hull[hull.len() - 2]], v[hull[hull.len() - 1]], v[i]) <= 0.
        {
            hull.pop();
        }
        hull.push(i);
    }
    hull.pop();
    if hull.len() < 3 || hull.len() == v.len() {
        return None;
    }
    // Hull vertices must occur in the same circular order as the authored loop.
    // Both orientations are supported; sorting indices retains the input one.
    let mut order = hull.clone();
    order.sort_unstable();
    let start = hull.iter().position(|&i| i == order[0])?;
    let forward = (0..hull.len()).all(|i| hull[(start + i) % hull.len()] == order[i]);
    let reverse = (0..hull.len()).all(|i| hull[(start + hull.len() - i) % hull.len()] == order[i]);
    if !forward && !reverse {
        return None;
    }
    let mut error = 0f64;
    let scale = v
        .iter()
        .flat_map(|p| &p[..2])
        .map(|x| x.abs())
        .fold(1., f64::max);
    let guard = 512. * f64::EPSILON * scale;
    for k in 0..order.len() {
        let (i, j) = (order[k], order[(k + 1) % order.len()]);
        if (i + 1) % v.len() == j {
            continue;
        }
        let a = position(v[i]);
        let b = position(v[j]);
        let mut q = (i + 1) % v.len();
        while q != j {
            // Distance to a convex segment is convex along each original line.
            // Endpoints therefore enclose every line, not only samples. The
            // connected chain joins A to B: its projection covers AB, giving
            // the reverse distance bound too.
            let point = position(v[q]);
            error = error.max(point.distance(line_closest(point, a, b)) + guard);
            if error > budget {
                return None;
            }
            q = (q + 1) % v.len();
        }
    }
    Some((
        Boundary {
            vertices: order.into_iter().map(|i| v[i]).collect(),
        },
        error,
    ))
}

/// Largest boundary displacement allowed when conservatively simplifying a
/// region before erosion (mm). Covers the sub-micron zigzag of sliced
/// triangle meshes, on which the offset kernel otherwise mis-joins slices;
/// well inside the 0.01 mm boundary budgets. Removal only ever shrinks the
/// machinable region, the bound actually used is added to the boundary error,
/// and every planned path is still checked against the ORIGINAL boundary.
const EROSION_SIMPLIFY_BUDGET_MM: f64 = 0.002;

/// Local conservative simplification of a straight-line chain of a loop whose
/// region interior is on the LEFT (outer CCW, holes CW). A vertex is removed
/// only when it is a strictly convex corner of the region (removal shrinks the
/// region) and every original vertex replaced by the new chord lies within
/// `budget` of it. Distance to a segment is convex along each original line,
/// so original vertices bound the whole replaced chain (and, the chain being
/// connected from chord end to chord end, the reverse direction too): the
/// returned value is a Hausdorff bound. Arc segments are never touched.
fn shrink_simplify(boundary: &Boundary, budget: f64) -> Option<(Boundary, f64)> {
    let v = &boundary.vertices;
    let n = v.len();
    if n < 4 {
        return None;
    }
    let scale = v
        .iter()
        .flat_map(|p| &p[..2])
        .map(|x| x.abs())
        .fold(1., f64::max);
    let guard = 512. * f64::EPSILON * scale;
    let mut keep = RingLinks::new(n);
    let mut error = 0f64;
    loop {
        let mut changed = false;
        let mut i = keep.first();
        while keep.len() > 3 {
            let (ia, ib, ic) = (keep.prev(i), i, keep.next(i));
            let last = ic == keep.first();
            if turn(v[ia], v[ib], v[ic]) > 0. {
                let (a, c) = (position(v[ia]), position(v[ic]));
                let mut bound = 0f64;
                let mut lines = v[ia][2] == 0.;
                let mut q = (ia + 1) % n;
                while lines && bound <= budget && q != ic {
                    lines = v[q][2] == 0.;
                    let point = position(v[q]);
                    bound = bound.max(point.distance(line_closest(point, a, c)) + guard);
                    q = (q + 1) % n;
                }
                if lines && bound <= budget {
                    error = error.max(bound);
                    keep.remove(i);
                    changed = true;
                }
            }
            if last {
                break;
            }
            i = ic;
        }
        if !changed {
            break;
        }
    }
    (keep.len() < n).then(|| {
        (
            Boundary {
                vertices: keep.slots().map(|i| v[i]).collect(),
            },
            error,
        )
    })
}

/// Hull expansion and local shrinkage both reduce the original filled
/// region. Their displacements add where both steps touch the same loop.
/// Validate the simplified topology before passing it to the offset kernel.
pub(super) fn erosion_envelope(
    components: &[Component],
    tolerance: f64,
) -> Option<(Vec<Component>, f64)> {
    let mut simplified = components.to_vec();
    let mut hull_error = 0f64;
    for component in &mut simplified {
        for hole in &mut component.holes {
            if let Some((new, bound)) = envelope(hole, tolerance / 8.) {
                hull_error = hull_error.max(bound);
                *hole = new;
            }
        }
    }

    let local_budget = EROSION_SIMPLIFY_BUDGET_MM.min(tolerance - hull_error);
    let mut local_error = 0f64;
    for component in &mut simplified {
        for boundary in std::iter::once(&mut component.outer).chain(&mut component.holes) {
            if let Some((new, bound)) = shrink_simplify(boundary, local_budget) {
                local_error = local_error.max(bound);
                *boundary = new;
            }
        }
    }
    (simplified != components).then_some((simplified, hull_error + local_error))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn boundary(shift: f64, depth: f64) -> Boundary {
        Boundary {
            vertices: [
                [0., 0., 0.],
                [5., depth, 0.],
                [10., 0., 0.],
                [10., 10., 0.],
                [0., 10., 0.],
            ]
            .map(|p| [p[0] + shift, p[1] + shift, p[2]])
            .to_vec(),
        }
    }
    #[test]
    fn shrink_keeps_original_point_order_and_displacement_bits() {
        fn original(boundary: &Boundary, budget: f64) -> Option<(Boundary, f64)> {
            let v = &boundary.vertices;
            let n = v.len();
            let guard = 512.
                * f64::EPSILON
                * v.iter()
                    .flat_map(|p| &p[..2])
                    .map(|x| x.abs())
                    .fold(1., f64::max);
            let mut keep: Vec<_> = (0..n).collect();
            let mut error = 0f64;
            loop {
                let mut changed = false;
                let mut i = 0;
                while i < keep.len() && keep.len() > 3 {
                    let m = keep.len();
                    let (a, b, c) = (keep[(i + m - 1) % m], keep[i], keep[(i + 1) % m]);
                    if turn(v[a], v[b], v[c]) > 0. {
                        let (start, end) = (position(v[a]), position(v[c]));
                        let mut bound = 0f64;
                        let mut lines = v[a][2] == 0.;
                        let mut q = (a + 1) % n;
                        while lines && q != c {
                            lines = v[q][2] == 0.;
                            let point = position(v[q]);
                            bound =
                                bound.max(point.distance(line_closest(point, start, end)) + guard);
                            q = (q + 1) % n;
                        }
                        if lines && bound <= budget {
                            error = error.max(bound);
                            keep.remove(i);
                            changed = true;
                            continue;
                        }
                    }
                    i += 1;
                }
                if !changed {
                    break;
                }
            }
            (keep.len() < n).then(|| {
                (
                    Boundary {
                        vertices: keep.into_iter().map(|i| v[i]).collect(),
                    },
                    error,
                )
            })
        }

        for n in [20, 40, 193] {
            for shift in [0.0, 1e5] {
                let mut boundary = Boundary {
                    vertices: (0..n)
                        .map(|i| {
                            let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
                            let radius = 10.0 + f64::from(i % 2) * 1e-6;
                            [
                                shift + radius * angle.cos(),
                                shift + radius * angle.sin(),
                                0.,
                            ]
                        })
                        .collect(),
                };
                for arc in [false, true] {
                    if arc {
                        boundary.vertices[n as usize / 2][2] = 0.1;
                    }
                    for budget in [1e-5, 0.001, 0.05, 1.0] {
                        let actual = shrink_simplify(&boundary, budget)
                            .map(|(vertices, error)| (vertices, error.to_bits()));
                        let expected = original(&boundary, budget)
                            .map(|(vertices, error)| (vertices, error.to_bits()));
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn envelope_is_bounded_and_preserves_retained_vertices_in_both_orientations() {
        for shift in [0., 100_000.] {
            for reverse in [false, true] {
                let mut b = boundary(shift, 1e-7);
                if reverse {
                    b.vertices.reverse();
                }
                let (h, e) = envelope(&b, 1e-6).unwrap();
                assert_eq!(h.vertices.len(), 4);
                assert!(
                    e >= (b.vertices[if reverse { 3 } else { 1 }][1] - shift).abs() && e <= 1e-6
                );
                assert!(h.vertices.iter().all(|p| b.vertices.contains(p)));
            }
        }
        assert!(envelope(&boundary(0., 1.), 1e-6).is_none());
        let mut arc = boundary(0., 1e-7);
        arc.vertices[0][2] = 0.1;
        assert!(envelope(&arc, 1e-6).is_none());
    }
}
