//! Clearance certificates for independently moving machine geometry.

use chipwise_cutter::{Assembly, ComponentKind};
use chipwise_geom::{Aabb3, Part, Point3, PointIn, Rigid, TriMesh, Vec3};

use crate::ContactBackend;

use super::{
    narrow::{self, Precision},
    pose_query::validate_pose,
    scene::{BoundaryTriangle, DistanceSource, MeshSource},
    solid::{MAX_COORDINATE, PlacedTool, Prepared, prepare_assembly},
    support::{ContactError, ToolPose, candidate_triangles},
    sweep,
};

/// Indexed geometry of a closed, outward-oriented machine body.
pub struct BodyMesh<'mesh> {
    source: MeshSource<'mesh>,
    probes: Vec<Point3>,
}

impl<'mesh> BodyMesh<'mesh> {
    /// Prepare local geometry for repeated posed clearance checks.
    pub fn new(mesh: &'mesh TriMesh) -> Self {
        Self::with_backend(mesh, ContactBackend::default())
    }

    /// Prepare local geometry with the scene's triangle-candidate backend.
    pub fn with_backend(mesh: &'mesh TriMesh, backend: ContactBackend) -> Self {
        Self {
            source: MeshSource::with_backend(mesh, backend),
            probes: component_probes(mesh),
        }
    }

    /// The prepared boundary and occupancy source in the body frame.
    pub fn source(&self) -> &MeshSource<'mesh> {
        &self.source
    }

    /// The bounds in the body's local frame.
    pub fn bounds(&self) -> Aabb3 {
        self.source.bounds().unwrap_or_else(Aabb3::empty)
    }

    /// Bounds in another frame, enclosing the body after the rigid transform.
    pub fn placed_bounds(&self, body_to_target: &Rigid<Part, Part>) -> Aabb3 {
        transformed_bounds(self.bounds(), body_to_target)
    }

    /// Certify that the body is farther than `threshold_mm` from the source.
    /// To certify a sweep from a pose, include a bound on every body point's
    /// travel in the source frame. A negative answer can also mean that the
    /// numerical or occupancy bounds were inconclusive.
    pub fn clear_of(
        &self,
        source: &dyn DistanceSource,
        body_to_source: &Rigid<Part, Part>,
        threshold_mm: f64,
    ) -> bool {
        let Some(source_bounds) = source.bounds() else {
            return true;
        };
        let bounds = self.bounds();
        let posed = self.placed_bounds(body_to_source);
        let source_to_body = body_to_source.inverse();
        let source_local = transformed_bounds(source_bounds, &source_to_body);
        if !valid_bounds(bounds)
            || !valid_bounds(posed)
            || !valid_bounds(source_bounds)
            || !valid_bounds(source_local)
            || !valid_threshold(threshold_mm)
        {
            return false;
        }
        let pad = roundoff(
            bounds
                .union(&posed)
                .union(&source_local)
                .union(&source_bounds),
        );
        let margin = threshold_mm + pad;
        if boxes_clear(posed, source_bounds, margin) || boxes_clear(bounds, source_local, margin) {
            return true;
        }
        if !self.source.signed_distance_is_lipschitz() {
            return false;
        }

        let source_closed = source.signed_distance_is_lipschitz();
        for &probe in &self.probes {
            let point = mapped(body_to_source, probe);
            // A body vertex close to the source boundary rejects this
            // threshold without collecting triangles for the whole sweep box.
            if (source_closed && source_bounds.contains_point(point) && source.contains(point))
                || source
                    .nearest_boundary(point)
                    .is_some_and(|hit| point.distance(hit.point) <= margin)
            {
                return false;
            }
        }

        let body_bvh = self.source.boundary_bvh().expect("mesh index");
        let mut clear = true;
        let mut candidates = Vec::new();
        let visit = &mut |triangle: BoundaryTriangle| {
            if !clear {
                return;
            }
            let points = triangle.vertices.map(|p| mapped(&source_to_body, p));
            if !points.iter().all(|p| p.is_finite()) {
                clear = false;
                return;
            }
            if source_closed && bounds.contains_point(points[0]) && self.source.contains(points[0])
            {
                clear = false;
                return;
            }
            let aabb = Aabb3::from_points(points);
            candidates.clear();
            clear = candidate_triangles(body_bvh, &aabb.expanded(margin), &mut candidates).is_ok()
                && candidates.iter().all(|&i| {
                    body_bvh
                        .mesh()
                        .triangle(i)
                        .is_some_and(|local| triangles_clear(local, points, margin))
                });
        };
        let search = intersection(posed.expanded(margin), source_bounds);
        if source.boundary_candidates(&search, visit).is_err() || !clear {
            return false;
        }
        source_closed || self.exterior_cover(source, body_to_source, source_local, margin, pad)
    }

    // An open or sampled source may change occupancy without crossing its
    // supplied triangles. Cover the possible overlap with cells whose center
    // proves that the entire cell is exterior to the body or the source.
    fn exterior_cover(
        &self,
        source: &dyn DistanceSource,
        body_to_source: &Rigid<Part, Part>,
        source_local: Aabb3,
        margin: f64,
        pad: f64,
    ) -> bool {
        const MAX_CELLS: usize = 4096;
        let overlap = intersection(self.bounds(), source_local.expanded(margin));
        let mut cells = vec![overlap];
        for _ in 0..MAX_CELLS {
            let Some(cell) = cells.pop() else {
                return true;
            };
            let center = cell.center();
            let radius = cell.extent().length() * 0.5 + pad;
            let point = mapped(body_to_source, center);
            let in_source = source.contains(point);
            if !in_source
                && let Some(hit) = source.nearest_boundary(point)
                && source.outside_radius(point, (point.distance(hit.point) - pad).max(0.0))
                    > radius + margin
            {
                continue;
            }
            let in_body = self.source.contains(center);
            if in_source && in_body {
                return false;
            }
            if !in_body
                && let Some(hit) = self.source.nearest_boundary(center)
                && center.distance(hit.point) > radius + pad
            {
                continue;
            }
            let axis = cell.extent().max_position();
            if center[axis] <= cell.min[axis]
                || center[axis] >= cell.max[axis]
                || radius <= 2.0 * pad
            {
                return false;
            }
            let mut lo = cell;
            let mut hi = cell;
            lo.max[axis] = center[axis];
            hi.min[axis] = center[axis];
            cells.extend([hi, lo]);
        }
        cells.is_empty()
    }
}

/// Prepared complete tool assembly for clearance against machine bodies.
pub struct BodyAssembly {
    solids: Prepared,
    radius: f64,
    backend: ContactBackend,
}

impl BodyAssembly {
    /// Prepare the assembly once for repeated clearance checks.
    pub fn new(assembly: &Assembly) -> Result<Self, ContactError> {
        Self::with_backend(assembly, ContactBackend::default())
    }

    /// Prepare the assembly with the scene's contact backend.
    pub fn with_backend(
        assembly: &Assembly,
        backend: ContactBackend,
    ) -> Result<Self, ContactError> {
        Ok(Self {
            solids: prepare_assembly(assembly)?,
            radius: sweep::radius(assembly.profile()),
            backend,
        })
    }

    /// A radius enclosing the whole assembly about the tool tip in millimetres.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Bounds of the assembly at a pose, in the supplied pose's frame.
    pub fn bounds(&self, pose: ToolPose) -> Aabb3 {
        let axis = pose.axis.get().normalize();
        self.solids
            .full
            .iter()
            .fold(Aabb3::empty(), |bounds, solid| {
                bounds.union(&solid.bounds_at(pose.tip, axis))
            })
    }

    /// Name of a blocked or uncertified assembly component in the source
    /// frame, or None when the complete assembly clears the threshold.
    pub fn blocker(
        &self,
        source: &dyn DistanceSource,
        pose: ToolPose,
        threshold_mm: f64,
    ) -> Option<&'static str> {
        const UNKNOWN: &str = "tool assembly";
        const TOLERANCE: f64 = 0.002;
        if !valid_threshold(threshold_mm) || validate_pose(pose, TOLERANCE).is_err() {
            return Some(UNKNOWN);
        }
        let bounds = source.bounds()?;
        if !valid_bounds(bounds) {
            return Some(UNKNOWN);
        }
        let placed = PlacedTool::new(pose);
        for solid in &self.solids.full {
            let tool_bounds = placed.bounds(solid);
            let pad = roundoff(bounds.union(&tool_bounds));
            let cutoff = threshold_mm + pad;
            if boxes_clear(tool_bounds, bounds, cutoff) {
                continue;
            }
            let precision = Precision {
                tolerance: TOLERANCE,
                cutoff,
                motion: true,
            };
            let Ok(distance) = narrow::query_body_threshold(
                source,
                &placed,
                solid,
                precision,
                self.backend == ContactBackend::Simd,
            ) else {
                return Some(UNKNOWN);
            };
            if distance.lower <= cutoff
                || distance
                    .open_probe
                    .is_some_and(|probe| probe.outside_radius <= cutoff)
            {
                return Some(
                    distance
                        .witness
                        .map_or(UNKNOWN, |(_, (kind, _))| match kind {
                            ComponentKind::Cutter => "cutter",
                            ComponentKind::Neck => "neck",
                            ComponentKind::Shank => "shank",
                            ComponentKind::Holder => "holder",
                            ComponentKind::SpindleNose => "spindle_nose",
                        }),
                );
            }
        }
        None
    }
}

fn mapped(map: &Rigid<Part, Part>, point: Point3) -> Point3 {
    map.apply_point(PointIn::new(point)).into_inner()
}

fn transformed_bounds(bounds: Aabb3, map: &Rigid<Part, Part>) -> Aabb3 {
    if !valid_bounds(bounds) {
        return Aabb3::empty();
    }
    let center = mapped(map, bounds.center());
    let half = bounds.extent() * 0.5;
    let matrix = map.to_matrix();
    let extent = matrix.x_axis.truncate().abs() * half.x
        + matrix.y_axis.truncate().abs() * half.y
        + matrix.z_axis.truncate().abs() * half.z;
    let pad = roundoff(bounds) + 256.0 * f64::EPSILON * (center.abs() + extent).max_element();
    Aabb3 {
        min: center - extent,
        max: center + extent,
    }
    .expanded(pad)
}

fn valid_bounds(bounds: Aabb3) -> bool {
    !bounds.is_empty()
        && bounds.min.abs().max(bounds.max.abs()).max_element() <= MAX_COORDINATE / 4.0
}

fn valid_threshold(threshold: f64) -> bool {
    (0.0..=MAX_COORDINATE / 4.0).contains(&threshold)
}

fn roundoff(bounds: Aabb3) -> f64 {
    256.0 * f64::EPSILON * (1.0 + bounds.min.abs().max(bounds.max.abs()).max_element())
}

fn boxes_clear(a: Aabb3, b: Aabb3, margin: f64) -> bool {
    (a.min - b.max).max(b.min - a.max).max(Vec3::ZERO).length() > margin
}

fn intersection(a: Aabb3, b: Aabb3) -> Aabb3 {
    Aabb3 {
        min: a.min.max(b.min),
        max: a.max.min(b.max),
    }
}

fn component_probes(mesh: &TriMesh) -> Vec<Point3> {
    const UNUSED: usize = usize::MAX;
    let mut roots = vec![UNUSED; mesh.vertices().len()];
    fn root(roots: &mut [usize], mut i: usize) -> usize {
        if roots[i] == UNUSED {
            roots[i] = i;
            return i;
        }
        while roots[i] != i {
            roots[i] = roots[roots[i]];
            i = roots[i];
        }
        i
    }
    for &[a, b, c] in mesh.triangles() {
        let a = root(&mut roots, a as usize);
        let b = root(&mut roots, b as usize);
        let c = root(&mut roots, c as usize);
        roots[b] = a;
        roots[c] = a;
    }
    mesh.vertices()
        .iter()
        .enumerate()
        .filter_map(|(index, &point)| (roots[index] == index).then_some(point))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_4;

    use chipwise_geom::{Unit3, glam::DQuat};

    use super::*;
    use crate::clearance::test_support::{box_mesh, open_tube, with_holder};

    #[test]
    fn posed_meshes_detect_surface_crossing_containment_and_clearance() {
        let large = box_mesh(Point3::splat(-2.0), Point3::splat(2.0));
        let small = box_mesh(Point3::splat(-0.5), Point3::splat(0.5));
        let rotation = DQuat::from_rotation_z(FRAC_PI_4);
        let at = |x| Rigid::from_rotation_translation(rotation, Vec3::X * x).unwrap();
        for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
            let target = BodyMesh::with_backend(&large, backend);
            let body = BodyMesh::with_backend(&small, backend);
            assert_eq!(
                body.source()
                    .boundary_bvh()
                    .unwrap()
                    .simd_candidates_enabled(),
                backend == ContactBackend::Simd
            );
            assert!(!body.clear_of(target.source(), &at(0.0), 0.0));
            assert!(!target.clear_of(body.source(), &at(0.0), 0.0));
            assert!(!body.clear_of(target.source(), &at(2.6), 0.0));

            let x = 2.0 + std::f64::consts::FRAC_1_SQRT_2 + 0.2;
            assert!(body.clear_of(target.source(), &at(x), 0.19));
            assert!(!body.clear_of(target.source(), &at(x), 0.21));
        }
    }

    #[test]
    fn triangle_certificate_handles_coplanar_edges_and_transverse_intersection() {
        let a = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let b = a.map(|point| (Vec3::X + Vec3::Y) * 1.2 - point);
        // Both AABBs overlap. The diagonal edges are the closest features.
        assert!(triangles_clear(a, b, 0.28));
        assert!(!triangles_clear(a, b, 0.29));
        let b = [
            Vec3::new(0.2, 0.2, -2.0),
            Vec3::new(0.2, 0.2, 2.0),
            Vec3::new(0.8, 0.8, 0.5),
        ];
        assert!(!triangles_clear(a, b, 0.0));
    }

    #[test]
    fn open_source_uses_occupancy_even_far_from_a_surface() {
        let tube = open_tube();
        let target = MeshSource::new(&tube);
        let mesh = box_mesh(Point3::splat(-0.1), Point3::splat(0.1));
        let body = BodyMesh::new(&mesh);
        assert!(!target.signed_distance_is_lipschitz());
        assert!(target.contains(Point3::ZERO));
        assert!(!body.clear_of(&target, &Rigid::identity(), 0.0));
        let above = Rigid::from_rotation_translation(DQuat::IDENTITY, 3.0 * Vec3::Z).unwrap();
        assert!(body.clear_of(&target, &above, 0.15));
    }

    #[test]
    fn tool_clearance_reports_the_interfering_assembly_component() {
        let mesh = box_mesh(Vec3::new(2.0, -0.5, 6.5), Vec3::new(4.0, 0.5, 7.5));
        // This box intersects the holder's AABB but clears the round holder.
        let near = box_mesh(Vec3::new(2.3, 2.3, 6.5), Vec3::new(2.5, 2.5, 7.5));
        let pose = ToolPose {
            tip: Point3::ZERO,
            axis: Unit3::Z,
        };
        for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
            let tool = BodyAssembly::with_backend(&with_holder(), backend).unwrap();
            let obstruction = BodyMesh::with_backend(&mesh, backend);
            assert_eq!(
                tool.blocker(obstruction.source(), pose, 0.0),
                Some("holder")
            );
            let near = BodyMesh::with_backend(&near, backend);
            assert_eq!(tool.blocker(near.source(), pose, 0.2), None);
            assert_eq!(tool.blocker(near.source(), pose, 0.3), Some("holder"));
            assert_eq!(
                tool.blocker(
                    obstruction.source(),
                    ToolPose {
                        tip: pose.tip + 20.0 * Vec3::Z,
                        ..pose
                    },
                    0.0
                ),
                None
            );
        }
    }
}

fn triangles_clear(a: [Point3; 3], b: [Point3; 3], margin: f64) -> bool {
    if boxes_clear(Aabb3::from_points(a), Aabb3::from_points(b), margin) {
        return true;
    }
    let origin = a[0];
    let a = a.map(|p| p - origin);
    let b = b.map(|p| p - origin);
    let separates = |direction: Vec3| {
        // Rescale before normalization to preserve small axes from near-parallel
        // edges and avoid overflow on large coordinates. A usable axis is
        // sufficient only if its projected gap pays the full margin.
        let scale = direction.abs().max_element();
        if !scale.is_normal() {
            return false;
        }
        let axis = (direction / scale).normalize();
        let [u, v, w] = a.map(|point| point.dot(axis));
        let [x, y, z] = b.map(|point| point.dot(axis));
        (u.min(v).min(w) - x.max(y).max(z)).max(x.min(y).min(z) - u.max(v).max(w)) > margin
    };
    let edges = |p: [Point3; 3]| {
        [p[1] - p[0], p[2] - p[1], p[0] - p[2]]
            .map(|edge| edge.try_normalize().unwrap_or(Vec3::ZERO))
    };
    let a_edges = edges(a);
    let b_edges = edges(b);
    if separates(a_edges[0].cross(a_edges[1])) || separates(b_edges[0].cross(b_edges[1])) {
        return true;
    }
    if a_edges
        .iter()
        .any(|u| b_edges.iter().any(|v| separates(u.cross(*v))))
    {
        return true;
    }
    // The remaining closest features are vertex/vertex and vertex/edge.
    // These also supply in-plane axes for coplanar triangles.
    a.iter().enumerate().any(|(i, &p)| {
        b.iter().enumerate().any(|(j, &q)| {
            let delta = p - q;
            separates(delta)
                || separates(delta - a_edges[i] * delta.dot(a_edges[i]))
                || separates(delta - b_edges[j] * delta.dot(b_edges[j]))
        })
    })
}
