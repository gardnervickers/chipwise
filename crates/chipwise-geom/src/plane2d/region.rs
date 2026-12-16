// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs, src/planar/components.rs, and src/geometry.rs
// at d05c0df. See LICENSE.camlib.md.

use super::constructed::orient;
use super::contour::{circle_seam, contour_order, norm};
use super::index::{BoundsIndex, ClearanceIndex, segment_bounds};
use super::{Approximation, Contour2, Plane2dError, Result, Seg2, check_tolerance};
use crate::{Aabb2, GeomError, Point2, Vec2};
use cavalier_contours::polyline::{PlineSegIntr, PlineVertex, pline_seg_intr};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

const MAX_COORD: f64 = 1e6;

/// Membership in a region with a caller-selected boundary band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Containment {
    /// In filled area.
    Inside,
    /// Outside filled area, including within holes.
    Outside,
    /// On or within the requested distance of a boundary.
    OnBoundary,
}

/// An outer CCW boundary and its immediate CW holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component2 {
    /// Outer contour.
    pub outer: Contour2,
    /// Immediate holes, in canonical order.
    pub holes: Vec<Contour2>,
}

/// Canonical filled planar components, including islands nested in holes.
///
/// Callers supply contours in a common plane. Region operations depend only
/// on those contours, so a model outline and a separate containment boundary
/// can be intersected regardless of how either was constructed.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "RegionData")]
pub struct Region2 {
    components: Vec<Component2>,
    pub(super) approximation: Approximation,
    #[serde(skip)]
    cache: Arc<RegionCache>,
}

#[derive(Default)]
struct RegionCache {
    bounds: OnceLock<Aabb2>,
    clearance: OnceLock<ClearanceIndex>,
}

impl std::fmt::Debug for Region2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Region2")
            .field("components", &self.components)
            .field("approximation", &self.approximation)
            .finish()
    }
}

impl PartialEq for Region2 {
    fn eq(&self, other: &Self) -> bool {
        self.components == other.components && self.approximation == other.approximation
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegionData {
    components: Vec<Component2>,
    #[serde(default)]
    approximation: Approximation,
}

impl TryFrom<RegionData> for Region2 {
    type Error = Plane2dError;

    fn try_from(data: RegionData) -> Result<Self> {
        if !data.approximation.valid() {
            return Err(Plane2dError::Resolution("invalid region approximation"));
        }
        let contours: Vec<_> = data
            .components
            .into_iter()
            .flat_map(|c| std::iter::once(c.outer).chain(c.holes))
            .collect();
        let tol = contours
            .iter()
            .map(|c| c.roundoff() + c.approximation().normalization_error_mm)
            .fold(0.0, f64::max);
        let mut region = Self::from_contours(contours, tol)?;
        region.approximation = region.approximation.max(data.approximation);
        Ok(region)
    }
}

impl Region2 {
    /// Projected triangle coverage, independent of triangle winding.
    /// Degenerate projections do not contribute area. When roundoff makes the
    /// exact outline unsuitable for region topology, retry on a finer grid
    /// than the supplied construction tolerance.
    pub fn from_projected_triangles(
        triangles: impl IntoIterator<Item = [Point2; 3]>,
        tolerance: f64,
    ) -> Result<Self> {
        check_tolerance(tolerance)?;
        let triangles: Vec<_> = triangles.into_iter().collect();
        let exact = || {
            let mut vertices = Vec::new();
            let mut indices = Vec::new();
            for &triangle in &triangles {
                let start = u32::try_from(vertices.len())
                    .ok()
                    .filter(|start| *start <= u32::MAX - 2)
                    .ok_or(Plane2dError::Resolution("too many projected triangles"))?;
                vertices.extend(triangle);
                indices.push([start, start + 1, start + 2]);
            }
            let contours = crate::region::projected_outline(vertices, indices)?
                .into_iter()
                .map(|loop_| {
                    Contour2::new(
                        loop_
                            .points()
                            .windows(2)
                            .map(|pair| Seg2::Line {
                                from: pair[0],
                                to: pair[1],
                            })
                            .collect(),
                        true,
                        0.0,
                    )
                })
                .collect::<Result<_>>()?;
            Self::from_contours(contours, tolerance)
        };
        match exact() {
            Err(_) if tolerance > 0.0 => {
                let grid = (tolerance / 128.0).max(1.0e-9);
                super::boolean::quantized_triangle_union(&triangles, grid, tolerance * 0.5)
            }
            result => result,
        }
    }

    /// Builds a region by parity of nesting, regardless of input loop direction.
    ///
    /// Linear topology uses adaptive exact orientation predicates. Circular
    /// intersections use Cavalier's line/arc predicates with a numerical guard.
    /// Shallow arcs whose sagitta exceeds roundoff must resolve as circular
    /// segments in that predicate or construction returns a resolution error.
    /// Distinct components can meet at shared vertices; overlap, crossing and
    /// contact between an outer and its own hole are errors.
    pub fn from_contours(mut contours: Vec<Contour2>, tol: f64) -> Result<Self> {
        check_tolerance(tol)?;
        for c in &contours {
            if !c.is_closed() || c.signed_area() == 0.0 {
                return Err(Plane2dError::Topology(
                    "region needs closed positive-area loops",
                ));
            }
            c.validate(tol.max(c.roundoff()))?;
            let bounds = c.bounds();
            if bounds.min.abs().max(bounds.max.abs()).max_element() > MAX_COORD
                || c.segments().iter().any(|s| {
                    [s.from(), s.to()].iter().any(|p| {
                        p.to_array()
                            .into_iter()
                            .any(|x| x != 0.0 && x.abs() < 1e-100)
                    })
                })
            {
                return Err(Plane2dError::Resolution(
                    "region coordinates outside supported range",
                ));
            }
        }

        let topology: Vec<_> = contours.iter().map(Ring::new).collect::<Result<_>>()?;
        let ring_index = BoundsIndex::new(topology.iter().map(|ring| ring.bounds));
        let mut parents = vec![None; contours.len()];
        let mut contacts = Vec::new();
        let mut overlaps = Vec::new();
        for (i, a) in topology.iter().enumerate() {
            a.check(a, true)?;
            overlaps.clear();
            ring_index.visit_overlaps(a.bounds, |j| {
                if j > i {
                    overlaps.push(j);
                }
                true
            });
            // Keep the same enclosing-ring tie order and error order.
            overlaps.sort_unstable();
            for &j in &overlaps {
                let b = &topology[j];
                let touches = a.check(b, false)?;
                let test_inside = |inner: usize, outer: usize| {
                    let candidate = &contours[inner];
                    let container = &contours[outer];
                    let mut samples = candidate.segments().iter().map(|s| s.point_at(0.5));
                    if !touches {
                        return Ok(topology[outer]
                            .winding(container, candidate.segments()[0].from())
                            != 0);
                    }
                    let inside = samples
                        .next()
                        .is_some_and(|p| topology[outer].winding(container, p) != 0);
                    if samples.any(|p| (topology[outer].winding(container, p) != 0) != inside) {
                        return Err(Plane2dError::Topology(
                            "boundaries cross at a shared vertex",
                        ));
                    }
                    Ok(inside)
                };
                for (inner, outer) in [(i, j), (j, i)] {
                    if test_inside(inner, outer)? {
                        let area = |k: usize| topology[k].area;
                        if area(inner) >= area(outer) {
                            return Err(Plane2dError::Topology("ambiguous nesting"));
                        }
                        if parents[inner].is_none_or(|old| area(outer) < area(old)) {
                            parents[inner] = Some(outer);
                        }
                    }
                }
                if touches {
                    contacts.push((i, j));
                }
            }
        }
        if contacts
            .iter()
            .any(|&(i, j)| parents[i] == Some(j) || parents[j] == Some(i))
        {
            return Err(Plane2dError::Topology("nested boundaries share a vertex"));
        }

        let is_outer = |mut i: usize| {
            let mut outer = true;
            while let Some(parent) = parents[i] {
                outer = !outer;
                i = parent;
            }
            outer
        };
        let mut approximation = Approximation::default();
        let mut components = Vec::new();
        let mut owners = vec![None; contours.len()];
        for (i, c) in contours.iter_mut().enumerate() {
            let outer = is_outer(i);
            c.canonicalize(outer);
            approximation = approximation.max(c.approximation());
            if outer {
                owners[i] = Some(components.len());
                components.push(Component2 {
                    outer: c.clone(),
                    holes: Vec::new(),
                });
            }
        }
        for (i, c) in contours.into_iter().enumerate() {
            if owners[i].is_none() {
                let Some(owner) = parents[i].and_then(|p| owners[p]) else {
                    return Err(Plane2dError::Topology("hole has no enclosing component"));
                };
                components[owner].holes.push(c);
            }
        }
        for component in &mut components {
            component.holes.sort_by(contour_order);
        }
        components.sort_by(|a, b| contour_order(&a.outer, &b.outer));
        Ok(Self {
            components,
            approximation,
            cache: Arc::default(),
        })
    }

    /// Axis-aligned filled rectangle with strictly increasing limits.
    pub fn rectangle(min: Point2, max: Point2) -> Result<Self> {
        if !min.is_finite() || !max.is_finite() {
            return Err(GeomError::NonFinite {
                what: "rectangle limits",
            }
            .into());
        }
        if !min.cmplt(max).all() {
            return Err(Plane2dError::Topology(
                "rectangle limits must increase on both axes",
            ));
        }
        Self::from_contours(
            vec![Contour2::from_bulges(
                &[
                    [min.x, min.y, 0.0],
                    [max.x, min.y, 0.0],
                    [max.x, max.y, 0.0],
                    [min.x, max.y, 0.0],
                ],
                true,
                0.0,
            )?],
            0.0,
        )
    }

    /// Filled circle with a finite positive radius.
    pub fn circle(center: Point2, radius: f64) -> Result<Self> {
        if !radius.is_finite() || radius <= 0.0 {
            return Err(GeomError::OutOfRange {
                what: "circle radius",
                value: radius,
                min: f64::MIN_POSITIVE,
                max: MAX_COORD,
            }
            .into());
        }
        let from = circle_seam(center, radius).ok_or(Plane2dError::Resolution(
            "circle radius is unresolved at its center",
        ))?;
        let circle = Contour2::new(
            vec![Seg2::Arc {
                from,
                to: from,
                center,
                ccw: true,
            }],
            true,
            0.0,
        )?;
        Self::from_contours(vec![circle], 0.0)
    }

    /// Components in canonical order.
    pub fn components(&self) -> &[Component2] {
        &self.components
    }

    /// Keep whole components, including their holes and accumulated boundary error.
    pub fn retain_components(&mut self, keep: impl FnMut(&Component2) -> bool) {
        self.cache = Arc::default();
        self.components.retain(keep);
    }

    /// Filled area in square millimetres.
    pub fn area(&self) -> f64 {
        self.contours().map(Contour2::signed_area).sum()
    }

    /// Bounds of the filled region.
    pub fn bounds(&self) -> Aabb2 {
        *self.cache.bounds.get_or_init(|| {
            self.components
                .iter()
                .fold(Aabb2::empty(), |b, c| b.union(&c.outer.bounds()))
        })
    }

    /// Accumulated approximation of the boundary.
    pub fn approximation(&self) -> Approximation {
        self.approximation
    }

    /// Classifies a point with a nonnegative boundary tolerance in millimetres.
    /// Invalid tolerances select a zero-width boundary band.
    pub fn contains(&self, p: Point2, tol: f64) -> Containment {
        let clearance = self.signed_clearance(p);
        let band = if tol.is_finite() { tol.max(0.0) } else { 0.0 };
        if clearance.abs() <= band {
            Containment::OnBoundary
        } else if clearance > 0.0 {
            Containment::Inside
        } else {
            Containment::Outside
        }
    }

    /// Euclidean distance to the nearest boundary, positive in filled area.
    /// Empty regions and nonfinite query points return negative infinity.
    pub fn signed_clearance(&self, p: Point2) -> f64 {
        self.clearance_and_component(p).0
    }

    /// Signed clearance clamped to the given positive distance in either direction.
    /// An invalid limit selects the ordinary clearance query.
    pub fn signed_clearance_within(&self, p: Point2, limit: f64) -> f64 {
        if !limit.is_finite() || limit <= 0.0 {
            return self.signed_clearance(p);
        }
        self.clearance_within(p, limit).0
    }

    /// Normalized intervals of a line or arc that lie in the filled region.
    /// Boundary points are included, with analytic line and circle intersections.
    pub fn segment_intervals(&self, segment: Seg2) -> Result<Vec<std::ops::Range<f64>>> {
        Ok(super::edges::ClearancePartition::new(self)
            .closed_intervals(segment)?
            .into_iter()
            .filter_map(|(interval, outside)| (!outside).then_some(interval))
            .collect())
    }

    /// Returns the index of the filled component containing a point beyond
    /// the requested boundary band and the accumulated approximation.
    /// Component indices refer to [Self::components].
    pub fn interior_component(&self, p: Point2, tol: f64) -> Option<usize> {
        if !tol.is_finite() || tol < 0.0 {
            return None;
        }
        let (clearance, component) = self.clearance_and_component(p);
        if clearance > tol + self.approximation.total_error_mm() {
            component
        } else {
            None
        }
    }

    fn clearance_and_component(&self, p: Point2) -> (f64, Option<usize>) {
        self.clearance_within(p, f64::INFINITY)
    }

    fn clearance_within(&self, p: Point2, limit: f64) -> (f64, Option<usize>) {
        if !p.is_finite() {
            return (-limit, None);
        }
        // Keep the original closest-point arithmetic at exponent extremes.
        // The common path can safely evaluate distances at segment granularity.
        if p.abs().max_element() > 1e100 {
            let (distance, component) = self.brute_clearance(p);
            return (distance.clamp(-limit, limit), component);
        }
        self.cache
            .clearance
            .get_or_init(|| ClearanceIndex::new(self))
            .clearance_and_component(p, limit)
    }

    fn brute_clearance(&self, p: Point2) -> (f64, Option<usize>) {
        let mut distance = f64::INFINITY;
        let mut label = None;
        for (i, component) in self.components.iter().enumerate() {
            let mut winding = 0;
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                distance = distance.min(norm(contour.closest_point(p) - p));
                winding += contour.winding_number(p);
            }
            if winding > 0 {
                label = Some(i);
            }
        }
        if label.is_some() {
            (distance, label)
        } else {
            (-distance, None)
        }
    }

    pub(super) fn contours(&self) -> impl Iterator<Item = &Contour2> {
        self.components
            .iter()
            .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
    }

    pub(super) fn has_arcs(&self) -> bool {
        self.contours()
            .any(|c| c.segments().iter().any(|s| matches!(s, Seg2::Arc { .. })))
    }
}

#[derive(Clone, Copy)]
struct Edge {
    v: PlineVertex<f64>,
    u: PlineVertex<f64>,
    index: usize,
    bounds: Aabb2,
}

impl Edge {
    fn ends(self) -> [Point2; 2] {
        [
            Point2::new(self.v.x, self.v.y),
            Point2::new(self.u.x, self.u.y),
        ]
    }

    fn contacts(self, other: Self, epsilon: f64) -> Contacts {
        let [a, b] = self.ends();
        let [c, d] = other.ends();
        let endpoints = |p: Point2| {
            [a, b].into_iter().any(|q| norm(p - q) <= epsilon)
                && [c, d].into_iter().any(|q| norm(p - q) <= epsilon)
        };
        let mut hit = Contacts::None;
        let mut add = |endpoint: bool| {
            hit = if endpoint && hit != Contacts::Invalid {
                Contacts::Vertex
            } else {
                Contacts::Invalid
            };
        };
        if self.v.bulge == 0.0 && other.v.bulge == 0.0 {
            let sides = [
                orient(a, b, c),
                orient(a, b, d),
                orient(c, d, a),
                orient(c, d, b),
            ];
            let opposite = |u: f64, v: f64| (u < 0.0 && v > 0.0) || (u > 0.0 && v < 0.0);
            if opposite(sides[0], sides[1]) && opposite(sides[2], sides[3]) {
                return Contacts::Invalid;
            }
            let mut shared = None;
            for (p, u, v, side) in [
                (c, a, b, sides[0]),
                (d, a, b, sides[1]),
                (a, c, d, sides[2]),
                (b, c, d, sides[3]),
            ] {
                if side == 0.0 && p.cmpge(u.min(v)).all() && p.cmple(u.max(v)).all() {
                    if (p != u && p != v) || shared.is_some_and(|old| old != p) {
                        return Contacts::Invalid;
                    }
                    shared = Some(p);
                    add(true);
                }
            }
        } else {
            let mut add_point = |p: cavalier_contours::core::math::Vector2<f64>| {
                add(endpoints(Point2::new(p.x, p.y)));
            };
            match pline_seg_intr(self.v, self.u, other.v, other.u, epsilon) {
                PlineSegIntr::NoIntersect => {}
                PlineSegIntr::TangentIntersect { point } | PlineSegIntr::OneIntersect { point } => {
                    add_point(point);
                }
                PlineSegIntr::TwoIntersects { point1, point2 } => {
                    add_point(point1);
                    add_point(point2);
                }
                PlineSegIntr::OverlappingLines { .. } | PlineSegIntr::OverlappingArcs { .. } => {
                    return Contacts::Invalid;
                }
            }
        }
        hit
    }
}

#[derive(PartialEq, Eq)]
enum Contacts {
    None,
    Vertex,
    Invalid,
}

struct Ring {
    edges: Vec<Edge>,
    topology: BoundsIndex,
    winding: OnceLock<BoundsIndex>,
    bounds: Aabb2,
    area: f64,
    epsilon: f64,
}

impl Ring {
    fn new(contour: &Contour2) -> Result<Self> {
        let vertices = contour.to_bulges();
        let vertex = |[x, y, b]: [f64; 3]| PlineVertex::new(x, y, b);
        let bounds = contour.bounds();
        let epsilon = contour.roundoff();
        let mut edges = Vec::with_capacity(vertices.len());
        for (i, &v) in vertices.iter().enumerate() {
            let u = vertices[(i + 1) % vertices.len()];
            let endpoints = [Point2::new(v[0], v[1]), Point2::new(u[0], u[1])];
            if endpoints[0] == endpoints[1] {
                return Err(Plane2dError::Resolution(
                    "arc subdivision collapsed an edge",
                ));
            }
            let mut edge_bounds = Aabb2::from_points(endpoints);
            // A minor arc lies within its sagitta of the chord. Cavalier
            // treats sufficiently small bulges as lines, regardless of scale.
            let sagitta = norm(endpoints[1] - endpoints[0]) * v[2].abs() * 0.5;
            let scale = endpoints[0].abs().max(endpoints[1].abs()).max_element();
            if vertex(v).bulge_is_zero() && sagitta > 32.0 * f64::EPSILON * scale {
                return Err(Plane2dError::Resolution(
                    "shallow arc exceeds curvature predicate resolution",
                ));
            }
            let pad = sagitta + epsilon;
            edge_bounds.min -= Vec2::splat(pad);
            edge_bounds.max += Vec2::splat(pad);
            edges.push(Edge {
                v: vertex(v),
                u: vertex(u),
                index: i,
                bounds: edge_bounds,
            });
        }
        edges.sort_by(|a, b| {
            a.bounds
                .min
                .x
                .total_cmp(&b.bounds.min.x)
                .then(a.index.cmp(&b.index))
        });
        let topology = BoundsIndex::new(edges.iter().map(|edge| edge.bounds));
        Ok(Self {
            edges,
            topology,
            winding: OnceLock::new(),
            bounds,
            area: contour.signed_area().abs(),
            epsilon,
        })
    }

    fn winding(&self, contour: &Contour2, p: Point2) -> i32 {
        if !self.bounds.contains_point(p) {
            return 0;
        }
        let segments = contour.segments();
        let index = self
            .winding
            .get_or_init(|| BoundsIndex::new(segments.iter().copied().map(segment_bounds)));
        let mut winding = 0;
        index.visit_band(p.y, |i| {
            winding += segments[i].winding(p);
            true
        });
        winding
    }

    fn check(&self, other: &Self, same_ring: bool) -> Result<bool> {
        let epsilon = self.epsilon.max(other.epsilon);
        let mut touching = false;
        for (i, a) in self.edges.iter().enumerate() {
            let valid = other.topology.visit_overlaps(a.bounds, |j| {
                if same_ring && j <= i {
                    return true;
                }
                let b = other.edges[j];
                let d = a.index.abs_diff(b.index);
                let adjacent = d == 1 || d == self.edges.len() - 1;
                match a.contacts(b, epsilon) {
                    Contacts::None => true,
                    Contacts::Vertex if !same_ring => {
                        touching = true;
                        true
                    }
                    Contacts::Vertex if adjacent => true,
                    _ => false,
                }
            });
            if !valid {
                return Err(Plane2dError::Topology(
                    "boundaries intersect, overlap or backtrack",
                ));
            }
        }
        Ok(touching)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn retaining_components_detaches_cached_bounds_and_clearance() {
        let left = Region2::circle(Point2::ZERO, 2.).unwrap();
        let right = Region2::circle(Point2::new(10., 0.), 3.).unwrap();
        let both = Region2::from_contours(
            left.contours().chain(right.contours()).cloned().collect(),
            1e-8,
        )
        .unwrap();
        let mut kept = both.clone();
        assert_eq!(both.bounds().min.x, -2.);
        let before = both.signed_clearance(Point2::ZERO);
        kept.retain_components(|c| c.outer.bounds().min.x > 0.);
        assert_eq!(kept.bounds(), right.bounds());
        assert_eq!(
            kept.signed_clearance(Point2::ZERO),
            right.signed_clearance(Point2::ZERO)
        );
        assert_eq!(both.signed_clearance(Point2::ZERO), before);
        assert_eq!(both.components().len(), 2);
    }

    #[test]
    fn clipped_strokes_end_on_the_boundary_and_can_be_joined_along_it() {
        let land = Region2::rectangle(Point2::new(-3.4, 4.1), Point2::new(83.2, 15.8)).unwrap();
        let start = |y| {
            let line = Seg2::Line {
                from: Point2::new(-28.3, y),
                to: Point2::new(90.1, y),
            };
            let spans = land.segment_intervals(line).unwrap();
            assert_eq!(spans.len(), 1);
            let point = line.point_at(spans[0].start);
            assert!((point.x + 3.4).abs() < 1e-13, "{point:?}");
            point
        };
        let along = Seg2::Line {
            from: start(6.7),
            to: start(7.6),
        };
        assert_eq!(land.segment_intervals(along).unwrap(), vec![0.0..1.0]);

        // A tangent touches the disk at a single point. Clipping must not
        // turn that contact into a finite cutting stroke.
        let disk = Region2::circle(Point2::ZERO, 5.).unwrap();
        let tangent = Seg2::Line {
            from: Point2::new(-10., 5.),
            to: Point2::new(10., 5.),
        };
        assert!(disk.segment_intervals(tangent).unwrap().is_empty());
    }

    #[test]
    fn indexed_clearance_and_labels_match_the_brute_scan_bit_for_bit() {
        let mut contours = Vec::new();
        let dense_outline: Vec<_> = (0..2048)
            .map(|i| {
                let angle = f64::from(i) * TAU / 2048.0;
                [12.0 * angle.cos(), 12.0 * angle.sin(), 0.0]
            })
            .collect();
        contours.push(Contour2::from_bulges(&dense_outline, true, 1e-8).unwrap());
        for (x, y, radius) in [(-5.0, 0.0, 2.0), (2.0, 1.0, 4.0), (2.0, 1.0, 1.5)] {
            let circle = Region2::circle(Point2::new(x, y), radius).unwrap();
            contours.push(circle.components()[0].outer.clone());
        }
        let disjoint = Region2::rectangle(Point2::new(13.0, 0.0), Point2::new(16.0, 3.0)).unwrap();
        contours.push(disjoint.components()[0].outer.clone());
        let region = Region2::from_contours(contours, 1e-8).unwrap();
        let before = serde_json::to_vec(&region).unwrap();

        let check = |point| {
            let (actual, label) = region.clearance_and_component(point);
            let (expected, plain_label) = region.brute_clearance(point);
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "distance at {point:?}"
            );
            assert_eq!(label, plain_label, "component at {point:?}");
            for limit in [0.005_f64, 0.5, 5.0] {
                assert_eq!(
                    region.signed_clearance_within(point, limit).to_bits(),
                    expected.clamp(-limit, limit).to_bits(),
                    "clamped clearance at {point:?} within {limit}"
                );
            }
        };
        for contour in region.contours() {
            // Hit boundaries, tangencies and bounding-box gates exactly.
            for (i, seg) in contour.segments().iter().enumerate().step_by(17) {
                check(seg.from());
                check(seg.point_at(0.5));
                check(seg.to() + Vec2::splat(f64::EPSILON * (i % 17) as f64));
            }
            check(contour.bounds().min);
            check(contour.bounds().max);
        }
        let mut random = 0x7957_95c1_d58a_0b69_u64;
        let mut scalar = || {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            f64::from((random >> 32) as u32) / f64::from(u32::MAX) * 40.0 - 20.0
        };
        for _ in 0..1024 {
            check(Point2::new(scalar(), scalar()));
        }
        check(Point2::splat(f64::MAX));
        assert_eq!(before, serde_json::to_vec(&region).unwrap());
        assert_eq!(region, serde_json::from_slice(&before).unwrap());
    }
}
