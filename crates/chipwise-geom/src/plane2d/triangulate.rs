//! Constrained triangulation of a sampled boundary with fixed rim vertices.

use super::{Plane2dError, Result};
use crate::Point2;
use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2 as Site, Triangulation};
use std::collections::VecDeque;

/// Triangulate a simple polygon, returning counterclockwise indices into
/// the supplied rim, without a repeated closing point. No boundary point
/// can move or disappear. Reject crossing or unresolvable edges.
pub fn triangulate_polygon(rim: &[Point2]) -> Result<Vec<[u32; 3]>> {
    triangulate_with_interior(rim, rim.len())
}

/// Triangulate a polygon with extra sites strictly inside it. The first
/// `rim_len` points are the ordered boundary, all indices address `points`.
/// Reject any missing site, including sites on or outside the closing rim.
pub fn triangulate_with_interior(points: &[Point2], rim_len: usize) -> Result<Vec<[u32; 3]>> {
    let n = points.len();
    if rim_len < 3 || rim_len > n || n > u32::MAX as usize || points.iter().any(|p| !p.is_finite())
    {
        return Err(Plane2dError::Topology("invalid polygon vertices"));
    }
    let vertices = points
        .iter()
        .enumerate()
        .map(|(i, p)| Vertex {
            index: i as u32,
            point: *p,
        })
        .collect();
    let segments = (0..rim_len).map(|i| [i, (i + 1) % rim_len]).collect();
    let mut conflict = false;
    let cdt =
        ConstrainedDelaunayTriangulation::<Vertex>::try_bulk_load_cdt(vertices, segments, |_| {
            conflict = true
        })
        .map_err(|_| Plane2dError::Kernel("polygon triangulation"))?;
    if conflict || cdt.num_vertices() != n || cdt.num_constraints() != rim_len {
        return Err(Plane2dError::Topology("polygon boundary"));
    }
    let keep = interior_faces(&cdt)?;
    let triangles: Vec<_> = cdt
        .inner_faces()
        .filter(|f| keep[f.index()])
        .map(|f| f.vertices().map(|v| v.data().index))
        .collect();
    if triangles.len() != rim_len - 2 + (n - rim_len) * 2 {
        return Err(Plane2dError::Topology("incomplete polygon triangulation"));
    }
    Ok(triangles)
}

struct Vertex {
    point: Point2,
    index: u32,
}

impl HasPosition for Vertex {
    type Scalar = f64;
    fn position(&self) -> Site<f64> {
        Site::new(self.point.x, self.point.y)
    }
}

pub(super) fn interior_faces<V: HasPosition<Scalar = f64>>(
    cdt: &ConstrainedDelaunayTriangulation<V>,
) -> Result<Vec<bool>> {
    let mut adjacent = vec![Vec::new(); cdt.num_all_faces()];
    for edge in cdt.undirected_edges() {
        let directed = edge.as_directed();
        let [a, b] = [directed.face().index(), directed.rev().face().index()];
        let constrained = edge.is_constraint_edge();
        adjacent[a].push((b, constrained));
        adjacent[b].push((a, constrained));
    }
    let outer = cdt.outer_face().index();
    let mut interior = vec![None; adjacent.len()];
    interior[outer] = Some(false);
    let mut work = VecDeque::from([(outer, false)]);
    while let Some((a, side)) = work.pop_front() {
        for &(b, across_boundary) in &adjacent[a] {
            let next_side = side ^ across_boundary;
            match interior[b] {
                Some(prior) if prior != next_side => {
                    return Err(Plane2dError::Topology("constrained boundary parity"));
                }
                Some(_) => {}
                None => {
                    interior[b] = Some(next_side);
                    work.push_back((b, next_side));
                }
            }
        }
    }
    Ok(interior
        .into_iter()
        .map(|side| side == Some(true))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interior_sites_must_actually_be_in_the_polygon() {
        let mut points = vec![
            Point2::ZERO,
            Point2::X,
            Point2::ONE,
            Point2::Y,
            Point2::splat(0.5),
        ];
        let cells = triangulate_with_interior(&points, 4).unwrap();
        assert_eq!(cells.len(), 4);
        assert!(cells.iter().all(|f| f.contains(&4)));
        for bad in [Point2::X * 0.5, Point2::ZERO, -Point2::Y] {
            points[4] = bad;
            assert!(triangulate_with_interior(&points, 4).is_err());
        }
    }

    #[test]
    fn uses_every_vertex_of_a_concave_trim_in_either_direction() {
        let mut rim = [
            [0., 0.],
            [1., 0.],
            [2., 0.],
            [2., 1.],
            [1., 1.],
            [1., 3.],
            [0., 3.],
        ]
        .map(Point2::from_array);
        for _ in 0..2 {
            let tri = triangulate_polygon(&rim).unwrap();
            let mut total = 0.;
            for t in tri {
                let [a, b, c] = t.map(|i| rim[i as usize]);
                let area = (b - a).perp_dot(c - a) / 2.;
                assert!(area > 0.);
                total += area;
            }
            assert_eq!(total, 4.);
            rim.reverse();
        }
        rim.swap(0, 3);
        assert!(triangulate_polygon(&rim).is_err());
        assert!(triangulate_polygon(&[Point2::X, Point2::Y, Point2::X]).is_err());
    }
}
