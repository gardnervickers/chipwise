//! Principal normal curvatures from analytic surfaces or a local mesh patch.

use std::collections::BTreeSet;

use crate::{ClosestHit, Point3, SurfaceHint, TriMesh, Unit3, Vec3};

/// Local surface frame and signed principal curvatures in inverse millimetres.
///
/// Positive curvature is convex when viewed from the normal side. The surface
/// height in this frame is minus half the curvature quadratic to second order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceCurvature {
    normal: Unit3,
    principal: [Unit3; 2],
    curvatures: [f64; 2],
}

impl SurfaceCurvature {
    /// Construct a frame from an oriented normal, first principal direction and
    /// both principal curvatures. Projects the first direction into the tangent
    /// plane and infers the second by the right-hand rule.
    pub fn new(normal: Unit3, first: Unit3, curvatures: [f64; 2]) -> Option<Self> {
        if !curvatures.into_iter().all(f64::is_finite) {
            return None;
        }
        let n = normal.get();
        let first = Unit3::new(n.cross(first.get()).cross(n))?;
        let second = Unit3::new(n.cross(first.get()))?;
        Some(Self {
            normal,
            principal: [first, second],
            curvatures,
        })
    }

    /// Oriented surface normal.
    pub const fn normal(self) -> Unit3 {
        self.normal
    }

    /// The orthonormal principal directions.
    pub const fn principal_directions(self) -> [Unit3; 2] {
        self.principal
    }

    /// Curvatures corresponding to the principal directions.
    pub const fn principal_curvatures(self) -> [f64; 2] {
        self.curvatures
    }

    /// Evaluate the curvature bilinear form on tangent vectors in the part frame.
    pub fn form(self, a: Vec3, b: Vec3) -> f64 {
        let [u, v] = self.principal.map(Unit3::get);
        self.curvatures[0] * a.dot(u) * b.dot(u) + self.curvatures[1] * a.dot(v) * b.dot(v)
    }

    /// Evaluate a regular point of an analytic hint. The point may be displaced
    /// by mesh tessellation. The reference normal selects the side of the surface.
    pub fn analytic(hint: SurfaceHint, point: Point3, reference: Unit3) -> Option<Self> {
        analytic(hint, point, reference).map(|(frame, _)| frame)
    }

    /// Prefer an analytic hint consistent with the hit triangle, otherwise fit
    /// the local shape operator to changes of mesh normals. The hint tolerance
    /// is the maximum deviation in millimetres at the hit and triangle vertices.
    /// Returns `None` for singular or insufficient local geometry.
    pub fn at_hit(mesh: &TriMesh, hit: &ClosestHit, hint_tolerance_mm: f64) -> Option<Self> {
        let reference = mesh.triangle_normal(hit.triangle)?;
        let [a, b, c] = mesh.triangle(hit.triangle)?;
        if let Some(face) = mesh.faces().iter().find(|face| face.id == hit.face)
            && let Some((frame, distance)) = analytic(face.hint, hit.point, reference)
            && distance <= hint_tolerance_mm
            && [a, b, c].into_iter().all(|point| {
                analytic(face.hint, point, reference)
                    .is_some_and(|(_, distance)| distance <= hint_tolerance_mm)
            })
        {
            return Some(frame);
        }
        fit(mesh, hit, reference, [a, b, c])
    }

    fn from_form(normal: Unit3, basis: [Unit3; 2], xx: f64, xy: f64, yy: f64) -> Option<Self> {
        let half_difference = (xx - yy) * 0.5;
        let radius = half_difference.hypot(xy);
        let center = xx.midpoint(yy);
        let angle = 0.5 * xy.atan2(half_difference);
        let (sin, cos) = angle.sin_cos();
        let direction = Unit3::new(cos * basis[0].get() + sin * basis[1].get())?;
        Self::new(normal, direction, [center + radius, center - radius])
    }
}

fn analytic(hint: SurfaceHint, point: Point3, reference: Unit3) -> Option<(SurfaceCurvature, f64)> {
    let radial = |delta: Vec3, axis: Unit3| delta - delta.dot(axis.get()) * axis.get();
    let (normal, direction, mut curvatures, distance) = match hint {
        SurfaceHint::Plane { normal, offset_mm } => (
            normal,
            normal.any_orthonormal_pair().0,
            [0.0; 2],
            (normal.get().dot(point) - offset_mm).abs(),
        ),
        SurfaceHint::Sphere { center, radius_mm } => {
            let r = point - center;
            let normal = Unit3::new(r)?;
            (
                normal,
                normal.any_orthonormal_pair().0,
                [radius_mm.recip(); 2],
                (r.length() - radius_mm).abs(),
            )
        }
        SurfaceHint::Cylinder {
            axis_point,
            axis,
            radius_mm,
        } => {
            let r = radial(point - axis_point, axis);
            (
                Unit3::new(r)?,
                axis,
                [0.0, radius_mm.recip()],
                (r.length() - radius_mm).abs(),
            )
        }
        SurfaceHint::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let delta = point - apex;
            let r = radial(delta, axis);
            let radius = r.length();
            let radial = Unit3::new(r)?.get();
            let (sine, cosine) = half_angle.sin_cos();
            let z = delta.dot(axis.get());
            let along = z * cosine + radius * sine;
            if along <= 0.0 {
                return None;
            }
            (
                Unit3::new(cosine * radial - sine * axis.get())?,
                Unit3::new(cosine * axis.get() + sine * radial)?,
                [0.0, cosine / (along * sine)],
                (radius * cosine - z * sine).abs(),
            )
        }
        SurfaceHint::Torus {
            center,
            axis,
            major_mm,
            minor_mm,
        } => {
            let delta = point - center;
            let r = radial(delta, axis);
            let radial = Unit3::new(r)?.get();
            let meridian = delta - major_mm * radial;
            let normal = Unit3::new(meridian)?;
            let cosine = normal.get().dot(radial);
            (
                normal,
                Unit3::new(axis.get().cross(radial))?,
                [cosine / (major_mm + minor_mm * cosine), minor_mm.recip()],
                (meridian.length() - minor_mm).abs(),
            )
        }
        SurfaceHint::Freeform => return None,
    };
    let alignment = normal.get().dot(reference.get());
    if !distance.is_finite() || alignment.abs() < 0.5 {
        return None;
    }
    let normal = if alignment < 0.0 {
        curvatures = curvatures.map(|curvature| -curvature);
        -normal
    } else {
        normal
    };
    Some((
        SurfaceCurvature::new(normal, direction, curvatures)?,
        distance,
    ))
}

fn fit(
    mesh: &TriMesh,
    hit: &ClosestHit,
    reference: Unit3,
    [a, b, c]: [Point3; 3],
) -> Option<SurfaceCurvature> {
    let triangle = *mesh.triangles().get(hit.triangle as usize)?;
    let normal_at = |vertex: u32| {
        let mut sum = Vec3::ZERO;
        let center = *mesh.vertices().get(vertex as usize)?;
        for &index in mesh.incident_triangles(vertex)? {
            let Some(normal) = mesh.triangle_normal(index) else {
                continue;
            };
            // Keep a crease or back side out of the smoothing neighborhood.
            if reference.get().dot(normal.get()) < 0.819_152_044 {
                continue;
            }
            let tri = mesh.triangles()[index as usize];
            let local = tri.iter().position(|&v| v == vertex)?;
            let [p, q] = [tri[(local + 1) % 3], tri[(local + 2) % 3]]
                .map(|i| mesh.vertices()[i as usize] - center);
            sum += normal.get() * p.angle_between(q);
        }
        Unit3::new(sum)
    };

    let [na, nb, nc] = triangle.map(normal_at).map(|v| v.map(Unit3::get));
    let ab = b - a;
    let ac = c - a;
    let area2 = reference.get().dot(ab.cross(ac));
    if !area2.is_finite() || area2 <= 0.0 {
        return None;
    }
    let relative = hit.point - a;
    let u = reference.get().dot(relative.cross(ac)) / area2;
    let v = reference.get().dot(ab.cross(relative)) / area2;
    let normal = Unit3::new(na? * (1.0 - u - v) + nb? * u + nc? * v)?;
    let (x, y) = normal.any_orthonormal_pair();
    let basis = [x, y];
    let patch: BTreeSet<_> = triangle
        .into_iter()
        .flat_map(|vertex| {
            mesh.incident_triangles(vertex)
                .into_iter()
                .flatten()
                .copied()
        })
        .filter(|&index| {
            mesh.triangle_normal(index)
                .is_some_and(|n| reference.get().dot(n.get()) >= 0.819_152_044)
        })
        .flat_map(|i| {
            let [a, b, c] = mesh.triangles()[i as usize];
            [[a, b], [b, c], [c, a]].map(|mut edge| {
                edge.sort_unstable();
                edge
            })
        })
        .collect();

    // Fit normal variation over edges instead of differences from the anchor
    // normal, so a biased barycentric anchor does not add spurious curvature.
    let normals: std::collections::BTreeMap<_, _> = patch
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|i| normal_at(i).map(|n| (i, n.get())))
        .collect();
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    let (mut ax, mut ay, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0);
    for [a, b] in patch {
        let (Some(na), Some(nb)) = (normals.get(&a), normals.get(&b)) else {
            continue;
        };
        let delta = mesh.vertices()[b as usize] - mesh.vertices()[a as usize];
        let len = delta.length();
        if len == 0.0 || !len.is_finite() {
            continue;
        }
        let [dx, dy] = basis.map(|axis| axis.get().dot(delta / len));
        let [dnx, dny] = basis.map(|axis| axis.get().dot((nb - na) / len));
        xx += dx * dx;
        xy += dx * dy;
        yy += dy * dy;
        ax += dnx * dx;
        ay += dnx * dy;
        bx += dny * dx;
        by += dny * dy;
    }
    let determinant = xx * yy - xy * xy;
    if determinant <= 1.0e-4 * (xx + yy).powi(2) {
        return None;
    }
    SurfaceCurvature::from_form(
        normal,
        basis,
        (ax * yy - ay * xy) / determinant,
        0.5 * ((ay * xx - ax * xy) + (bx * yy - by * xy)) / determinant,
        (by * xx - bx * xy) / determinant,
    )
}
