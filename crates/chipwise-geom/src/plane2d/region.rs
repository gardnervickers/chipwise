// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Ported from camlib src/planar.rs, src/planar/components.rs, and src/geometry.rs
// at d05c0df. See LICENSE.camlib.md.

use super::constructed::orient;
use super::contour::{circle_seam, contour_order, norm};
use super::{Approximation, Contour2, Plane2dError, Result, Seg2, check_tolerance};
use crate::{Aabb2, GeomError, Point2, Vec2};
use cavalier_contours::polyline::{PlineSegIntr, PlineVertex, pline_seg_intr};
use serde::{Deserialize, Serialize};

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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RegionData")]
pub struct Region2 {
    components: Vec<Component2>,
    pub(super) approximation: Approximation,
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
        let mut parents = vec![None; contours.len()];
        let mut contacts = Vec::new();
        for (i, a) in topology.iter().enumerate() {
            a.check(a, true)?;
            for (j, b) in topology.iter().enumerate().skip(i + 1) {
                if !a.bounds.intersects(&b.bounds) {
                    continue;
                }
                let touches = a.check(b, false)?;
                let test_inside = |inner: usize, outer: usize| {
                    let candidate = &contours[inner];
                    let container = &contours[outer];
                    let mut samples = candidate.segments().iter().map(|s| s.point_at(0.5));
                    if !touches {
                        return Ok(container.winding_number(candidate.segments()[0].from()) != 0);
                    }
                    let inside = samples
                        .next()
                        .is_some_and(|p| container.winding_number(p) != 0);
                    if samples.any(|p| (container.winding_number(p) != 0) != inside) {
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

    /// Filled area in square millimetres.
    pub fn area(&self) -> f64 {
        self.contours().map(Contour2::signed_area).sum()
    }

    /// Bounds of the filled region.
    pub fn bounds(&self) -> Aabb2 {
        self.components
            .iter()
            .fold(Aabb2::empty(), |b, c| b.union(&c.outer.bounds()))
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
        if !p.is_finite() {
            return (f64::NEG_INFINITY, None);
        }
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
        Ok(Self {
            edges,
            bounds,
            area: contour.signed_area().abs(),
            epsilon,
        })
    }

    fn check(&self, other: &Self, same_ring: bool) -> Result<bool> {
        let epsilon = self.epsilon.max(other.epsilon);
        let mut touching = false;
        let mut start = 0;
        for (i, a) in self.edges.iter().enumerate() {
            if same_ring {
                start = i + 1;
            } else {
                while other
                    .edges
                    .get(start)
                    .is_some_and(|b| b.bounds.max.x < a.bounds.min.x)
                {
                    start += 1;
                }
            }
            for b in other.edges[start..]
                .iter()
                .take_while(|b| b.bounds.min.x <= a.bounds.max.x)
            {
                if a.bounds.intersects(&b.bounds) {
                    let d = a.index.abs_diff(b.index);
                    let adjacent = d == 1 || d == self.edges.len() - 1;
                    match a.contacts(*b, epsilon) {
                        Contacts::None => {}
                        Contacts::Vertex if !same_ring => touching = true,
                        Contacts::Vertex if adjacent => {}
                        _ => {
                            return Err(Plane2dError::Topology(
                                "boundaries intersect, overlap or backtrack",
                            ));
                        }
                    }
                }
            }
        }
        Ok(touching)
    }
}
