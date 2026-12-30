//! Spatial queries against the tessellated finished part.

use chipwise_geom::array::{Point, add, cross, dot, norm, scale, sub};
use std::sync::{Arc, OnceLock};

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
    // Keep the original faces and their BVH available to a stock seed
    // independently of the caller's mesh handle and the sampled rays.
    triangles: Arc<Vec<Triangle>>,
    nodes: Arc<Vec<Node>>,
    complete: bool,
    pub(crate) closed_surface: Arc<OnceLock<Option<[u8; 32]>>>,
}

#[derive(Clone, Debug)]
struct Triangle {
    vertices: [Point; 3],
    ab: Point,
    ac: Point,
    bc: Point,
    normal: Point,
    normal_squared: f64,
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
        Self::build_until(&positions, &triangles, None, |_| Ok(()), str::to_owned)
    }

    /// Supply one face ID per triangle, for example to group STEP face tessellation.
    pub fn with_face_ids(
        positions: Vec<Point>,
        triangles: Vec<[u32; 3]>,
        face_ids: Vec<usize>,
    ) -> Result<Self, String> {
        Self::build_until(
            &positions,
            &triangles,
            Some(&face_ids),
            |_| Ok(()),
            str::to_owned,
        )
    }

    pub(crate) fn storage_for(count: usize) -> Option<usize> {
        let overhead = 6 * size_of::<usize>()
            + size_of::<Vec<Triangle>>()
            + size_of::<Vec<Node>>()
            + size_of::<OnceLock<Option<[u8; 32]>>>();
        count
            .checked_mul(size_of::<Triangle>())?
            .checked_add(count.div_ceil(2).checked_mul(size_of::<Node>())?)?
            .checked_add(overhead)
    }

    /// Use borrowed triangles so constructing an independently replayable
    /// stock seed does not also copy positions, indices and dummy face IDs.
    pub(crate) fn build_until<E>(
        positions: &[Point],
        triangles: &[[u32; 3]],
        face_ids: Option<&[usize]>,
        mut charge: impl FnMut(usize) -> Result<(), E>,
        invalid: impl Fn(&'static str) -> E,
    ) -> Result<Self, E> {
        if face_ids.is_some_and(|ids| triangles.len() != ids.len()) {
            return Err(invalid("Part mesh needs a face ID for each triangle"));
        }
        for chunk in positions.chunks(256) {
            charge(chunk.len())?;
            if chunk.iter().flatten().any(|value| !value.is_finite()) {
                return Err(invalid("Part mesh coordinates must be finite"));
            }
        }
        let supplied = triangles.len();
        let mut faces = Vec::with_capacity(supplied);
        for (index, indices) in triangles.iter().enumerate() {
            charge(1)?;
            let face = face_ids.map_or(index, |ids| ids[index]);
            let points = indices.map(|index| positions.get(index as usize));
            let [Some(&a), Some(&b), Some(&c)] = points else {
                return Err(invalid("Part mesh index is out of bounds"));
            };
            let ab = sub(b, a);
            let ac = sub(c, a);
            let normal = cross(ab, ac);
            let normal_squared = dot(normal, normal);
            if normal_squared < 1e-24 {
                continue;
            }
            faces.push(Triangle {
                vertices: [a, b, c],
                ab,
                ac,
                bc: sub(c, b),
                normal,
                normal_squared,
                bounds: Bounds {
                    min: std::array::from_fn(|i| a[i].min(b[i]).min(c[i])),
                    max: std::array::from_fn(|i| a[i].max(b[i]).max(c[i])),
                },
                center: scale(add(add(a, b), c), 1.0 / 3.0),
                face,
            });
        }
        if faces.is_empty() {
            return Err(invalid("The part has no usable triangles"));
        }
        // Each non-root leaf has at least four triangles, so a full
        // binary tree uses at most half as many nodes as input faces.
        let mut nodes = Vec::with_capacity(faces.len().div_ceil(2));
        build(&mut faces, 0, &mut nodes, &mut charge)?;
        Ok(Self {
            complete: faces.len() == supplied,
            triangles: Arc::new(faces),
            nodes: Arc::new(nodes),
            closed_surface: Arc::default(),
        })
    }

    /// Geometry, winding, face IDs and triangle tie order for nearest-surface
    /// queries. The BVH splits each triangle range in half until eight or
    /// fewer remain, so its leaf ranges are determined by this ordering.
    pub fn surface_fingerprint(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        if !self.complete {
            // A source with discarded triangles cannot share the initial
            // stock proof of an otherwise identical complete source.
            hash.update(b"incomplete surface");
        }
        for triangle in self.triangles.iter() {
            for coordinate in triangle.vertices.into_iter().flatten() {
                hash.update(coordinate.to_le_bytes());
            }
            hash.update((triangle.face as u64).to_le_bytes());
        }
        hash.finalize().into()
    }

    pub(crate) fn original_faces(&self) -> Option<impl ExactSizeIterator<Item = [Point; 3]> + '_> {
        self.complete
            .then(|| self.triangles.iter().map(|t| t.vertices))
    }

    pub(crate) fn visit_memory(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        let header = 2 * size_of::<usize>();
        visit(
            Arc::as_ptr(&self.triangles) as usize,
            header + size_of::<Vec<Triangle>>() + self.triangles.capacity() * size_of::<Triangle>(),
        );
        visit(
            Arc::as_ptr(&self.nodes) as usize,
            header + size_of::<Vec<Node>>() + self.nodes.capacity() * size_of::<Node>(),
        );
        visit(
            Arc::as_ptr(&self.closed_surface) as usize,
            header + size_of_val(&*self.closed_surface),
        );
    }

    /// Strict box pruning only. The visitor gets each node (including
    /// pruned nodes, to account for traversal), then intersecting leaves.
    pub(crate) fn visit_box<E>(
        &self,
        min: Point,
        max: Point,
        mut visit: impl FnMut(Option<(usize, [Point; 3])>) -> Result<bool, E>,
    ) -> Result<bool, E> {
        fn walk<E>(
            mesh: &PartMesh,
            index: usize,
            min: Point,
            max: Point,
            visit: &mut impl FnMut(Option<(usize, [Point; 3])>) -> Result<bool, E>,
        ) -> Result<bool, E> {
            if !visit(None)? {
                return Ok(false);
            }
            let overlaps = |b: Bounds| (0..3).all(|i| b.max[i] >= min[i] && b.min[i] <= max[i]);
            let node = &mesh.nodes[index];
            if !overlaps(node.bounds) {
                return Ok(true);
            }
            match &node.contents {
                Contents::Triangles(range) => {
                    for i in range.clone() {
                        let face = &mesh.triangles[i];
                        if overlaps(face.bounds) && !visit(Some((i, face.vertices)))? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                &Contents::Branch { left, right } => {
                    Ok(walk(mesh, left, min, max, visit)? && walk(mesh, right, min, max, visit)?)
                }
            }
        }
        walk(self, 0, min, max, &mut visit)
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

    /// Distance from a point to the surface.
    pub fn distance(&self, point: Point) -> f64 {
        let mut best = (f64::INFINITY, 0);
        self.nearest(0, point, &mut best);
        best.0.sqrt()
    }

    /// The same distance and face used by the full surface hit, without
    /// computing a contact point or normal.
    pub fn distance_and_face(&self, point: Point) -> (f64, usize) {
        let mut best = (f64::INFINITY, 0);
        self.nearest(0, point, &mut best);
        (best.0.sqrt(), self.triangles[best.1].face)
    }

    /// Distance and face provenance on the nearest triangle.
    pub fn nearest_surface(&self, point: Point) -> Option<SurfaceHit> {
        if !point.into_iter().all(f64::is_finite) {
            return None;
        }
        let mut best = (f64::INFINITY, 0);
        self.nearest(0, point, &mut best);
        let triangle = &self.triangles[best.1];
        let normal = triangle.normal;
        Some(SurfaceHit {
            face: triangle.face,
            point: triangle.closest_point(point),
            normal: scale(normal, triangle.normal_squared.sqrt().recip()),
            distance: best.0.sqrt(),
        })
    }

    /// Whether no part of the surface lies within `tolerance` of a point.
    pub fn beyond_tolerance(&self, point: Point, tolerance: f64) -> bool {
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

    /// Sorted vertical surface crossings for reusing parity in a column.
    pub fn crossings(&self, xy: [f64; 2]) -> Vec<f64> {
        self.crossings_along(2, xy)
    }

    pub fn bounds(&self) -> (Point, Point) {
        (self.nodes[0].bounds.min, self.nodes[0].bounds.max)
    }

    /// Where the line along `axis` through the two other coordinates
    /// crosses the surface, in order.
    pub fn crossings_along(&self, axis: usize, [x, y]: [f64; 2]) -> Vec<f64> {
        let mut hits = Vec::new();
        // Break ties when a ray lies exactly on a mesh edge or vertical face.
        // The perturbation is many orders below the supported stock spacing.
        self.crossings_in(0, axis, [x + 2e-9, y + 3e-9], &mut hits);
        hits.sort_unstable_by(f64::total_cmp);
        hits.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
        hits
    }

    /// Classify using the supplied vertical crossings at the same XY.
    /// Odd counts use the same orthogonal-ray fallback as signed distance.
    pub fn contains_with_vertical(&self, point: Point, vertical: &[f64]) -> Option<bool> {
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
    pub fn vertical_exposure(&self, point: Point) -> Option<[bool; 2]> {
        let side = self.crossings([point[0], point[1]]);
        if closed_crossing_parity(&side, point[2]) != Some(false) {
            return None;
        }
        let below = side.partition_point(|height| *height <= point[2]);
        Some([below == side.len(), below == 0])
    }

    fn nearest(&self, index: usize, point: Point, best: &mut (f64, usize)) {
        let node = &self.nodes[index];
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
                let left = (*left, self.nodes[*left].bounds.distance_squared(point));
                let right = (*right, self.nodes[*right].bounds.distance_squared(point));
                let (near, far) = if left.1 <= right.1 {
                    (left, right)
                } else {
                    (right, left)
                };
                if near.1.partial_cmp(&best.0) != Some(std::cmp::Ordering::Greater) {
                    self.nearest(near.0, point, best);
                }
                if far.1.partial_cmp(&best.0) != Some(std::cmp::Ordering::Greater) {
                    self.nearest(far.0, point, best);
                }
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
        let [a, ..] = self.vertices;
        let (ab, ac) = (self.ab, self.ac);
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
        let (ab, ac, bc) = (self.ab, self.ac, self.bc);
        let ap = sub(p, a);
        let bp = sub(p, b);
        let cp = sub(p, c);
        let n = self.normal;
        if dot(cross(ab, ap), n) >= 0.0
            && dot(cross(bc, bp), n) >= 0.0
            && dot(cross(cp, ac), n) >= 0.0
        {
            let h = dot(ap, n);
            return h * h / self.normal_squared;
        }
        segment_distance(ap, ab)
            .min(segment_distance(bp, bc))
            .min(segment_distance(cp, scale(ac, -1.0)))
    }

    fn closest_point(&self, p: Point) -> Point {
        let [a, b, c] = self.vertices;
        let (ab, ac, bc) = (self.ab, self.ac, self.bc);
        let ap = sub(p, a);
        let bp = sub(p, b);
        let cp = sub(p, c);
        let n = self.normal;
        if dot(cross(ab, ap), n) >= 0.0
            && dot(cross(bc, bp), n) >= 0.0
            && dot(cross(cp, ac), n) >= 0.0
        {
            return sub(p, scale(n, dot(ap, n) / self.normal_squared));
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

fn build<E>(
    triangles: &mut [Triangle],
    first: usize,
    nodes: &mut Vec<Node>,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<usize, E> {
    charge(triangles.len())?;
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
        let left = build(left, first, nodes, charge)?;
        let right = build(right, first + middle, nodes, charge)?;
        nodes[index].contents = Contents::Branch { left, right };
    }
    Ok(index)
}

/// A reusable incumbent for nearby planning distance queries.
#[derive(Default)]
pub struct SurfaceSeed {
    triangle: Option<usize>,
    candidates: Vec<usize>,
}

/// Additional oriented boxes on the simulator's part BVH. This planning
/// index uses the verifier's exact triangle distance and face tie rule.
pub struct PartSurfaceIndex<'a> {
    mesh: &'a PartMesh,
    oriented: Vec<Option<OrientedBounds>>,
    metrics: Vec<TriangleMetric>,
}

#[derive(Clone, Copy)]
struct OrientedBounds {
    axes: [Point; 3],
    limits: Bounds,
}

struct TriangleMetric {
    ab: Point,
    ac: Point,
    bc: Point,
    normal: Point,
    normal_squared: f64,
    edge_squared: [f64; 3],
}

impl TriangleMetric {
    fn new(triangle: &Triangle) -> Self {
        let [a, b, c] = triangle.vertices;
        let (ab, ac, bc) = (sub(b, a), sub(c, a), sub(c, b));
        let normal = cross(ab, ac);
        Self {
            ab,
            ac,
            bc,
            normal,
            normal_squared: dot(normal, normal),
            edge_squared: [dot(ab, ab), dot(bc, bc), dot(ac, ac)],
        }
    }

    fn distance_squared(&self, triangle: &Triangle, p: Point) -> f64 {
        let [a, b, c] = triangle.vertices;
        let (ap, bp, cp) = (sub(p, a), sub(p, b), sub(p, c));
        if dot(cross(self.ab, ap), self.normal) >= 0.0
            && dot(cross(self.bc, bp), self.normal) >= 0.0
            && dot(cross(cp, self.ac), self.normal) >= 0.0
        {
            let h = dot(ap, self.normal);
            return h * h / self.normal_squared;
        }
        let segment = |relative: Point, edge: Point, length: f64| {
            let f = (dot(relative, edge) / length).clamp(0.0, 1.0);
            let delta = sub(relative, scale(edge, f));
            dot(delta, delta)
        };
        segment(ap, self.ab, self.edge_squared[0])
            .min(segment(bp, self.bc, self.edge_squared[1]))
            .min(segment(cp, scale(self.ac, -1.0), self.edge_squared[2]))
    }
}

impl<'a> PartSurfaceIndex<'a> {
    pub fn new(mesh: &'a PartMesh) -> Self {
        let mut index = Self {
            mesh,
            oriented: vec![None; mesh.nodes.len()],
            metrics: mesh.triangles.iter().map(TriangleMetric::new).collect(),
        };
        index.build_bounds(0);
        index
    }

    fn build_bounds(&mut self, node: usize) -> (std::ops::Range<usize>, usize) {
        let best = |metrics: &[TriangleMetric], i: usize, j: usize| {
            if metrics[i].normal_squared >= metrics[j].normal_squared {
                i
            } else {
                j
            }
        };
        let (range, seed) = match &self.mesh.nodes[node].contents {
            Contents::Triangles(range) => (
                range.clone(),
                range
                    .clone()
                    .reduce(|i, j| best(&self.metrics, i, j))
                    .unwrap_or(range.start),
            ),
            Contents::Branch { left, right } => {
                let (a, n) = self.build_bounds(*left);
                let (b, m) = self.build_bounds(*right);
                (a.start..b.end, best(&self.metrics, n, m))
            }
        };
        let metric = &self.metrics[seed];
        let normal = metric.normal;
        let area = metric.normal_squared;
        if area.is_finite() && area > 0.0 && normal.into_iter().filter(|&v| v != 0.0).count() > 1 {
            let z = scale(normal, 1.0 / area.sqrt());
            let reference = if z[0].abs() < 0.7 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let x = cross(z, reference);
            let x = scale(x, norm(x).recip());
            let y = cross(z, x);
            let axes = [x, y, z];
            let mut limits = Bounds {
                min: [f64::INFINITY; 3],
                max: [f64::NEG_INFINITY; 3],
            };
            let mut magnitude: f64 = 1.0;
            for triangle in &self.mesh.triangles[range.clone()] {
                for point in triangle.vertices {
                    magnitude = magnitude.max(point.into_iter().map(f64::abs).sum());
                    for (i, dir) in axes.into_iter().enumerate() {
                        let x = dot(dir, point);
                        limits.min[i] = limits.min[i].min(x);
                        limits.max[i] = limits.max[i].max(x);
                    }
                }
            }
            let padding = 64.0 * f64::EPSILON * magnitude;
            limits.min = limits.min.map(|x| x - padding);
            limits.max = limits.max.map(|x| x + padding);
            self.oriented[node] = Some(OrientedBounds { axes, limits });
        }
        (range, seed)
    }

    /// Unsigned nearest distance and face. Reuse the seed locally to reduce
    /// search, with a full proof from the node bounds on every query.
    pub fn nearest(&self, point: Point, seed: &mut SurfaceSeed) -> Option<(f64, usize)> {
        if !point.into_iter().all(f64::is_finite) {
            return None;
        }
        let mut best = seed
            .triangle
            .filter(|&i| i < self.metrics.len())
            .map(|i| (self.distance_squared(i, point), i))
            .filter(|(distance, _)| distance.is_finite())
            .unwrap_or((f64::INFINITY, 0));
        let pad = 64.0 * f64::EPSILON * (1.0 + point.into_iter().map(f64::abs).sum::<f64>());
        self.search(0, point, pad, &mut best);
        seed.triangle = Some(best.1);
        Some((best.0.sqrt(), self.mesh.triangles[best.1].face))
    }

    /// Batch nearest queries on an ascending vertical column. Reuses the
    /// same exact triangle metrics and face tie-break as point queries.
    ///
    /// A fixed witness on the incumbent triangle provides an upper distance
    /// over the column. For any candidate primitive, squared distance
    /// minus squared distance to that witness is a concave minimum of
    /// affine functions along the column. A strict lower bound above the
    /// witness at both endpoints proves exclusion over the whole interval.
    pub fn nearest_column(
        &self,
        xy: [f64; 2],
        heights: &[f64],
        seed: &mut SurfaceSeed,
        mut emit: impl FnMut(usize, f64, usize),
    ) {
        let point = |z| [xy[0], xy[1], z];
        let short = if let [first, _, _, .., last] = heights
            && heights.windows(2).all(|pair| pair[0] <= pair[1])
            && xy.into_iter().chain([*first, *last]).all(f64::is_finite)
        {
            let middle = point(first.midpoint(*last));
            if seed.triangle.is_none_or(|i| i >= self.metrics.len()) {
                self.nearest(middle, seed);
            }
            let witness = seed
                .triangle
                .map(|i| self.mesh.triangles[i].closest_point(middle));
            seed.candidates.clear();
            witness.is_some_and(|witness| {
                let endpoints = [point(*first), point(*last)];
                let limits = endpoints.map(|p| {
                    let delta = sub(p, witness);
                    let scale = p.into_iter().chain(witness).map(f64::abs).sum::<f64>();
                    let pad = 256.0 * f64::EPSILON * (1.0 + scale);
                    dot(delta, delta) + pad * (1.0 + norm(delta)) + pad * pad
                });
                self.shortlist(0, endpoints, limits, &mut seed.candidates)
            })
        } else {
            false
        };
        if short && !seed.candidates.is_empty() {
            for (sample, &z) in heights.iter().enumerate() {
                let point = point(z);
                let mut best = (f64::INFINITY, seed.candidates[0]);
                for &index in &seed.candidates {
                    self.consider(index, point, &mut best);
                }
                seed.triangle = Some(best.1);
                emit(sample, best.0.sqrt(), self.mesh.triangles[best.1].face);
            }
        } else {
            for (sample, &z) in heights.iter().enumerate() {
                if let Some((distance, face)) = self.nearest(point(z), seed) {
                    emit(sample, distance, face);
                }
            }
        }
    }

    fn shortlist(
        &self,
        node: usize,
        endpoints: [Point; 2],
        limits: [f64; 2],
        out: &mut Vec<usize>,
    ) -> bool {
        const LIMIT: usize = 24;
        let entry = &self.mesh.nodes[node];
        let [a, b] = endpoints;
        let [da, db] = limits;
        let exterior = |point: Point, limit| {
            entry.bounds.distance_squared(point) > limit
                || self.exceeds_oriented(
                    node,
                    point,
                    limit,
                    64.0 * f64::EPSILON * (1.0 + point.into_iter().map(f64::abs).sum::<f64>()),
                )
        };
        if exterior(a, da) && exterior(b, db) {
            return true;
        }
        match &entry.contents {
            Contents::Triangles(range) => {
                for i in range.clone() {
                    let bounds = self.mesh.triangles[i].bounds;
                    let exceeds = |point, limit| {
                        bounds.distance_squared(point) > limit
                            || self.distance_squared(i, point) > limit
                    };
                    if exceeds(a, da) && exceeds(b, db) {
                        continue;
                    }
                    if out.len() == LIMIT {
                        return false;
                    }
                    out.push(i);
                }
                true
            }
            Contents::Branch { left, right } => {
                self.shortlist(*left, endpoints, limits, out)
                    && self.shortlist(*right, endpoints, limits, out)
            }
        }
    }

    /// Distance to the incumbent triangle bounds the nearest distance from
    /// above. It is useful for rejecting nearby queries at the given tolerance.
    pub fn seed_distance(&self, point: Point, seed: &SurfaceSeed) -> Option<f64> {
        let i = seed.triangle.filter(|&i| i < self.metrics.len())?;
        Some(self.distance_squared(i, point).sqrt())
    }

    fn distance_squared(&self, triangle: usize, point: Point) -> f64 {
        self.metrics[triangle].distance_squared(&self.mesh.triangles[triangle], point)
    }

    fn exceeds_oriented(&self, node: usize, point: Point, maximum: f64, pad: f64) -> bool {
        if let Some(b) = self.oriented[node] {
            let lower: f64 = b
                .axes
                .into_iter()
                .enumerate()
                .map(|(i, axis)| {
                    let v = dot(axis, point);
                    let gap = ((b.limits.min[i] - v).max(v - b.limits.max[i]) - pad).max(0.0);
                    gap * gap
                })
                .sum();
            // The basis is orthonormal up to floating-point rounding.
            lower > maximum * (1.0 + 64.0 * f64::EPSILON)
        } else {
            false
        }
    }

    fn consider(&self, i: usize, point: Point, best: &mut (f64, usize)) {
        let triangle = &self.mesh.triangles[i];
        if (i != best.1 || !best.0.is_finite()) && triangle.bounds.distance_squared(point) <= best.0
        {
            let distance = self.distance_squared(i, point);
            if distance < best.0
                || distance == best.0 && triangle.face < self.mesh.triangles[best.1].face
            {
                *best = (distance, i);
            }
        }
    }

    fn search(&self, node: usize, point: Point, pad: f64, best: &mut (f64, usize)) {
        match &self.mesh.nodes[node].contents {
            Contents::Triangles(range) => {
                for i in range.clone() {
                    self.consider(i, point, best);
                }
            }
            Contents::Branch { left, right } => {
                let a = (*left, self.mesh.nodes[*left].bounds.distance_squared(point));
                let b = (
                    *right,
                    self.mesh.nodes[*right].bounds.distance_squared(point),
                );
                let branches = if a.1 <= b.1 { [a, b] } else { [b, a] };
                for (child, lower) in branches {
                    if lower <= best.0 && !self.exceeds_oriented(child, point, best.0, pad) {
                        self.search(child, point, pad, best);
                    }
                }
            }
        }
    }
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
