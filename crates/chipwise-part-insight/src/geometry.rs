use std::collections::{BTreeSet, HashSet};

use haecceity::geom::{add, cross, dot, norm, scale, sub, unit};
use specify_core::part::LoadedPart;

use crate::model::*;

#[derive(Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
}

impl Bounds {
    fn points(points: impl IntoIterator<Item = Point>) -> Self {
        let mut result = Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for point in points {
            for (axis, coord) in point.into_iter().enumerate() {
                result.min[axis] = result.min[axis].min(coord);
                result.max[axis] = result.max[axis].max(coord);
            }
        }
        result
    }

    fn intersects_ray(self, from: Point, dir: Point, limit: f64) -> bool {
        let mut near: f64 = 0.0;
        let mut far = limit;
        for axis in 0..3 {
            let lo = self.min[axis] - from[axis] - 1e-8;
            let hi = self.max[axis] - from[axis] + 1e-8;
            if dir[axis].abs() < 1e-12 {
                if lo > 0.0 || hi < 0.0 {
                    return false;
                }
                continue;
            }
            let ends = [lo / dir[axis], hi / dir[axis]];
            near = near.max(ends[0].min(ends[1]));
            far = far.min(ends[0].max(ends[1]));
            if near > far {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Triangle {
    pub face: usize,
    points: [Point; 3],
    pub normal: Point,
    area: f64,
}

impl Triangle {
    fn new(face: usize, points: [Point; 3]) -> Option<Self> {
        let cross = cross(sub(points[1], points[0]), sub(points[2], points[0]));
        let area = 0.5 * norm(cross);
        if !area.is_finite() || area <= 1e-12 {
            return None;
        }
        Some(Self {
            face,
            points,
            normal: unit(cross)?,
            area,
        })
    }

    pub(crate) fn center(self) -> Point {
        scale(
            add(add(self.points[0], self.points[1]), self.points[2]),
            1.0 / 3.0,
        )
    }

    fn samples(self) -> [Point; 4] {
        let center = self.center();
        [
            center,
            add(scale(center, 0.55), scale(self.points[0], 0.45)),
            add(scale(center, 0.55), scale(self.points[1], 0.45)),
            add(scale(center, 0.55), scale(self.points[2], 0.45)),
        ]
    }

    fn hit(self, from: Point, direction: Point) -> Option<f64> {
        let a = sub(self.points[1], self.points[0]);
        let b = sub(self.points[2], self.points[0]);
        let p = cross(direction, b);
        let det = dot(a, p);
        if det.abs() < 1e-12 * self.area {
            return None;
        }
        let r = sub(from, self.points[0]);
        let u = dot(r, p) / det;
        let q = cross(r, a);
        let v = dot(direction, q) / det;
        if u < -1e-8 || v < -1e-8 || u + v > 1.0 + 1e-8 {
            return None;
        }
        let t = dot(b, q) / det;
        (t > 1e-8).then_some(t)
    }
}

struct Node {
    bounds: Bounds,
    children: Option<Box<[Node; 2]>>,
    range: std::ops::Range<usize>,
}

impl Node {
    fn build(triangles: &mut [Triangle], start: usize) -> Self {
        let bounds = Bounds::points(triangles.iter().flat_map(|t| t.points));
        let range = start..start + triangles.len();
        let children = if triangles.len() > 12 {
            let extent = sub(bounds.max, bounds.min);
            let axis = (0..3)
                .max_by(|&a, &b| extent[a].total_cmp(&extent[b]))
                .unwrap();
            let mid = triangles.len() / 2;
            triangles
                .select_nth_unstable_by(mid, |a, b| a.center()[axis].total_cmp(&b.center()[axis]));
            let (left, right) = triangles.split_at_mut(mid);
            Some(Box::new([
                Self::build(left, start),
                Self::build(right, start + mid),
            ]))
        } else {
            None
        };
        Self {
            bounds,
            children,
            range,
        }
    }

    fn closest(
        &self,
        triangles: &[Triangle],
        from: Point,
        dir: Point,
        skip: usize,
        best: &mut (f64, Option<Triangle>),
    ) {
        if !self.bounds.intersects_ray(from, dir, best.0) {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.closest(triangles, from, dir, skip, best);
            }
        } else {
            for &t in &triangles[self.range.clone()] {
                if t.face != skip
                    && let Some(distance) = t.hit(from, dir)
                    && distance < best.0
                {
                    *best = (distance, Some(t));
                }
            }
        }
    }

    fn crossing(
        &self,
        triangles: &[Triangle],
        from: Point,
        vector: Point,
        face: usize,
        adjacent: &HashSet<usize>,
    ) -> Option<Triangle> {
        if !self.bounds.intersects_ray(from, vector, 1.0) {
            return None;
        }
        if let Some(children) = &self.children {
            return children
                .iter()
                .find_map(|child| child.crossing(triangles, from, vector, face, adjacent));
        }
        triangles[self.range.clone()].iter().copied().find(|t| {
            t.face != face
                && !adjacent.contains(&t.face)
                && t.hit(from, vector)
                    .is_some_and(|s| (1e-6..1.0 - 1e-6).contains(&s))
        })
    }
}

pub(crate) struct Mesh {
    pub triangles: Vec<Triangle>,
    root: Node,
    pub missing: Vec<usize>,
    pub limited: Vec<usize>,
    epsilon: f64,
}

/// Sample face visibility along the requested approach directions using an existing
/// outward-wound tessellation. Face IDs are indices into `face_triangles`.
///
/// Like the part report's reachability map, this checks zero-radius rays against
/// the part. Fixtures, stock and tool envelopes require separate checks.
pub fn sampled_face_access<const N: usize>(
    face_triangles: &[&[[[f64; 3]; 3]]],
    directions: [Direction; N],
    deflection_mm: f64,
) -> [DirectionCoverage; N] {
    let mut triangles: Vec<_> = face_triangles
        .iter()
        .enumerate()
        .flat_map(|(face, triangles)| {
            triangles
                .iter()
                .filter_map(move |&points| Triangle::new(face, points))
        })
        .collect();
    let root = Node::build(&mut triangles, 0);
    let mesh = Mesh {
        triangles,
        root,
        missing: Vec::new(),
        limited: Vec::new(),
        epsilon: (deflection_mm * 0.05).clamp(0.0001, 0.005),
    };
    let (_, coverage, _) = mesh.direction_coverage(face_triangles.len(), directions);
    coverage
}

impl Mesh {
    pub(crate) fn new(part: &LoadedPart) -> Self {
        let mut triangles = Vec::new();
        let mut missing = Vec::new();
        let mut limited = Vec::new();
        let deflection = specify_core::mesh::deflection(part).clamp(0.001, 0.12);
        for face in 0..part.part.faces.len() {
            let start = triangles.len();
            if let Ok(mesh) = specify_core::mesh::face_mesh(part, face, deflection) {
                if !mesh.converged || mesh.folded_dropped.1 > 0.001 {
                    limited.push(face);
                }
                for indices in mesh.triangles {
                    triangles.extend(Triangle::new(face, indices.map(|i| mesh.points[i])));
                }
            }
            if start == triangles.len() {
                missing.push(face);
            }
        }
        let root = Node::build(&mut triangles, 0);
        Self {
            triangles,
            root,
            missing,
            limited,
            epsilon: (deflection * 0.05).clamp(0.0001, 0.005),
        }
    }

    pub(crate) fn fallback_faces(
        &self,
        part: &haecceity::brep::Part,
    ) -> Vec<crate::features::Face> {
        use haecceity::geom::Surface;

        let mut metrics = vec![(0.0, [0.0; 3]); part.faces.len()];
        for t in &self.triangles {
            metrics[t.face].0 += t.area;
            metrics[t.face].1 = add(metrics[t.face].1, scale(t.center(), t.area));
        }
        part.faces
            .iter()
            .enumerate()
            .map(|(id, face)| {
                let (kind, direction, radius) = match face.surface {
                    Surface::Plane { frame } => (
                        "plane",
                        Some(scale(frame.z, if face.reversed { -1.0 } else { 1.0 })),
                        None,
                    ),
                    Surface::Cylinder { frame, radius } => {
                        ("cylinder", Some(frame.z), Some(radius))
                    }
                    _ => ("other", None, None),
                };
                let (area, moment) = metrics[id];
                let centroid = if area > 0.0 {
                    scale(moment, 1.0 / area)
                } else {
                    part.bounds().centre()
                };
                crate::features::Face {
                    id,
                    kind: kind.into(),
                    direction,
                    radius,
                    area,
                    centroid,
                }
            })
            .collect()
    }

    fn trace(&self, point: Point, dir: Point, skip: usize) -> (f64, Option<Triangle>) {
        let mut best = (f64::INFINITY, None);
        self.root
            .closest(&self.triangles, point, dir, skip, &mut best);
        best
    }

    pub(crate) fn first_crossing(&self, loaded: &LoadedPart) -> Option<Location> {
        let neighbours: Vec<HashSet<_>> = (0..loaded.part.faces.len())
            .map(|face| loaded.part.neighbours(face).into_iter().collect())
            .collect();
        // Check edge segments from each triangle. A proper crossing between two non-adjacent
        // B-rep faces is evidence of a fault; shared trims are excluded to avoid seam noise.
        for triangle in &self.triangles {
            for end in 0..3 {
                let from = triangle.points[end];
                let vector = sub(triangle.points[(end + 1) % 3], from);
                if let Some(other) = self.root.crossing(
                    &self.triangles,
                    from,
                    vector,
                    triangle.face,
                    &neighbours[triangle.face],
                ) {
                    let fraction = other.hit(from, vector).unwrap();
                    return Some(Location::new(
                        add(from, scale(vector, fraction)),
                        vec![triangle.face, other.face],
                    ));
                }
            }
        }
        None
    }

    pub(crate) fn feature_access(&self, feature: &mut Feature, reach: &Reachability) {
        let location = &feature.evidence.location;
        let entry = feature.approach_directions.first().copied();
        feature.approach_directions.retain(|&direction| {
            let coverage = &reach.directions[direction as usize];
            let seen = location.face_ids.iter().any(|id| {
                coverage.reachable_face_ids.contains(id)
                    || coverage.partially_reachable_face_ids.contains(id)
            });
            if !seen {
                return false;
            }
            if feature.kind != FeatureKind::Hole {
                return true;
            }
            let vector = direction.vector();
            let mut mouth = location.xyz_mm;
            // A plain through bore can be drilled from the opposite cylinder end.
            if Some(direction) != entry {
                mouth = add(
                    mouth,
                    scale(vector, feature.dimensions.depth_mm.unwrap_or(0.0)),
                );
            }
            self.trace(add(mouth, scale(vector, self.epsilon)), vector, usize::MAX)
                .1
                .is_none()
        });
    }

    pub(crate) fn reachability(&self, centroids: &[Point], center: Point) -> Reachability {
        let (area, directions, undercuts) =
            self.direction_coverage(centroids.len(), Direction::ALL);
        let undercut_faces = undercuts
            .into_iter()
            .map(|f| Location::new(centroids[f], vec![f]))
            .collect();
        Reachability {
            directions: directions.into(),
            undercut_faces,
            tessellated_area_mm2: rounded(area),
            unevaluated_face_ids: self.missing.clone(),
            evidence: Evidence::new(
                center,
                vec![],
                Confidence::Medium,
                "Four area-weighted ray samples per tessellated triangle in six directions. Tangent wall access assumes side cutting with zero-radius clearance.",
            ),
        }
    }

    fn direction_coverage<const N: usize>(
        &self,
        face_count: usize,
        directions: [Direction; N],
    ) -> (f64, [DirectionCoverage; N], Vec<usize>) {
        let mut face_area = vec![0.0; face_count];
        let mut reachable = vec![[0.0; N]; face_count];
        for triangle in &self.triangles {
            face_area[triangle.face] += triangle.area;
            for (i, direction) in directions.iter().enumerate() {
                let dir = direction.vector();
                if dot(triangle.normal, dir) < -1e-5 {
                    continue;
                }
                let outward = scale(triangle.normal, self.epsilon);
                let clear = triangle
                    .samples()
                    .into_iter()
                    .filter(|&point| {
                        let start = add(point, outward);
                        self.trace(start, dir, usize::MAX).1.is_none()
                    })
                    .count();
                reachable[triangle.face][i] += triangle.area * clear as f64 / 4.0;
            }
        }
        let total: f64 = face_area.iter().sum();
        let coverage = std::array::from_fn(|i| {
            let area = reachable.iter().map(|a| a[i]).sum::<f64>();
            let reachable_face_ids = (0..face_count)
                .filter(|&f| {
                    reachable[f][i] > 0.0 && reachable[f][i] >= face_area[f] * (1.0 - 1e-8)
                })
                .collect();
            let partially_reachable_face_ids = (0..face_count)
                .filter(|&f| reachable[f][i] > 0.0 && reachable[f][i] < face_area[f] * (1.0 - 1e-8))
                .collect();
            DirectionCoverage {
                direction: directions[i],
                reachable_area_mm2: rounded(area),
                reachable_percent: if total > 0.0 {
                    rounded(100.0 * area / total)
                } else {
                    0.0
                },
                reachable_face_ids,
                partially_reachable_face_ids,
            }
        });
        let undercuts = (0..face_count)
            .filter(|&f| face_area[f] > 0.0 && reachable[f].iter().all(|&area| area == 0.0))
            .collect();
        (total, coverage, undercuts)
    }

    pub(crate) fn thickness(&self, floor_faces: &BTreeSet<usize>) -> [Option<Measurement>; 2] {
        let mut candidates: [Option<(f64, Point, Vec<usize>)>; 2] = [None, None];
        for triangle in &self.triangles {
            let floor = floor_faces.contains(&triangle.face);
            let inward = scale(triangle.normal, -1.0);
            for p in triangle.samples() {
                let (distance, target) =
                    self.trace(add(p, scale(inward, self.epsilon)), inward, triangle.face);
                if let Some(target) = target
                    && dot(triangle.normal, target.normal) <= -0.995
                    && {
                        let distance = distance + self.epsilon;
                        distance > self.epsilon * 2.0
                            && candidates[floor as usize].as_ref().is_none_or(|best| {
                                (rounded(distance), p)
                                    .partial_cmp(&(rounded(best.0), best.1))
                                    .unwrap()
                                    .is_lt()
                            })
                    }
                {
                    candidates[floor as usize] =
                        Some((distance + self.epsilon, p, vec![triangle.face, target.face]));
                }
            }
        }
        candidates.map(|hit| {
            hit.map(|(distance, point, faces)| Measurement {
                value_mm: rounded(distance),
                evidence: Evidence::new(
                    point,
                    faces,
                    Confidence::Medium,
                    "Inward normal ray to the first opposing tessellated face; sampled minimum.",
                ),
            })
        })
    }
}
