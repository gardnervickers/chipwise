// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar/constructed.rs, commit d05c0df.
// See LICENSE.camlib.md in the plane2d directory.

//! Bounded cleanup of generated linear boundaries, never authored input.
//! Collapsing AB by moving B to A sweeps only triangle ABC and displaces the
//! boundary by at most |AB|. An empty swept triangle preserves the embedding;
//! a triangular loop that collapses onto a segment contributes no fill at that
//! resolution. Full ordinary region validation still follows. Exact duplicates
//! joined by a zero-bulge segment can be removed in curved regions. A redundant
//! closed spur may also be removed when independently retained straight segments
//! enclose its entire line/arc path within a reported displacement budget.
use super::{Boundary, Component, Plane2dError, Result, contour::line_closest};
use crate::{Aabb2, Point2};
use robust::{Coord, orient2d};
use std::collections::BTreeSet;
mod curved;
mod ring;
pub(super) use curved::normalize as normalize_short_curves;
pub(super) use ring::RingLinks;

pub(super) const BLOCKED_SHORT_EDGE: &str =
    "generated short-edge collapse would cross a boundary or backtrack";

pub(super) fn position(vertex: [f64; 3]) -> Point2 {
    Point2::new(vertex[0], vertex[1])
}

pub(super) fn orient(a: Point2, b: Point2, c: Point2) -> f64 {
    orient2d(
        Coord { x: a.x, y: a.y },
        Coord { x: b.x, y: b.y },
        Coord { x: c.x, y: c.y },
    )
}
fn on(p: Point2, a: Point2, b: Point2) -> bool {
    orient(a, b, p) == 0. && (0..2).all(|k| p[k] >= a[k].min(b[k]) && p[k] <= a[k].max(b[k]))
}
fn intersects(a: Point2, b: Point2, c: Point2, d: Point2, fixed: &[Point2]) -> bool {
    let side = [
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    ];
    if side[0].signum() != side[1].signum()
        && side[2].signum() != side[3].signum()
        && side.iter().all(|s| *s != 0.)
    {
        return true;
    }
    for (p, u, v) in [(a, c, d), (b, c, d), (c, a, b), (d, a, b)] {
        if on(p, u, v) && !(fixed.contains(&p) && (p == a || p == b) && (p == c || p == d)) {
            return true;
        }
    }
    false
}
fn in_triangle(p: Point2, t: [Point2; 3]) -> bool {
    if orient(t[0], t[1], t[2]) == 0. {
        return false;
    }
    let s = [
        orient(t[0], t[1], p),
        orient(t[1], t[2], p),
        orient(t[2], t[0], p),
    ];
    s.iter().all(|x| *x >= 0.) || s.iter().all(|x| *x <= 0.)
}
fn empty_ear(
    components: &[Component],
    links: &[Vec<RingLinks>],
    owner: (usize, usize, usize),
) -> bool {
    let (ci, bi, i) = owner;
    let ring = if bi == 0 {
        &components[ci].outer
    } else {
        &components[ci].holes[bi - 1]
    };
    let next = links[ci][bi].next(i);
    let after = links[ci][bi].next(next);
    let t = [i, next, after].map(|slot| position(ring.vertices[slot]));
    if t[0] == t[1] {
        return true;
    }
    if orient(t[0], t[1], t[2]) == 0. && (t[1] - t[0]).dot(t[2] - t[1]) < 0. {
        return false;
    }
    let bounds = Aabb2::from_points(t);
    for (c, component) in components.iter().enumerate() {
        for (b, boundary) in std::iter::once(&component.outer)
            .chain(&component.holes)
            .enumerate()
        {
            let same = (c, b) == (ci, bi);
            // Both A and C are stationary endpoints of the replacement chord.
            let fixed_points = [t[0], t[2]];
            let fixed: &[Point2] = if same { &fixed_points } else { &[] };
            let slots = &links[c][b];
            for j in slots.slots() {
                if same && (j == i || j == next) {
                    continue;
                }
                let p = position(boundary.vertices[j]);
                let q = position(boundary.vertices[slots.next(j)]);
                if p.min(q).cmpgt(bounds.max).any() || p.max(q).cmplt(bounds.min).any() {
                    continue;
                }
                if [p, q]
                    .iter()
                    .any(|p| !fixed.contains(p) && in_triangle(*p, t))
                {
                    return false;
                }
                for k in 0..3 {
                    if intersects(p, q, t[k], t[(k + 1) % 3], fixed) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

// Every point on a minor arc lies within its sagitta of its chord. Bound the
// whole chord by adaptive intervals, each enclosed by ONE retained straight
// segment. Distance to a convex segment is convex along the chord, so its endpoint
// maximum bounds the whole interval; sagitta then covers the full minor arc.
fn shadow_bound(
    a: [f64; 3],
    b: [f64; 3],
    retained: &[(Point2, Point2)],
    budget: f64,
) -> Option<f64> {
    if a[2].abs() > 1. {
        return None;
    }
    let length = (a[0] - b[0]).hypot(a[1] - b[1]);
    let scale = a[..2]
        .iter()
        .chain(&b[..2])
        .map(|v| v.abs())
        .fold(1., f64::max);
    let reserve = a[2].abs() * length / 2. + 256. * f64::EPSILON * (scale + length);
    if reserve >= budget {
        return None;
    }
    let mut stack = vec![(position(a), position(b), 0u8)];
    let mut bound = 0f64;
    while let Some((a, b, depth)) = stack.pop() {
        let p = (a + b) / 2.;
        let mut best = f64::INFINITY;
        let mut cover_a = false;
        let mut cover_b = false;
        for &(x, y) in retained {
            let da = a.distance(line_closest(a, x, y));
            let db = b.distance(line_closest(b, x, y));
            cover_a |= da + reserve <= budget;
            cover_b |= db + reserve <= budget;
            best = best.min(da.max(db) + reserve);
        }
        if best <= budget {
            bound = bound.max(best);
        } else if depth == 20 || !cover_a || !cover_b {
            // A descendant interval incident to an uncovered endpoint must
            // fail as well. Successful subdivisions and their bounds stay
            // identical; this avoids searching doomed subintervals.
            return None;
        } else {
            stack.push((a, p, depth + 1));
            stack.push((p, b, depth + 1));
        }
    }
    Some(bound)
}

fn shadowed_spur(
    n: usize,
    vertex: impl Fn(usize) -> [f64; 3],
    budget: f64,
) -> Option<(usize, usize, f64)> {
    if n < 4 || budget <= 0. {
        return None;
    }
    let key = |p: [f64; 3]| [p[0], p[1]].map(|x| if x == 0. { 0 } else { x.to_bits() });
    let mut positions = std::collections::BTreeMap::new();
    let mut candidates = vec![];
    for j in 0..n {
        if let Some(i) = positions.insert(key(vertex(j)), j) {
            let span = j - i;
            if span >= 2 && n - span >= 2 {
                candidates.push((span, i));
                candidates.push((n - span, j));
            }
        }
    }
    candidates.sort_unstable();
    for (span, i) in candidates {
        let mut retained = vec![];
        for k in 0..n {
            let a = vertex(k);
            if (k + n - i) % n >= span && a[2] == 0. {
                let b = vertex((k + 1) % n);
                retained.push((position(a), position(b)));
            }
        }
        if retained.is_empty() {
            continue;
        }
        let mut bound = 0f64;
        let mut shadowed = true;
        for k in 0..span {
            let a = vertex((i + k) % n);
            let b = vertex((i + k + 1) % n);
            if let Some(d) = shadow_bound(a, b, &retained, budget) {
                bound = bound.max(d);
            } else {
                shadowed = false;
                break;
            }
        }
        if shadowed {
            return Some((i, span, bound));
        }
    }
    None
}

fn remove_retraces(boundary: &mut Boundary) -> usize {
    let vertices = &mut boundary.vertices;
    let n = vertices.len();
    if n <= 3 {
        return 0;
    }
    let cancels =
        |a: [f64; 3], b: [f64; 3], c: [f64; 3]| a[2] == 0. && b[2] == 0. && a[..2] == c[..2];
    let mut candidates: BTreeSet<_> = (0..n)
        .filter(|&i| cancels(vertices[i], vertices[(i + 1) % n], vertices[(i + 2) % n]))
        .collect();
    if candidates.is_empty() {
        return 0;
    }
    let mut links = RingLinks::new(n);
    while links.len() > 3 {
        let Some(i) = candidates
            .range(links.first()..)
            .next()
            .or_else(|| candidates.first())
            .copied()
        else {
            break;
        };
        let b = links.next(i);
        let c = links.next(b);
        let prev = links.prev(i);
        let before_prev = links.prev(prev);
        vertices[i][2] = vertices[c][2];
        // The old loop restarted from the retained start of the retrace.
        links.rotate(i);
        links.remove(b);
        links.remove(c);
        if links.len() <= 3 {
            break;
        }
        candidates.remove(&b);
        candidates.remove(&c);
        for k in [before_prev, prev, i] {
            let b = links.next(k);
            let c = links.next(b);
            if cancels(vertices[k], vertices[b], vertices[c]) {
                candidates.insert(k);
            } else {
                candidates.remove(&k);
            }
        }
    }
    let removed = n - links.len();
    *vertices = links.slots().map(|i| vertices[i]).collect();
    removed
}

fn remove_duplicates(boundary: &mut Boundary) -> Result<usize> {
    let vertices = &boundary.vertices;
    let n = vertices.len();
    let duplicate = |a: [f64; 3], b: [f64; 3]| a[2] == 0. && a[..2] == b[..2];
    if !(0..n).any(|i| duplicate(vertices[i], vertices[(i + 1) % n])) {
        return Ok(0);
    }
    let mut links = RingLinks::new(n);
    let mut i = links.first();
    loop {
        let next = links.next(i);
        let last = next == links.first();
        if duplicate(vertices[i], vertices[next]) {
            if links.len() <= 2 {
                boundary.vertices = links.slots().map(|i| vertices[i]).collect();
                return Err(Plane2dError::Topology(
                    "removing a duplicate would collapse a generated boundary",
                ));
            }
            // Remove A, retaining B's outgoing arc. The predecessor still
            // ends at the exact same point. Zero displacement.
            links.remove(i);
        }
        if last {
            break;
        }
        i = next;
    }
    let removed = n - links.len();
    boundary.vertices = links.slots().map(|i| vertices[i]).collect();
    Ok(removed)
}

fn remove_shadowed_spurs(boundary: &mut Boundary, tolerance: f64, error: &mut f64) -> usize {
    let vertices = &mut boundary.vertices;
    let n = vertices.len();
    let Some((mut start, mut span, mut displacement)) =
        shadowed_spur(n, |i| vertices[i], (tolerance - *error) / 8.)
    else {
        return 0;
    };
    let mut links = RingLinks::new(n);
    loop {
        links.rotate(start);
        let keep = links.slots().nth(span).unwrap_or(start);
        vertices[start][2] = vertices[keep][2];
        for _ in 0..span {
            links.remove(links.next(start));
        }
        *error += displacement;
        let order: Vec<_> = links.slots().collect();
        let Some((i, count, d)) = shadowed_spur(
            order.len(),
            |i| vertices[order[i]],
            (tolerance - *error) / 8.,
        ) else {
            break;
        };
        start = order[i];
        span = count;
        displacement = d;
    }
    let removed = n - links.len();
    *vertices = links.slots().map(|i| vertices[i]).collect();
    removed
}

pub(super) fn normalize(components: &mut Vec<Component>, tolerance: f64) -> Result<(f64, usize)> {
    // Generated kernels can leave exact A->B->A straight retraces. Their two
    // oriented segments cancel identically (zero winding everywhere off the
    // segment); deleting them preserves the regular filled set and every other
    // edge exactly. This is not a near-point/arc approximation or deletion of a
    // whole boundary. Authored geometry never enters this cleanup.
    let mut identity_removed = 0;
    for component in components.iter_mut() {
        for boundary in std::iter::once(&mut component.outer).chain(&mut component.holes) {
            identity_removed += remove_retraces(boundary);
        }
    }
    if components
        .iter()
        .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
        .any(|b| b.vertices.iter().any(|p| p[2] != 0.))
    {
        let (mut error, mut removed) = (0., identity_removed);
        for c in components {
            for boundary in std::iter::once(&mut c.outer).chain(&mut c.holes) {
                removed += remove_duplicates(boundary)?;
                removed += remove_shadowed_spurs(boundary, tolerance, &mut error);
            }
        }
        return Ok((error, removed));
    }
    let threshold = 1e-6_f64.max(tolerance / 4.) * 1.001;
    let short = |a: [f64; 3], b: [f64; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut candidates = BTreeSet::new();
    for (ci, component) in components.iter().enumerate() {
        for (bi, ring) in std::iter::once(&component.outer)
            .chain(&component.holes)
            .enumerate()
        {
            let v = &ring.vertices;
            for i in 0..v.len() {
                if short(v[i], v[(i + 1) % v.len()]) < threshold {
                    candidates.insert((ci, bi, i));
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok((0.0, identity_removed));
    }
    // Each current edge represents a contiguous original boundary chain.
    // Its entry bounds their bidirectional Hausdorff distance. Replacing
    // AB+BC by AC adds at most |AB| to the MAX of those two chain bounds.
    // Stable slots keep the original first-candidate order across deletions.
    let mut chain_errors: Vec<Vec<Vec<f64>>> = components
        .iter()
        .map(|c| {
            std::iter::once(&c.outer)
                .chain(&c.holes)
                .map(|b| vec![0.; b.vertices.len()])
                .collect()
        })
        .collect();
    let mut links = component_links(components);
    let (mut error, mut removed) = (0f64, identity_removed);
    let result = (|| {
        while let Some((ci, bi, i)) = candidates.pop_first() {
            if links[ci][bi].len() == 0 {
                continue;
            }
            let ring = if bi == 0 {
                &components[ci].outer
            } else {
                &components[ci].holes[bi - 1]
            };
            let next = links[ci][bi].next(i);
            let after = links[ci][bi].next(next);
            let d = short(ring.vertices[i], ring.vertices[next]);
            let local_error = chain_errors[ci][bi][i].max(chain_errors[ci][bi][next]) + d;
            if links[ci][bi].len() <= 3 {
                // A triangle becomes a retrace when its short edge is collapsed.
                // Its filled sliver stays within the same tube about that segment
                // as the prior edges. A collapsed outer also loses its holes.
                let collapse_error = local_error.max(chain_errors[ci][bi][after]);
                if collapse_error > tolerance {
                    return Err(Plane2dError::Resolution(
                        "generated loop cannot be collapsed within the error budget",
                    ));
                }
                let rings = &mut links[ci];
                let collapsed = if bi == 0 {
                    &mut rings[..]
                } else {
                    &mut rings[bi..=bi]
                };
                for slots in collapsed {
                    removed += slots.len();
                    slots.clear();
                }
                error = error.max(collapse_error);
                continue;
            }
            // Prefer deleting B from P-A-B-C. If ABC is obstructed or over
            // budget, moving A to B instead sweeps PAB, also by at most |AB|.
            // Only PA and AB contribute prior error to the new PB chord.
            let (start, middle, end, bound) =
                if local_error <= tolerance && empty_ear(components, &links, (ci, bi, i)) {
                    (i, next, after, local_error)
                } else {
                    let prev = links[ci][bi].prev(i);
                    let bound = chain_errors[ci][bi][prev].max(chain_errors[ci][bi][i]) + d;
                    if bound > tolerance {
                        return Err(Plane2dError::Resolution(
                            "generated short edge cannot be removed within the error budget",
                        ));
                    }
                    if !empty_ear(components, &links, (ci, bi, prev)) {
                        return Err(Plane2dError::Topology(BLOCKED_SHORT_EDGE));
                    }
                    (prev, i, next, bound)
                };
            let slots = &mut links[ci][bi];
            chain_errors[ci][bi][start] = bound;
            slots.remove(middle);
            candidates.remove(&(ci, bi, middle));
            if short(ring.vertices[start], ring.vertices[end]) < threshold {
                candidates.insert((ci, bi, start));
            } else {
                candidates.remove(&(ci, bi, start));
            }
            error = error.max(bound);
            removed += 1;
        }
        Ok((error, removed))
    })();
    apply_links(components, &links);
    components.retain_mut(|component| {
        component.holes.retain(|hole| !hole.vertices.is_empty());
        !component.outer.vertices.is_empty()
    });
    result
}

fn component_links(components: &[Component]) -> Vec<Vec<RingLinks>> {
    components
        .iter()
        .map(|c| {
            std::iter::once(&c.outer)
                .chain(&c.holes)
                .map(|ring| RingLinks::new(ring.vertices.len()))
                .collect()
        })
        .collect()
}

fn apply_links(components: &mut [Component], links: &[Vec<RingLinks>]) {
    for (component, rings) in components.iter_mut().zip(links) {
        for (boundary, slots) in std::iter::once(&mut component.outer)
            .chain(&mut component.holes)
            .zip(rings)
        {
            if slots.len() != boundary.vertices.len() {
                boundary.vertices = slots.slots().map(|slot| boundary.vertices[slot]).collect();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn component(points: &[[f64; 2]]) -> Component {
        Component {
            outer: Boundary {
                vertices: points.iter().map(|p| [p[0], p[1], 0.]).collect(),
            },
            holes: vec![],
        }
    }
    #[test]
    fn stable_slots_match_original_rotation_and_duplicate_removal() {
        let mut state = 11u64;
        let mut random = |limit| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 32) % limit) as f64
        };
        for n in 1..40 {
            for _ in 0..40 {
                let vertices: Vec<_> = (0..n)
                    .map(|_| [random(4), random(3), random(3) * 0.5])
                    .collect();
                let mut expected = vertices.clone();
                let mut i = 0;
                while expected.len() > 3 && i < expected.len() {
                    let (a, b, c) = (
                        expected[i],
                        expected[(i + 1) % expected.len()],
                        expected[(i + 2) % expected.len()],
                    );
                    if a[2] == 0. && b[2] == 0. && a[..2] == c[..2] {
                        expected.rotate_left(i);
                        expected[0][2] = c[2];
                        expected.drain(1..=2);
                        i = 0;
                    } else {
                        i += 1;
                    }
                }
                let mut actual = Boundary { vertices };
                assert_eq!(remove_retraces(&mut actual), n - expected.len());
                assert_eq!(actual.vertices, expected);

                let len = expected.len();
                let mut i = 0;
                let mut collapsed = false;
                while i < expected.len() {
                    let (a, b) = (expected[i], expected[(i + 1) % expected.len()]);
                    if a[2] == 0. && a[..2] == b[..2] {
                        if expected.len() <= 2 {
                            collapsed = true;
                            break;
                        }
                        expected.remove(i);
                    } else {
                        i += 1;
                    }
                }
                let result = remove_duplicates(&mut actual);
                if collapsed {
                    assert!(result.is_err());
                } else {
                    assert_eq!(result.unwrap(), len - expected.len());
                }
                assert_eq!(actual.vertices, expected);
            }
        }
    }

    #[test]
    fn generated_ear_displacement_is_reported_and_input_is_not_a_cleanup_api() {
        let mut c = vec![component(&[
            [0., 0.],
            [10., 0.],
            [10.0000004, 0.0000003],
            [10., 10.],
            [0., 10.],
        ])];
        let (error, removed) = normalize(&mut c, 1e-5).unwrap();
        assert_eq!(removed, 1);
        assert!((error - 5e-7).abs() < 1e-14);
        assert_eq!(c[0].outer.vertices.len(), 4);
    }
    #[test]
    fn independent_generated_ears_use_max_chain_error_including_wraparound() {
        for rotate in [0, 1] {
            let mut points = vec![];
            for i in 0..64 {
                let angle = i as f64 * std::f64::consts::TAU / 64.;
                let next = (i + 1) as f64 * std::f64::consts::TAU / 64.;
                let a = [10. * angle.cos(), 10. * angle.sin()];
                let c = [10. * next.cos(), 10. * next.sin()];
                let d = [c[0] - a[0], c[1] - a[1]];
                let length = d[0].hypot(d[1]);
                // A small, noncollinear outward ear on each independent side.
                let b = [
                    a[0] + (d[0] + 0.3 * d[1]) * 1e-6 / length,
                    a[1] + (d[1] - 0.3 * d[0]) * 1e-6 / length,
                ];
                points.extend([a, b]);
            }
            points.rotate_left(rotate);
            let original = component(&points);
            let mut generated = vec![original.clone()];
            let (error, removed) = normalize(&mut generated, 1e-5).unwrap();
            assert_eq!(removed, 64);
            assert!((1e-6..1.1e-6).contains(&error), "{error}");
            assert_eq!(generated[0].outer.vertices.len(), 64);
            // Each A-B-C chain is replaced by A-C. Distance to that convex
            // chord is convex on both source segments: endpoint maxima bound
            // their WHOLE lengths independently of the cleanup predicates.
            for i in 0..64 {
                let a = original.outer.vertices[(2 * i + 128 - rotate) % 128];
                let b = original.outer.vertices[(2 * i + 129 - rotate) % 128];
                let c = original.outer.vertices[(2 * i + 130 - rotate) % 128];
                let distance =
                    position(b).distance(line_closest(position(b), position(a), position(c)));
                assert!(distance <= error);
            }
        }
    }
    #[test]
    fn repeated_edits_to_one_chain_still_accumulate_and_refuse_excess_error() {
        let mut generated = vec![component(&[
            [0., 0.],
            [2e-7, 0.],
            [4e-7, 0.],
            [6e-7, 0.],
            [8e-7, 0.],
            [10., 0.],
            [10., 10.],
            [0., 10.],
        ])];
        assert!(matches!(
            normalize(&mut generated, 1e-6),
            Err(Plane2dError::Resolution(_))
        ));
    }
    #[test]
    fn generated_sliver_does_not_discard_resolved_components() {
        let mut square = component(&[[0., 0.], [2., 0.], [2., 2.], [0., 2.]]);
        square
            .holes
            .push(component(&[[1., 1.5], [1. + 4e-7, 0.5 + 3e-7], [1., 0.5]]).outer);
        let sliver = component(&[[3., 0.], [3. + 4e-7, 3e-7], [3., 1.]]);
        let generated = vec![square, sliver];
        let region = super::super::kernel::finish(generated, 1e-5, Default::default()).unwrap();

        assert_eq!(region.components().len(), 1);
        assert!(region.components()[0].holes.is_empty());
        assert_eq!(region.components()[0].outer.signed_area(), 4.);
        assert!((4e-7..6e-7).contains(&region.approximation().normalization_error_mm));
    }

    #[test]
    fn collapse_uses_the_clear_side_without_sweeping_another_component() {
        let c = vec![
            component(&[[0., 0.], [4e-7, 3e-7], [1., 0.], [1., 1.], [0., 1.]]),
            component(&[[0.1, 1e-7], [0.2, 1e-7], [0.15, 2e-7]]),
        ];
        let links = component_links(&c);
        assert!(!empty_ear(&c, &links, (0, 0, 0)));
        assert!(empty_ear(&c, &links, (0, 0, 4)));
        for shift in [0, 1, 3] {
            let mut generated = c.clone();
            generated[0].outer.vertices.rotate_left(shift);
            let (error, removed) = normalize(&mut generated, 1e-5).unwrap();
            assert_eq!(removed, 1);
            assert!((error - 5e-7).abs() < 1e-14);
            assert!(!generated[0].outer.vertices.contains(&[0., 0., 0.]));
            assert_eq!(generated[1].outer.vertices, c[1].outer.vertices);
        }
        let region = super::super::kernel::finish(c.clone(), 1e-5, Default::default()).unwrap();
        assert_eq!(region.components().len(), 2);
        let mut c = c;
        // The other candidate now also sweeps a resolved triangle.
        c.push(component(&[[1e-7, 0.1], [2e-7, 0.15], [1e-7, 0.2]]));
        assert!(matches!(
            normalize(&mut c, 1e-5),
            Err(Plane2dError::Topology(BLOCKED_SHORT_EDGE))
        ));
    }

    #[test]
    fn wraparound_ear_can_use_the_other_chains_remaining_budget() {
        // Removing the first short edge charges BC. Deleting B next would
        // spend 1.2e-6 on the same chain. Removing A instead charges PA.
        let mut generated = vec![component(&[
            [0., 0.], // B
            [6e-7, 0.],
            [1., 0.], // C
            [1., 1.],
            [-1., 1.],
            [-1., 0.],   // P
            [-6e-7, 0.], // A
        ])];
        assert_eq!(normalize(&mut generated, 1e-6).unwrap(), (6e-7, 2));
        assert_eq!(generated[0].outer.vertices.len(), 5);
        assert_eq!(generated[0].outer.vertices[0], [0., 0., 0.]);
    }
    #[test]
    fn generated_exact_line_retraces_cancel_without_changing_retained_edges_or_arcs() {
        let canonical = vec![[0., 0., 0.], [10., 0., 1.], [10., 10., 0.], [0., 10., 0.]];
        for shift in [0, 3, 5] {
            let mut vertices = canonical.clone();
            // Retain the outgoing semicircle at the repeated endpoint.
            vertices.splice(1..2, [[10., 0., 0.], [300., -50., 0.], [10., 0., 1.]]);
            vertices.rotate_left(shift);
            let mut c = vec![Component {
                outer: Boundary { vertices },
                holes: vec![],
            }];
            let (error, removed) = normalize(&mut c, 1e-5).unwrap();
            assert_eq!((error, removed), (0., 2));
            let ring = &mut c[0].outer.vertices;
            let start = ring.iter().position(|v| *v == canonical[0]).unwrap();
            ring.rotate_left(start);
            assert_eq!(*ring, canonical);
        }
        // A nonzero-area detour, or any returning arc, is not this identity.
        for detour in [
            vec![
                [0., 0., 0.],
                [5., -2., 0.],
                [1e-3, 0., 0.],
                [10., 0., 0.],
                [10., 10., 0.],
                [0., 10., 0.],
            ],
            vec![
                [0., 0., 1.],
                [5., -2., 0.],
                [0., 0., 0.],
                [10., 0., 0.],
                [10., 10., 0.],
                [0., 10., 0.],
            ],
        ] {
            let mut c = vec![Component {
                outer: Boundary {
                    vertices: detour.clone(),
                },
                holes: vec![],
            }];
            let (_, removed) = normalize(&mut c, 1e-5).unwrap();
            assert_eq!(removed, 0);
            assert_eq!(c[0].outer.vertices, detour);
        }
    }

    #[test]
    fn curved_generated_loops_only_remove_exact_zero_bulge_duplicates_without_changing_arcs() {
        let canonical = vec![[-2., 0., 1.], [2., 0., 1.]];
        for insertion in 0..2 {
            let mut vertices = canonical.clone();
            let p = vertices[insertion];
            vertices.insert(insertion, [p[0], p[1], 0.]);
            let mut c = vec![Component {
                outer: Boundary { vertices },
                holes: vec![],
            }];
            assert_eq!(normalize(&mut c, 1e-5).unwrap(), (0., 1));
            assert_eq!(c[0].outer.vertices, canonical);
        }
        let mut short = vec![Component {
            outer: Boundary {
                vertices: vec![[-2., 0., 0.], [-2. + 1e-8, 0., 1.], [2., 0., 1.]],
            },
            holes: vec![],
        }];
        let before = short[0].outer.clone();
        assert_eq!(normalize(&mut short, 1e-5).unwrap(), (0., 0));
        assert_eq!(
            short[0].outer, before,
            "curved near-duplicate was approximated"
        );
    }
}
