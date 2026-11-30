//! Spatial queries against the tessellated finished part.

use chipwise_kinematics::{Point, add, cross, dot, scale, sub};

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
    pub fn new(positions: Vec<Point>, triangles: Vec<[u32; 3]>) -> Result<Self, String> {
        if positions.iter().flatten().any(|value| !value.is_finite()) {
            return Err("Part mesh coordinates must be finite".into());
        }
        let mut faces = Vec::with_capacity(triangles.len());
        for indices in triangles {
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

    pub fn signed_distance(&self, point: Point) -> f64 {
        let crossings = self.crossings([point[0], point[1]]);
        let sign = if Self::inside(&crossings, point[2]) {
            -1.0
        } else {
            1.0
        };
        sign * self.distance(point)
    }

    pub(crate) fn distance(&self, point: Point) -> f64 {
        let mut best = f64::INFINITY;
        self.nearest(0, point, &mut best);
        best.sqrt()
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

    pub(crate) fn crossings(&self, [x, y]: [f64; 2]) -> Vec<f64> {
        let mut hits = Vec::new();
        // Break ties when a ray lies exactly on a mesh edge or vertical face.
        // The perturbation is many orders below the supported stock spacing.
        self.crossings_in(0, [x + 2e-9, y + 3e-9], &mut hits);
        hits.sort_unstable_by(f64::total_cmp);
        hits.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
        hits
    }

    pub(crate) fn inside(crossings: &[f64], z: f64) -> bool {
        (crossings.len() - crossings.partition_point(|height| *height <= z)) % 2 == 1
    }

    fn nearest(&self, index: usize, point: Point, best: &mut f64) {
        let node = &self.nodes[index];
        if node.bounds.distance_squared(point) >= *best {
            return;
        }
        match &node.contents {
            Contents::Triangles(range) => {
                for triangle in &self.triangles[range.clone()] {
                    if triangle.bounds.distance_squared(point) < *best {
                        *best = best.min(triangle.distance_squared(point));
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

    fn crossings_in(&self, index: usize, [x, y]: [f64; 2], hits: &mut Vec<f64>) {
        let node = &self.nodes[index];
        if x < node.bounds.min[0]
            || x > node.bounds.max[0]
            || y < node.bounds.min[1]
            || y > node.bounds.max[1]
        {
            return;
        }
        match &node.contents {
            Contents::Triangles(range) => {
                for triangle in &self.triangles[range.clone()] {
                    if let Some(z) = triangle.crossing([x, y]) {
                        hits.push(z);
                    }
                }
            }
            Contents::Branch { left, right } => {
                self.crossings_in(*left, [x, y], hits);
                self.crossings_in(*right, [x, y], hits);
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
    fn crossing(&self, [x, y]: [f64; 2]) -> Option<f64> {
        let [a, b, c] = self.vertices;
        let ab = sub(b, a);
        let ac = sub(c, a);
        let dx = x - a[0];
        let dy = y - a[1];
        let determinant = ab[0] * ac[1] - ac[0] * ab[1];
        if determinant.abs() < 1e-16 {
            return None;
        }
        let u = (dx * ac[1] - dy * ac[0]) / determinant;
        let v = (ab[0] * dy - ab[1] * dx) / determinant;
        (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then_some(a[2] + u * ab[2] + v * ac[2])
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
}
