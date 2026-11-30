use std::{cmp::Ordering, collections::BTreeMap, f64::consts::TAU};

use rayon::prelude::*;
use serde::Serialize;

use crate::{Aabb3, GeomError, Point3, Polyline3, Unit3, Vec3, mesh::FaceId};

use super::Bvh;

/// An ordered path through the mesh's intersection with a plane.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectionLoop {
    /// Path on the section plane. Closed paths repeat their first point.
    pub polyline: Polyline3,
    /// Whether the last segment returns to the path's first point.
    pub closed: bool,
    /// Source face for each consecutive point pair in the path.
    pub faces: Vec<FaceId>,
}

#[derive(Clone, Copy)]
struct Segment {
    points: [Point3; 2],
    triangle: u32,
}

#[derive(Clone, Copy)]
struct Edge {
    ends: [usize; 2],
    triangle: u32,
}

impl Bvh<'_> {
    /// Sections the mesh and orders paths by their lowest source triangle index.
    ///
    /// Distances of at most `tol` mm are snapped to the plane and classified on
    /// its positive side. This gives the negative-side limit at coplanar facets.
    /// Coplanar facets contribute through their incident crossing triangles.
    /// Point tangencies and opposing coincident segments contribute no path.
    /// Each endpoint joins the first existing representative within `tol`
    /// mm, with representatives considered in coordinate order.
    /// For sections of independently tessellated CAD faces, choose `tol` to
    /// cover the kernel's face-seam mismatch. Gaps beyond that tolerance can
    /// leave open paths even when the source CAD solid is closed. In the mold
    /// fixture, exact welding and removal of zero-area triangles leave 1,968
    /// boundary edges. The measured sections from Z = 28 to 34.9 mm have gaps
    /// up to 0.004 mm at tolerances 0 and 0.001 mm and close at 0.005 mm.
    ///
    /// For consistently wound, outward-facing meshes, paths keep material on
    /// the left when viewed from the positive normal side. Outer boundaries
    /// are counterclockwise and holes are clockwise. At junctions with
    /// multiple continuations the directed edges pair in angular order.
    pub fn section_plane(
        &self,
        plane_point: Point3,
        plane_normal: Unit3,
        tol: f64,
    ) -> Result<Vec<SectionLoop>, GeomError> {
        if !plane_point.is_finite() || !tol.is_finite() {
            return Err(GeomError::NonFinite {
                what: "section plane point or tolerance",
            });
        }
        if tol < 0.0 {
            return Err(GeomError::OutOfRange {
                what: "section plane tolerance",
                value: tol,
                min: 0.0,
                max: f64::MAX,
            });
        }

        let normal = plane_normal.get().normalize();
        let mesh = self.mesh();
        let mut candidates = Vec::new();
        self.visit_candidates(
            |bounds| intersects_plane(bounds, plane_point, normal, tol),
            |triangle| candidates.push(triangle),
        );
        candidates.sort_unstable();
        let mut segments = Vec::new();
        for i in candidates {
            if let Some(points) = mesh.triangle(i)
                && mesh.triangle_normal(i).is_some()
                && let Some(points) = section_segment(points, plane_point, normal, tol)?
            {
                segments.push(Segment {
                    points,
                    triangle: i,
                });
            }
        }

        let (points, edges) = weld_segments(&segments, tol);
        let links = link_edges(&points, &edges, normal);
        let mut paths = Vec::new();
        let mut used = vec![false; edges.len()];
        // Open paths start at an unmatched end. Prefer the start from which
        // the source winding can be followed. Remaining edges form cycles.
        for start in [Some(0), Some(1), None] {
            for (i, edge) in edges.iter().enumerate() {
                if used[i] || start.is_some_and(|end| links[i][end].is_some()) {
                    continue;
                }
                let mut lowest = edge.triangle;
                let mut vertices = vec![points[edge.ends[start.unwrap_or(0)]]];
                let mut faces = Vec::new();
                let mut cursor = Some((i, start.unwrap_or(0)));
                while let Some((current, end)) = cursor {
                    if used[current] {
                        break;
                    }
                    used[current] = true;
                    let edge = edges[current];
                    let next = edge.ends[1 - end];
                    lowest = lowest.min(edge.triangle);
                    vertices.push(points[next]);
                    faces.push(mesh.face_of()[edge.triangle as usize]);
                    cursor = links[current][1 - end]
                        .map(|index| (index, usize::from(edges[index].ends[1] == next)));
                }
                let closed = vertices.first() == vertices.last();
                let polyline = Polyline3::new(vertices)?;
                paths.push((
                    lowest,
                    SectionLoop {
                        polyline,
                        closed,
                        faces,
                    },
                ));
            }
        }
        paths.sort_unstable_by_key(|(lowest, _)| *lowest);
        Ok(paths.into_iter().map(|(_, path)| path).collect())
    }

    /// Sections independent planes in input order using the active Rayon pool.
    pub fn section_plane_batch(
        &self,
        planes: &[(Point3, Unit3, f64)],
    ) -> Vec<Result<Vec<SectionLoop>, GeomError>> {
        planes
            .par_iter()
            .map(|&(p, n, tol)| self.section_plane(p, n, tol))
            .collect()
    }
}

fn intersects_plane(bounds: &Aabb3, origin: Point3, normal: Vec3, tol: f64) -> bool {
    let min = Point3::from_array(std::array::from_fn(|axis| {
        if normal[axis] >= 0.0 {
            bounds.min[axis]
        } else {
            bounds.max[axis]
        }
    }));
    let max = Point3::from_array(std::array::from_fn(|axis| {
        if normal[axis] >= 0.0 {
            bounds.max[axis]
        } else {
            bounds.min[axis]
        }
    }));
    let near = (min - origin).dot(normal);
    let far = (max - origin).dot(normal);
    !near.is_finite() || !far.is_finite() || (near < -tol && far >= -tol)
}

fn project(point: Point3, origin: Point3, normal: Vec3) -> Result<Point3, GeomError> {
    let projected = point - normal * (point - origin).dot(normal);
    if projected.is_finite() {
        Ok(projected)
    } else {
        Err(GeomError::NonFinite {
            what: "section plane intersection",
        })
    }
}

fn section_segment(
    points: [Point3; 3],
    origin: Point3,
    normal: Vec3,
    tol: f64,
) -> Result<Option<[Point3; 2]>, GeomError> {
    let distances = points.map(|p| (p - origin).dot(normal));
    if distances.iter().any(|d| !d.is_finite()) {
        return Err(GeomError::NonFinite {
            what: "section plane signed distance",
        });
    }
    let negative = distances.map(|d| d < -tol);
    if negative[0] == negative[1] && negative[1] == negative[2] {
        return Ok(None);
    }

    // From the positive-to-negative crossing toward the negative-to-positive
    // crossing, the intersection is oriented along plane normal × face normal.
    let mut ends = [Point3::ZERO; 2];
    for i in 0..3 {
        let j = (i + 1) % 3;
        if negative[i] == negative[j] {
            continue;
        }
        // Interpolate in sign order, so either triangle incident to an edge
        // calculates the same intersection even when traversing it in reverse.
        let (a, b) = if negative[i] { (i, j) } else { (j, i) };
        let point = if distances[b] <= tol {
            points[b]
        } else {
            let da = -distances[a];
            let db = distances[b];
            let scale = da.max(db);
            let da = da / scale;
            let db = db / scale;
            let total = da + db;
            points[a] * (db / total) + points[b] * (da / total)
        };
        ends[usize::from(negative[i])] = project(point, origin, normal)?;
    }
    Ok(Some(ends))
}

fn weld_segments(segments: &[Segment], tol: f64) -> (Vec<Point3>, Vec<Edge>) {
    let position = |index: usize| segments[index / 2].points[index % 2];
    let mut order: Vec<_> = (0..segments.len() * 2).collect();
    let bounds = Aabb3::from_points(order.iter().map(|&index| position(index)));
    let extent = bounds.extent();
    let axis = (0..3)
        .max_by(|&a, &b| extent[a].total_cmp(&extent[b]))
        .unwrap_or(0);
    order.sort_unstable_by(|&i, &j| {
        let a = position(i);
        let b = position(j);
        (0..3)
            .map(|offset| (axis + offset) % 3)
            .map(|k| a[k].partial_cmp(&b[k]).unwrap_or(Ordering::Equal))
            .find(|&order| order != Ordering::Equal)
            .unwrap_or_else(|| i.cmp(&j))
    });

    let mut points: Vec<Point3> = Vec::new();
    let mut mapped = vec![0; order.len()];
    for index in order {
        let point = position(index);
        let existing = if tol == 0.0 {
            points
                .last()
                .filter(|&&p| p == point)
                .map(|_| points.len() - 1)
        } else {
            let start = points.partition_point(|p| point[axis] - p[axis] > tol);
            points[start..]
                .iter()
                .position(|&p| ((p - point) / tol).length_squared() <= 1.0)
                .map(|index| start + index)
        };
        mapped[index] = existing.unwrap_or_else(|| {
            points.push(point);
            points.len() - 1
        });
    }

    let mut unique = BTreeMap::<[usize; 2], ([usize; 2], [Option<Edge>; 2])>::new();
    for (segment, ends) in segments.iter().zip(mapped.as_chunks::<2>().0) {
        let [a, b] = [ends[0], ends[1]];
        if a == b {
            continue;
        }
        let (counts, first) = unique.entry([a.min(b), a.max(b)]).or_default();
        let direction = usize::from(a > b);
        counts[direction] += 1;
        first[direction].get_or_insert(Edge {
            ends: [a, b],
            triangle: segment.triangle,
        });
    }
    let mut edges: Vec<_> = unique
        .into_values()
        .filter_map(|(counts, first)| match counts[0].cmp(&counts[1]) {
            Ordering::Greater => first[0],
            Ordering::Less => first[1],
            Ordering::Equal => None,
        })
        .collect();
    edges.sort_unstable_by_key(|edge| edge.triangle);
    (points, edges)
}

fn link_edges(points: &[Point3], edges: &[Edge], normal: Vec3) -> Vec<[Option<usize>; 2]> {
    let mut incidence = vec![Vec::new(); points.len()];
    for (i, edge) in edges.iter().enumerate() {
        for (end, &node) in edge.ends.iter().enumerate() {
            incidence[node].push((i, end));
        }
    }

    let mut links = vec![[None; 2]; edges.len()];
    for (node, incident) in incidence.iter().enumerate() {
        if let &[(a, end_a), (b, end_b)] = incident.as_slice() {
            links[a][end_a] = Some(b);
            links[b][end_b] = Some(a);
        } else if incident.len() > 2 {
            let direction = |edge: usize, end: usize| {
                let other = points[edges[edge].ends[1 - end]] - points[node];
                other / other.abs().max_element()
            };
            for &(incoming, _) in incident.iter().filter(|&&(_, end)| end == 1) {
                let back = direction(incoming, 1);
                // Pair the incoming edge with the next clockwise outgoing
                // edge so point-touching material regions stay separate.
                let next = incident
                    .iter()
                    .filter(|&&(i, end)| end == 0 && links[i][0].is_none())
                    .map(|&(i, _)| {
                        let out = direction(i, 0);
                        let angle = normal
                            .dot(out.cross(back))
                            .atan2(out.dot(back))
                            .rem_euclid(TAU);
                        (i, angle)
                    })
                    .min_by(|(a, x), (b, y)| x.total_cmp(y).then_with(|| a.cmp(b)));
                if let Some((outgoing, _)) = next {
                    links[incoming][1] = Some(outgoing);
                    links[outgoing][0] = Some(incoming);
                }
            }
        }
    }
    links
}
