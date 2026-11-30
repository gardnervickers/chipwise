//! Projected triangle union for mesh outlines. Consolidate this with the
//! geometry polygon boolean implementation once it can consume triangle soups.

mod exact;

use crate::{Aabb2, GeomError, Point2, Polyline2};
use robust::{Coord, orient2d};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

type Edge = [usize; 2];

pub(super) fn orientation(a: Point2, b: Point2, c: Point2) -> f64 {
    let coord = |p: Point2| Coord { x: p.x, y: p.y };
    orient2d(coord(a), coord(b), coord(c))
}

pub(super) fn union(
    mut vertices: Vec<Point2>,
    triangles: impl IntoIterator<Item = [u32; 3]>,
) -> Result<Vec<Polyline2>, GeomError> {
    if vertices.iter().any(|p| !p.is_finite()) {
        return Err(GeomError::NonFinite {
            what: "mesh silhouette projection",
        });
    }
    let magnitude = vertices
        .iter()
        .map(|p| p.abs().max_element())
        .fold(0.0, f64::max);
    // Normalize by an exact power of two. Intersection comparison uses
    // degree-five expressions in these coordinates. Within this exponent
    // range even products of their least significant bits are representable.
    let exponent = magnitude.log2().floor() as i32;
    let scale = 2.0_f64.powi(exponent.saturating_neg().clamp(-1022, 1022));
    let min_scaled_coordinate = 2.0_f64.powi(-148);
    for vertex in &mut vertices {
        let scaled = *vertex * scale;
        if vertex
            .to_array()
            .into_iter()
            .zip(scaled.to_array())
            .any(|(original, scaled)| original != 0.0 && scaled.abs() < min_scaled_coordinate)
        {
            return Err(GeomError::Degenerate {
                what: "mesh silhouette coordinates with excessive dynamic range",
                value_mm: magnitude,
            });
        }
        *vertex = scaled;
    }

    // Equal projected positions share a vertex, even when another component
    // or layer of the mesh supplies a separate 3D index.
    let mut first_at = BTreeMap::new();
    let projected_indices: Vec<_> = vertices
        .iter()
        .enumerate()
        .map(|(i, &p)| *first_at.entry(point_bits(p)).or_insert(i))
        .collect();

    // In projected CCW winding, every triangle covers the left of each edge.
    // An identical edge with triangles on both sides cannot bound the union.
    // This keeps only boundary and front/back edges in a well-connected mesh.
    let mut incidence = BTreeMap::<Edge, u8>::new();
    let mut projected_triangles = Vec::new();
    for triangle in triangles {
        let mut ids = triangle.map(|vertex| projected_indices[vertex as usize]);
        let [a, b, c] = ids.map(|v| vertices[v]);
        let turn = orientation(a, b, c);
        if turn == 0.0 {
            continue;
        }
        if turn < 0.0 {
            ids.swap(1, 2);
        }
        for [a, b] in triangle_edges(ids) {
            let flag = if a < b { 1 } else { 2 };
            *incidence.entry(sorted_edge([a, b])).or_default() |= flag;
        }
        projected_triangles.push(ProjectedTriangle {
            ids,
            bounds: Aabb2::from_points([a, b, c]),
        });
    }
    if projected_triangles.is_empty() {
        return Ok(Vec::new());
    }

    let covering_triangles = TriangleIndex::new(&mut projected_triangles);
    let mut outline = BTreeSet::new();
    let mut points = Endpoints {
        vertices: &vertices,
        intersections: BTreeMap::new(),
    };
    let mut events = Vec::new();
    for (mut edge, sides) in incidence {
        match sides {
            1 => {}
            2 => edge.swap(0, 1),
            _ => continue,
        }
        let candidate = Candidate::new(edge, &vertices);
        events.clear();
        events.extend(candidate.endpoints().map(|at| Event { at, change: 0 }));
        covering_triangles.overlapping(&candidate.bounds, &mut |triangle| {
            candidate.events(triangle, &mut points, &mut events)
        })?;

        events.sort_unstable_by(|a, b| {
            candidate
                .compare(a.at, b.at, &points)
                .then_with(|| a.at.cmp(&b.at))
        });
        let mut previous = None;
        let mut covering = 0;
        for junction in events.chunk_by(|a, b| candidate.compare(a.at, b.at, &points).is_eq()) {
            // A projected vertex, when present, represents the event exactly.
            let next = junction[0].at;
            if let Some(start) = previous
                && covering == 0
            {
                outline.insert([start, next]);
            }
            previous = Some(next);
            covering += junction.iter().map(|event| event.change).sum::<i64>();
        }
    }

    stitch(outline, &points, scale)
}

fn triangle_edges([a, b, c]: [usize; 3]) -> [Edge; 3] {
    [[a, b], [b, c], [c, a]]
}

fn sorted_edge(mut edge: Edge) -> Edge {
    edge.sort_unstable();
    edge
}

fn point_bits(p: Point2) -> [u64; 2] {
    p.to_array().map(|coordinate| {
        if coordinate == 0.0 {
            0
        } else {
            coordinate.to_bits()
        }
    })
}

#[derive(Clone, Copy)]
struct ProjectedTriangle {
    ids: [usize; 3],
    bounds: Aabb2,
}

struct TriangleIndex<'a> {
    bounds: Aabb2,
    kind: NodeKind<'a>,
}

enum NodeKind<'a> {
    Leaf(&'a [ProjectedTriangle]),
    Branch(Box<[TriangleIndex<'a>; 2]>),
}

impl<'a> TriangleIndex<'a> {
    fn new(triangles: &'a mut [ProjectedTriangle]) -> Self {
        let bounds = triangles
            .iter()
            .fold(Aabb2::empty(), |out, triangle| out.union(&triangle.bounds));
        if triangles.len() <= 12 {
            return Self {
                bounds,
                kind: NodeKind::Leaf(triangles),
            };
        }
        let extent = bounds.extent();
        let axis = usize::from(extent.y > extent.x);
        let mid = triangles.len() / 2;
        triangles.select_nth_unstable_by(mid, |a, b| {
            a.bounds.center()[axis]
                .total_cmp(&b.bounds.center()[axis])
                .then_with(|| a.ids.cmp(&b.ids))
        });
        let (left, right) = triangles.split_at_mut(mid);
        Self {
            bounds,
            kind: NodeKind::Branch(Box::new([Self::new(left), Self::new(right)])),
        }
    }

    fn overlapping(
        &self,
        bounds: &Aabb2,
        visit: &mut impl FnMut(&ProjectedTriangle) -> Result<(), GeomError>,
    ) -> Result<(), GeomError> {
        if !self.bounds.intersects(bounds) {
            return Ok(());
        }
        match &self.kind {
            NodeKind::Leaf(triangles) => {
                for triangle in *triangles {
                    if triangle.bounds.intersects(bounds) {
                        visit(triangle)?;
                    }
                }
            }
            NodeKind::Branch(children) => {
                for child in children.iter() {
                    child.overlapping(bounds, visit)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Endpoint {
    Vertex(usize),
    // The same intersection from either candidate has the same identity.
    Intersection([Edge; 2]),
}

struct Endpoints<'a> {
    vertices: &'a [Point2],
    intersections: BTreeMap<[Edge; 2], exact::Intersection>,
}

impl Endpoints<'_> {
    fn intersect(&mut self, a: Edge, b: Edge) -> Result<Endpoint, GeomError> {
        let mut edges = [sorted_edge(a), sorted_edge(b)];
        edges.sort_unstable();
        if let std::collections::btree_map::Entry::Vacant(entry) = self.intersections.entry(edges) {
            let [a, b] = edges.map(|edge| edge.map(|v| self.vertices[v]));
            let intersection = exact::Intersection::new(a, b).ok_or_else(open_outline)?;
            entry.insert(intersection);
        }
        Ok(Endpoint::Intersection(edges))
    }

    fn compare(&self, a: Endpoint, b: Endpoint, axis: usize) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        match (a, b) {
            (Endpoint::Vertex(a), Endpoint::Vertex(b)) => {
                let a = self.vertices[a][axis];
                let b = self.vertices[b][axis];
                if a == b {
                    Ordering::Equal
                } else {
                    a.total_cmp(&b)
                }
            }
            (Endpoint::Intersection(a), Endpoint::Vertex(b)) => {
                self.intersections[&a].compare_vertex(self.vertices[b], axis)
            }
            (Endpoint::Vertex(a), Endpoint::Intersection(b)) => self.intersections[&b]
                .compare_vertex(self.vertices[a], axis)
                .reverse(),
            (Endpoint::Intersection(a), Endpoint::Intersection(b)) => {
                self.intersections[&a].compare_intersection(&self.intersections[&b], axis)
            }
        }
    }

    fn position(&self, endpoint: Endpoint) -> Point2 {
        match endpoint {
            Endpoint::Vertex(index) => self.vertices[index],
            Endpoint::Intersection(edges) => self.intersections[&edges].position(),
        }
    }
}

struct Event {
    at: Endpoint,
    change: i64,
}

struct Candidate {
    edge: Edge,
    points: [Point2; 2],
    bounds: Aabb2,
    axis: usize,
}

impl Candidate {
    fn new(edge: Edge, vertices: &[Point2]) -> Self {
        let points = edge.map(|v| vertices[v]);
        let delta = (points[1] - points[0]).abs();
        Self {
            edge,
            points,
            bounds: Aabb2::from_points(points),
            axis: usize::from(delta.y > delta.x),
        }
    }

    fn endpoints(&self) -> [Endpoint; 2] {
        self.edge.map(Endpoint::Vertex)
    }

    fn compare(&self, a: Endpoint, b: Endpoint, points: &Endpoints<'_>) -> Ordering {
        let order = points.compare(a, b, self.axis);
        if self.points[0][self.axis] < self.points[1][self.axis] {
            order
        } else {
            order.reverse()
        }
    }

    fn events(
        &self,
        triangle: &ProjectedTriangle,
        vertices: &mut Endpoints<'_>,
        out: &mut Vec<Event>,
    ) -> Result<(), GeomError> {
        let [a, b] = self.points;
        let points = triangle.ids.map(|v| vertices.vertices[v]);
        let sides = points.map(|p| orientation(a, b, p));
        for i in 0..3 {
            // Split collinear overlaps at their vertices before deduplicating
            // the resulting boundary segments.
            if sides[i] == 0.0 && self.bounds.contains_point(points[i]) {
                out.push(Event {
                    at: Endpoint::Vertex(triangle.ids[i]),
                    change: 0,
                });
            }
        }
        if !sides.iter().any(|&side| side < 0.0) {
            return Ok(());
        }

        // Clip against the triangle's three closed half-planes. An interval
        // of positive length is hidden if the triangle covers its right side.
        let mut interval = self.endpoints();
        for [i, j] in triangle_edges([0, 1, 2]) {
            let [c, d] = [points[i], points[j]];
            let before = orientation(c, d, a);
            let after = orientation(c, d, b);
            if before < 0.0 && after < 0.0 {
                return Ok(());
            }
            if (before < 0.0) == (after < 0.0) {
                continue;
            }
            let at = if before == 0.0 {
                self.endpoints()[0]
            } else if after == 0.0 {
                self.endpoints()[1]
            } else if sides[i] == 0.0 {
                Endpoint::Vertex(triangle.ids[i])
            } else if sides[j] == 0.0 {
                Endpoint::Vertex(triangle.ids[j])
            } else {
                vertices.intersect(self.edge, [triangle.ids[i], triangle.ids[j]])?
            };
            let which = usize::from(before >= 0.0);
            let order = self.compare(at, interval[which], vertices);
            let narrows = if which == 0 {
                order.is_gt()
            } else {
                order.is_lt()
            };
            if narrows || (order.is_eq() && at < interval[which]) {
                interval[which] = at;
            }
        }
        if self.compare(interval[0], interval[1], vertices).is_lt() {
            out.push(Event {
                at: interval[0],
                change: 1,
            });
            out.push(Event {
                at: interval[1],
                change: -1,
            });
        }
        Ok(())
    }
}

fn stitch(
    boundary: BTreeSet<[Endpoint; 2]>,
    projected: &Endpoints<'_>,
    scale: f64,
) -> Result<Vec<Polyline2>, GeomError> {
    let mut endpoints: Vec<_> = boundary
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let compare = |a, b| {
        projected
            .compare(a, b, 0)
            .then_with(|| projected.compare(a, b, 1))
    };
    endpoints.sort_unstable_by(|&a, &b| compare(a, b).then_with(|| a.cmp(&b)));

    let mut points = Vec::new();
    let mut remap = BTreeMap::new();
    for junction in endpoints.chunk_by(|&a, &b| compare(a, b).is_eq()) {
        let point = projected.position(junction[0]);
        if !point.is_finite() {
            return Err(GeomError::NonFinite {
                what: "mesh silhouette intersection",
            });
        }
        let id = points.len();
        points.push(point);
        remap.extend(junction.iter().map(|&endpoint| (endpoint, id)));
    }

    let edges: Vec<_> = boundary
        .into_iter()
        .map(|edge| edge.map(|endpoint| remap[&endpoint]))
        .filter(|[a, b]| a != b)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut successors = vec![Vec::new(); points.len()];
    for (index, &[start, _]) in edges.iter().enumerate() {
        successors[start].push(index);
    }
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut current = first;
        let mut ring = vec![points[edges[first][0]] / scale];
        loop {
            let [a, b] = edges[current];
            used[current] = true;
            ring.push(points[b] / scale);
            let next = successors[b]
                .iter()
                .copied()
                .min_by(|&left, &right| {
                    // Keep the same material face on the left at point
                    // contacts by following the first clockwise outgoing ray
                    // from the reverse of the incoming edge.
                    let back = points[a] - points[b];
                    let angle = |edge: usize| {
                        let out = points[edges[edge][1]] - points[b];
                        out.perp_dot(back)
                            .atan2(out.dot(back))
                            .rem_euclid(std::f64::consts::TAU)
                    };
                    angle(left).total_cmp(&angle(right)).then(left.cmp(&right))
                })
                .ok_or_else(open_outline)?;
            if next == first {
                break;
            }
            if used[next] {
                return Err(open_outline());
            }
            current = next;
        }
        if ring.len() < 4 {
            return Err(open_outline());
        }
        loops.push(Polyline2::new(ring)?);
    }
    Ok(loops)
}

fn open_outline() -> GeomError {
    GeomError::Degenerate {
        what: "unresolved mesh silhouette junction",
        value_mm: 0.0,
    }
}
