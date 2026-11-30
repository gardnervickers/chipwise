// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar/constructed/curved.rs, commit d05c0df.
// See LICENSE.camlib.md in the plane2d directory.

//! Generated short arc/line chains only. Replace short minor AB + straight BC
//! or straight AB + short minor BC by AC; both retained endpoints stay fixed.
//! The old minor arc is at most its sagitta from its chord; AB+BC is
//! bidirectionally within the short edge length of AC. Empty convex enclosures
//! of the cap and triangle ABC protect
//! the embedding. Other curved edges are enclosed, never treated as chords.
use super::{
    Component, Point2, Result, RingLinks, apply_links, component_links, intersects, orient,
    position,
};
use crate::Aabb2;
use std::collections::BTreeSet;

fn polygon_contains(p: Point2, polygon: &[Point2]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut positive = false;
    let mut negative = false;
    for i in 0..polygon.len() {
        let side = orient(polygon[i], polygon[(i + 1) % polygon.len()], p);
        if side.is_nan() {
            return false;
        }
        positive |= side > 0.;
        negative |= side < 0.;
    }
    positive != negative
}

struct Enclosure {
    points: [Point2; 4],
    count: usize,
    bounds: Aabb2,
}

impl Enclosure {
    fn new<const N: usize>(points: [Point2; N]) -> Self {
        let mut packed = [Point2::ZERO; 4];
        packed[..N].copy_from_slice(&points);
        Self {
            points: packed,
            count: N,
            bounds: Aabb2::from_points(points),
        }
    }

    fn points(&self) -> &[Point2] {
        &self.points[..self.count]
    }
}

fn enclosure(a: [f64; 3], b: [f64; 3]) -> Option<Enclosure> {
    let (p, q) = (position(a), position(b));
    if a[2] == 0. {
        return Some(Enclosure::new([p, q]));
    }
    let d = q - p;
    let length = d.length();
    let scale = 1_f64.max(p.abs().max_element()).max(q.abs().max_element());
    let guard = 512. * f64::EPSILON * (scale + length);
    if length <= 16. * guard || !length.is_finite() {
        return None;
    }
    let bulge = a[2];
    let mid = p + d / 2.;
    if bulge.abs() < 0.95 {
        // Minor arc is inside endpoints + tangent intersection. Move that
        // intersection farther outward to cover floating-point construction.
        let factor = bulge.signum() * (2. * (bulge / (1. - bulge * bulge)).abs() + guard / length);
        let t = mid - d.perp() * factor;
        Some(Enclosure::new([p, t, q]))
    } else {
        // A full-circle box also encloses semicircles and major arcs. It may
        // refuse a valid cleanup; no unsupported curved edge disappears.
        let factor = (1. - bulge * bulge) / (4. * bulge);
        let center = mid + d.perp() * factor;
        let r = length * (1. + bulge * bulge) / (4. * bulge.abs()) + guard;
        if !r.is_finite() || !center.is_finite() {
            return None;
        }
        Some(Enclosure::new([
            center + Point2::new(-r, -r),
            center + Point2::new(r, -r),
            center + Point2::new(r, r),
            center + Point2::new(-r, r),
        ]))
    }
}
struct Patches {
    links: Vec<Vec<RingLinks>>,
    enclosures: Vec<Vec<Vec<Option<Enclosure>>>>,
}

impl Patches {
    fn new(components: &[Component]) -> Self {
        let enclosures = components
            .iter()
            .map(|component| {
                std::iter::once(&component.outer)
                    .chain(&component.holes)
                    .map(|ring| {
                        let v = &ring.vertices;
                        (0..v.len())
                            .map(|i| enclosure(v[i], v[(i + 1) % v.len()]))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        Self {
            links: component_links(components),
            enclosures,
        }
    }

    fn is_empty(
        &self,
        components: &[Component],
        owner: (usize, usize),
        skip: &[usize],
        patch: &[Point2],
        fixed: &[Point2; 2],
    ) -> bool {
        let bounds = Aabb2::from_points(patch);
        for (ci, c) in components.iter().enumerate() {
            for (bi, b) in std::iter::once(&c.outer).chain(&c.holes).enumerate() {
                let same = (ci, bi) == owner;
                let slots = &self.links[ci][bi];
                for i in slots.slots() {
                    if same && skip.contains(&i) {
                        continue;
                    }
                    let Some(poly) = &self.enclosures[ci][bi][i] else {
                        return false;
                    };
                    if !bounds.intersects(&poly.bounds) {
                        continue;
                    }
                    let actual = [position(b.vertices[i]), position(b.vertices[slots.next(i)])];
                    let mut allowed = [Point2::ZERO; 2];
                    let mut count = 0;
                    for &p in fixed {
                        if same && actual.contains(&p) {
                            allowed[count] = p;
                            count += 1;
                        }
                    }
                    let allowed = &allowed[..count];
                    let points = poly.points();
                    if points
                        .iter()
                        .any(|p| !allowed.contains(p) && polygon_contains(*p, patch))
                        || patch
                            .iter()
                            .any(|p| !allowed.contains(p) && polygon_contains(*p, points))
                    {
                        return false;
                    }
                    for j in 0..points.len() {
                        for k in 0..patch.len() {
                            if intersects(
                                points[j],
                                points[(j + 1) % points.len()],
                                patch[k],
                                patch[(k + 1) % patch.len()],
                                allowed,
                            ) {
                                return false;
                            }
                        }
                    }
                }
            }
        }
        true
    }
}

fn short_pair(a: [f64; 3], b: [f64; 3], c: [f64; 3], threshold: f64) -> Option<(f64, bool)> {
    let ab = (a[0] - b[0]).hypot(a[1] - b[1]);
    let bc = (b[0] - c[0]).hypot(b[1] - c[1]);
    if ab > 0. && ab < threshold && a[2].abs() <= 1. && b[2] == 0. {
        Some((ab, true))
    } else if bc > 0. && bc < threshold && b[2].abs() <= 1. && a[2] == 0. {
        Some((bc, false))
    } else {
        None
    }
}

pub(in crate::plane2d) fn normalize(
    components: &mut [Component],
    tolerance: f64,
) -> Result<(f64, usize)> {
    let threshold = 1e-6_f64.max(tolerance / 4.) * 1.001;
    let mut candidates = BTreeSet::new();
    for (ci, component) in components.iter().enumerate() {
        for (bi, ring) in std::iter::once(&component.outer)
            .chain(&component.holes)
            .enumerate()
        {
            let v = &ring.vertices;
            let n = v.len();
            if n > 3 {
                for i in 0..n {
                    if short_pair(v[i], v[(i + 1) % n], v[(i + 2) % n], threshold).is_some() {
                        candidates.insert((ci, bi, i));
                    }
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok((0.0, 0));
    }

    let mut patches = Patches::new(components);
    let mut errors: Vec<Vec<Vec<f64>>> = components
        .iter()
        .map(|c| {
            std::iter::once(&c.outer)
                .chain(&c.holes)
                .map(|b| vec![0.; b.vertices.len()])
                .collect()
        })
        .collect();
    let (mut removed, mut error) = (0, 0f64);
    loop {
        // Only the two changed starts need their length tests refreshed.
        // Revisit guard failures after each edit because a removed obstacle
        // can make an unmodified candidate valid, including in another ring.
        let candidate = candidates.iter().find_map(|&(ci, bi, i)| {
            let ring = if bi == 0 {
                &components[ci].outer
            } else {
                &components[ci].holes[bi - 1]
            };
            let slots = &patches.links[ci][bi];
            if slots.len() <= 3 {
                return None;
            }
            let next = slots.next(i);
            let after = slots.next(next);
            let (a, b, c) = (ring.vertices[i], ring.vertices[next], ring.vertices[after]);
            let (d, first_short) = short_pair(a, b, c, threshold)?;
            let (arc_a, arc_b, edge) = if first_short { (a, b, i) } else { (b, c, next) };
            let points = [position(a), position(b), position(c)];
            let scale = points
                .iter()
                .map(|p| p.abs().max_element())
                .fold(1., f64::max);
            let bound = errors[ci][bi][i].max(errors[ci][bi][next])
                + d
                + arc_a[2].abs() * d / 2.
                + 512. * f64::EPSILON * scale;
            if bound > tolerance
                || orient(points[0], points[1], points[2]) == 0.
                    && (points[1] - points[0]).dot(points[2] - points[1]) < 0.
            {
                return None;
            }
            if arc_a[2] != 0. {
                let cap = patches.enclosures[ci][bi][edge].as_ref()?;
                let fixed = [position(arc_a), position(arc_b)];
                if !patches.is_empty(components, (ci, bi), &[edge], cap.points(), &fixed) {
                    return None;
                }
            }
            patches
                .is_empty(
                    components,
                    (ci, bi),
                    &[i, next],
                    &points,
                    &[points[0], points[2]],
                )
                .then_some((ci, bi, i, next, bound))
        });
        let Some((ci, bi, i, next, bound)) = candidate else {
            break;
        };
        let b = if bi == 0 {
            &mut components[ci].outer
        } else {
            &mut components[ci].holes[bi - 1]
        };
        let slots = &mut patches.links[ci][bi];
        b.vertices[i][2] = 0.;
        errors[ci][bi][i] = bound;
        slots.remove(next);
        patches.enclosures[ci][bi][i] = enclosure(b.vertices[i], b.vertices[slots.next(i)]);
        candidates.remove(&(ci, bi, next));
        for k in [slots.prev(i), i] {
            let next = slots.next(k);
            let after = slots.next(next);
            let v = &b.vertices;
            if short_pair(v[k], v[next], v[after], threshold).is_some() {
                candidates.insert((ci, bi, k));
            } else {
                candidates.remove(&(ci, bi, k));
            }
        }
        error = error.max(bound);
        removed += 1;
    }
    apply_links(components, &patches.links);
    Ok((error, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane2d::Boundary;
    fn ring(shift: f64) -> Component {
        Component {
            outer: Boundary {
                vertices: vec![
                    [shift, shift, 0.1],
                    [shift + 1e-6, shift, 0.],
                    [shift + 10., shift, 0.],
                    [shift + 10., shift + 10., 0.],
                    [shift, shift + 10., 0.],
                ],
            },
            holes: vec![],
        }
    }
    #[test]
    fn generated_minor_cap_and_line_have_bounded_displacement_at_translated_coordinates() {
        for shift in [0., 100_000., -200_000.] {
            let mut c = vec![ring(shift)];
            let original = c[0].clone();
            let (error, count) = normalize(&mut c, 1e-5).unwrap();
            assert_eq!(count, 1);
            assert_eq!(c[0].outer.vertices.len(), 4);
            let d = original.outer.vertices[1][0] - original.outer.vertices[0][0];
            assert!(error >= d * 1.05 && error < 1.1e-6, "{error}");
            assert_eq!(c[0].outer.vertices[0], [shift, shift, 0.]);
            assert_eq!(&c[0].outer.vertices[1..], &original.outer.vertices[2..]);
        }
    }
    #[test]
    fn short_arc_after_a_line_has_the_same_bound_in_reverse_orientation() {
        for shift in [0., 100_000.] {
            let mut c = ring(shift);
            let old = c.outer.vertices.clone();
            c.outer.vertices = (0..old.len())
                .rev()
                .map(|i| {
                    [
                        old[i][0],
                        old[i][1],
                        -old[(i + old.len() - 1) % old.len()][2],
                    ]
                })
                .collect();
            let mut components = vec![c];
            let (error, count) = normalize(&mut components, 1e-5).unwrap();
            assert_eq!(count, 1);
            assert!((1e-6..1.1e-6).contains(&error));
            assert_eq!(components[0].outer.vertices.len(), 4);
        }
    }
    #[test]
    fn an_arc_crossing_the_cap_cannot_be_hidden_by_its_clear_chord() {
        let obstruction = Component {
            outer: Boundary {
                vertices: vec![
                    [0.25e-6, -0.15e-6, -0.6],
                    [0.75e-6, -0.15e-6, 0.],
                    [0.75e-6, -1e-6, 0.],
                    [0.25e-6, -1e-6, 0.],
                ],
            },
            holes: vec![],
        };
        let mut c = vec![ring(0.), obstruction];
        let old = c[0].outer.clone();
        normalize(&mut c, 1e-5).unwrap();
        assert_eq!(c[0].outer, old);
    }
    #[test]
    fn no_major_arc_long_neighbor_arc_or_whole_small_loop_is_deleted() {
        let mut major = ring(0.);
        major.outer.vertices[0][2] = 2.;
        let mut neighbor = ring(0.);
        neighbor.outer.vertices[1][2] = 0.5;
        let mut tiny = ring(0.);
        tiny.outer.vertices.truncate(3);
        for c in [major, tiny] {
            let mut copy = vec![c.clone()];
            assert_eq!(normalize(&mut copy, 1e-5).unwrap(), (0., 0));
            assert_eq!(copy[0].outer, c.outer);
        }
        // The new symmetric cleanup may remove the preceding SHORT arc,
        // but the long curved neighbor keeps both endpoints and its bulge.
        let original = neighbor.outer.vertices.clone();
        let mut copy = vec![neighbor];
        let (error, count) = normalize(&mut copy, 1e-5).unwrap();
        assert_eq!(count, 1);
        assert!(error > 0. && error < 1e-5);
        assert_eq!(copy[0].outer.vertices, original[1..]);
    }
}
