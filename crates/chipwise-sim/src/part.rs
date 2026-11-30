//! Spatial queries against the tessellated finished part.

use chipwise_kinematics::{Point, add, cross, dot, norm, scale, sub};

/// The closest point on the tessellation with its caller-supplied face ID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    pub face: usize,
    pub point: Point,
    /// Unit normal oriented by the triangle winding.
    pub normal: Point,
    pub distance: f64,
}

#[derive(Clone, Debug)]
pub struct PartMesh {
    triangles: Vec<Triangle>,
    nodes: Vec<Node>,
}

#[derive(Clone, Debug)]
struct Triangle {
    vertices: [Point; 3],
    bounds: Bounds,
    center: Point,
    face: usize,
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: Point,
    max: Point,
}

#[derive(Clone, Debug)]
struct Node {
    bounds: Bounds,
    contents: Contents,
}

#[derive(Clone, Debug)]
enum Contents {
    Triangles(std::ops::Range<usize>),
    Branch { left: usize, right: usize },
}

impl PartMesh {
    /// Build the BVH from a closed part tessellation in the part frame.
    /// The input triangle indices are used as face IDs.
    pub fn new(positions: Vec<Point>, triangles: Vec<[u32; 3]>) -> Result<Self, String> {
        let face_ids = (0..triangles.len()).collect();
        Self::with_face_ids(positions, triangles, face_ids)
    }

    /// Supply one face ID per triangle, for example to group STEP face tessellation.
    pub fn with_face_ids(
        positions: Vec<Point>,
        triangles: Vec<[u32; 3]>,
        face_ids: Vec<usize>,
    ) -> Result<Self, String> {
        if triangles.len() != face_ids.len() {
            return Err("Part mesh needs a face ID for each triangle".into());
        }
        if positions.iter().flatten().any(|value| !value.is_finite()) {
            return Err("Part mesh coordinates must be finite".into());
        }
        let mut faces = Vec::with_capacity(triangles.len());
        for (indices, face) in triangles.into_iter().zip(face_ids) {
            let points = indices.map(|index| positions.get(index as usize));
            let [Some(&a), Some(&b), Some(&c)] = points else {
                return Err("Part mesh index is out of bounds".into());
            };
            let normal = cross(sub(b, a), sub(c, a));
            if dot(normal, normal) < 1e-24 {
                continue;
            }
            faces.push(Triangle {
                vertices: [a, b, c],
                bounds: Bounds {
                    min: std::array::from_fn(|i| a[i].min(b[i]).min(c[i])),
                    max: std::array::from_fn(|i| a[i].max(b[i]).max(c[i])),
                },
                center: scale(add(add(a, b), c), 1.0 / 3.0),
                face,
            });
        }
        if faces.is_empty() {
            return Err("The part has no usable triangles".into());
        }
        let mut nodes = Vec::new();
        build(&mut faces, 0, &mut nodes);
        Ok(Self {
            triangles: faces,
            nodes,
        })
    }

    /// Signed distance to the mesh, negative inside. A point whose sign
    /// cannot be resolved from the mesh's crossings returns NaN.
    pub fn signed_distance(&self, point: Point) -> f64 {
        let crossings = self.crossings([point[0], point[1]]);
        let sign = match self.contains_with_vertical(point, &crossings) {
            Some(true) => -1.0,
            Some(false) => 1.0,
            None => return f64::NAN,
        };
        sign * self.distance(point)
    }

    pub(crate) fn distance(&self, point: Point) -> f64 {
        let mut best = (f64::INFINITY, 0);
        self.nearest(0, point, &mut best);
        best.0.sqrt()
    }

    /// Distance and face provenance on the nearest triangle.
    pub fn nearest_surface(&self, point: Point) -> Option<SurfaceHit> {
        if !point.into_iter().all(f64::is_finite) {
            return None;
        }
        let mut best = (f64::INFINITY, 0);
        self.nearest(0, point, &mut best);
        let triangle = &self.triangles[best.1];
        let [a, b, c] = triangle.vertices;
        let normal = cross(sub(b, a), sub(c, a));
        Some(SurfaceHit {
            face: triangle.face,
            point: triangle.closest_point(point),
            normal: scale(normal, norm(normal).recip()),
            distance: best.0.sqrt(),
        })
    }

    pub(crate) fn beyond_tolerance(&self, point: Point, tolerance: f64) -> bool {
        !self.any_near(0, point, tolerance * tolerance)
    }

    fn any_near(&self, index: usize, point: Point, maximum: f64) -> bool {
        let node = &self.nodes[index];
        if node.bounds.distance_squared(point) > maximum {
            return false;
        }
        match &node.contents {
            Contents::Triangles(range) => self.triangles[range.clone()].iter().any(|triangle| {
                triangle.bounds.distance_squared(point) <= maximum
                    && triangle.distance_squared(point) <= maximum
            }),
            Contents::Branch { left, right } => {
                self.any_near(*left, point, maximum) || self.any_near(*right, point, maximum)
            }
        }
    }

    pub(crate) fn crossings(&self, xy: [f64; 2]) -> Vec<f64> {
        self.crossings_along(2, xy)
    }

    fn crossings_along(&self, axis: usize, [x, y]: [f64; 2]) -> Vec<f64> {
        let mut hits = Vec::new();
        // Break ties when a ray lies exactly on a mesh edge or vertical face.
        // The perturbation is many orders below the supported stock spacing.
        self.crossings_in(0, axis, [x + 2e-9, y + 3e-9], &mut hits);
        hits.sort_unstable_by(f64::total_cmp);
        hits.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
        hits
    }

    pub(crate) fn contains_with_vertical(&self, point: Point, vertical: &[f64]) -> Option<bool> {
        if let Some(inside) = closed_crossing_parity(vertical, point[2]) {
            return Some(inside);
        }
        // STEP face tessellations may use different chord samples along a
        // shared trim edge. An odd total count on the infinite line detects
        // a crack or overlap instead of letting it flip an entire XY column.
        let x = closed_crossing_parity(&self.crossings_along(0, [point[1], point[2]]), point[0]);
        let y = closed_crossing_parity(&self.crossings_along(1, [point[2], point[0]]), point[1]);
        match (x, y) {
            (Some(x), Some(y)) if x != y => None,
            (x, y) => x.or(y),
        }
    }

    /// Is an exterior point visible along positive and negative Z respectively?
    /// An open tessellation line cannot establish visibility.
    pub(crate) fn vertical_exposure(&self, point: Point) -> Option<[bool; 2]> {
        let side = self.crossings([point[0], point[1]]);
        if closed_crossing_parity(&side, point[2]) != Some(false) {
            return None;
        }
        let below = side.partition_point(|height| *height <= point[2]);
        Some([below == side.len(), below == 0])
    }

    fn nearest(&self, index: usize, point: Point, best: &mut (f64, usize)) {
        let node = &self.nodes[index];
        if node.bounds.distance_squared(point) > best.0 {
            return;
        }
        match &node.contents {
            Contents::Triangles(range) => {
                for i in range.clone() {
                    let triangle = &self.triangles[i];
                    if triangle.bounds.distance_squared(point) <= best.0 {
                        let distance = triangle.distance_squared(point);
                        if distance < best.0
                            || distance == best.0 && triangle.face < self.triangles[best.1].face
                        {
                            *best = (distance, i);
                        }
                    }
                }
            }
            Contents::Branch { left, right } => {
                let distance = |i: usize| self.nodes[i].bounds.distance_squared(point);
                let (near, far) = if distance(*left) <= distance(*right) {
                    (*left, *right)
                } else {
                    (*right, *left)
                };
                self.nearest(near, point, best);
                self.nearest(far, point, best);
            }
        }
    }

    fn crossings_in(&self, index: usize, axis: usize, [x, y]: [f64; 2], hits: &mut Vec<f64>) {
        let node = &self.nodes[index];
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        if x < node.bounds.min[u]
            || x > node.bounds.max[u]
            || y < node.bounds.min[v]
            || y > node.bounds.max[v]
        {
            return;
        }
        match &node.contents {
            Contents::Triangles(range) => {
                for triangle in &self.triangles[range.clone()] {
                    if let Some(z) = triangle.crossing(axis, [x, y]) {
                        hits.push(z);
                    }
                }
            }
            Contents::Branch { left, right } => {
                self.crossings_in(*left, axis, [x, y], hits);
                self.crossings_in(*right, axis, [x, y], hits);
            }
        }
    }
}

impl Bounds {
    fn join(self, other: Bounds) -> Bounds {
        Bounds {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    fn distance_squared(self, p: Point) -> f64 {
        p.into_iter()
            .enumerate()
            .map(|(i, x)| {
                let gap = (self.min[i] - x).max(x - self.max[i]).max(0.0);
                gap * gap
            })
            .sum()
    }
}

impl Triangle {
    fn crossing(&self, axis: usize, [x, y]: [f64; 2]) -> Option<f64> {
        let [a, b, c] = self.vertices;
        let ab = sub(b, a);
        let ac = sub(c, a);
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        let dx = x - a[u];
        let dy = y - a[v];
        let determinant = ab[u] * ac[v] - ac[u] * ab[v];
        if determinant.abs() < 1e-16 {
            return None;
        }
        let s = (dx * ac[v] - dy * ac[u]) / determinant;
        let t = (ab[u] * dy - ab[v] * dx) / determinant;
        (s >= 0.0 && t >= 0.0 && s + t <= 1.0).then_some(a[axis] + s * ab[axis] + t * ac[axis])
    }

    fn distance_squared(&self, p: Point) -> f64 {
        let [a, b, c] = self.vertices;
        let ab = sub(b, a);
        let ac = sub(c, a);
        let bc = sub(c, b);
        let ap = sub(p, a);
        let bp = sub(p, b);
        let cp = sub(p, c);
        let n = cross(ab, ac);
        if dot(cross(ab, ap), n) >= 0.0
            && dot(cross(bc, bp), n) >= 0.0
            && dot(cross(cp, ac), n) >= 0.0
        {
            let h = dot(ap, n);
            return h * h / dot(n, n);
        }
        segment_distance(ap, ab)
            .min(segment_distance(bp, bc))
            .min(segment_distance(cp, scale(ac, -1.0)))
    }

    fn closest_point(&self, p: Point) -> Point {
        let [a, b, c] = self.vertices;
        let ab = sub(b, a);
        let ac = sub(c, a);
        let bc = sub(c, b);
        let ap = sub(p, a);
        let bp = sub(p, b);
        let cp = sub(p, c);
        let n = cross(ab, ac);
        if dot(cross(ab, ap), n) >= 0.0
            && dot(cross(bc, bp), n) >= 0.0
            && dot(cross(cp, ac), n) >= 0.0
        {
            return sub(p, scale(n, dot(ap, n) / dot(n, n)));
        }
        [(a, ap, ab), (b, bp, bc), (c, cp, scale(ac, -1.0))]
            .iter()
            .map(|&(origin, relative, edge)| {
                let f = (dot(relative, edge) / dot(edge, edge)).clamp(0.0, 1.0);
                let displacement = scale(edge, f);
                let delta = sub(relative, displacement);
                (dot(delta, delta), add(origin, displacement))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
            .1
    }
}

fn closed_crossing_parity(crossings: &[f64], coordinate: f64) -> Option<bool> {
    crossings.len().is_multiple_of(2).then(|| {
        (crossings.len() - crossings.partition_point(|height| *height <= coordinate)) % 2 == 1
    })
}

fn segment_distance(relative: Point, edge: Point) -> f64 {
    let f = (dot(relative, edge) / dot(edge, edge)).clamp(0.0, 1.0);
    let delta = sub(relative, scale(edge, f));
    dot(delta, delta)
}

fn build(triangles: &mut [Triangle], first: usize, nodes: &mut Vec<Node>) -> usize {
    let bounds = triangles
        .iter()
        .map(|t| t.bounds)
        .reduce(Bounds::join)
        .unwrap();
    let index = nodes.len();
    nodes.push(Node {
        bounds,
        contents: Contents::Triangles(first..first + triangles.len()),
    });
    if triangles.len() > 8 {
        let axis = (0..3)
            .max_by(|&a, &b| {
                (bounds.max[a] - bounds.min[a]).total_cmp(&(bounds.max[b] - bounds.min[b]))
            })
            .unwrap();
        let middle = triangles.len() / 2;
        triangles.select_nth_unstable_by(middle, |a, b| a.center[axis].total_cmp(&b.center[axis]));
        let (left, right) = triangles.split_at_mut(middle);
        let left = build(left, first, nodes);
        let right = build(right, first + middle, nodes);
        nodes[index].contents = Contents::Branch { left, right };
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_use_closed_surface_and_distances_include_vertical_faces() {
        let points = (0..8)
            .map(|i| [(i & 1) as f64, ((i >> 1) & 1) as f64, ((i >> 2) & 1) as f64])
            .collect();
        let triangles = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ];
        let mesh = PartMesh::new(points, triangles).unwrap();
        assert!((mesh.signed_distance([0.75, 0.5, 0.5]) + 0.25).abs() < 1e-10);
        assert!((mesh.signed_distance([1.25, 0.5, 0.5]) - 0.25).abs() < 1e-10);
        assert!((mesh.signed_distance([2.0, 2.0, 0.5]) - 2.0f64.sqrt()).abs() < 1e-10);
    }

    #[test]
    fn escalates_to_transverse_lines_if_a_trim_gap_leaves_odd_vertical_crossings() {
        let points = (0..8)
            .map(|i| [(i & 1) as f64, ((i >> 1) & 1) as f64, ((i >> 2) & 1) as f64])
            .collect();
        let triangles = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ];
        let mesh = PartMesh::new(points, triangles).unwrap();
        assert_eq!(mesh.crossings([0.25, 0.75]), vec![0.0]);
        assert!((mesh.signed_distance([0.25, 0.75, 0.5]) + 0.25).abs() < 1e-10);
        assert!((mesh.signed_distance([0.25, 0.75, -0.5]) - 0.5).abs() < 1e-10);
    }
}
