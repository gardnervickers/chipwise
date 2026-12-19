//! From selected triangles to candidate tool positions on a chart.
//! Target membership still comes from the actual tip or contact witness.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Aabb2, Point2, Point3, TriMesh, Vec3, plane2d::Plane2dError};

use super::mesh_triangles;
use crate::{
    axis::ExplicitAxes,
    chart::{ChartGeometry, StandardChart},
    pattern::GuideFootprint,
    pipeline::{OpInput, PlanEnv, Projection},
};

// A tessellation can duplicate a trim vertex under different indices.
// Only identify coincident coordinates, including the two signed zeros.
fn point_key(point: Point3) -> [u64; 3] {
    point
        .to_array()
        .map(|v| if v == 0.0 { 0 } else { v.to_bits() })
}

pub(super) struct GuideMesh {
    pub triangles: Vec<[Point3; 3]>,
    pub deviation_mm: f64,
}

// Thin triangles on a plane amplify roundoff when normalizing the cross
// product. Compare the resulting tool displacements in mm, and account for
// the largest vertex displacement in the projection's error budget.
struct SupportSnap {
    limit_mm: f64,
    deviation_mm: f64,
}

impl SupportSnap {
    fn new(limit_mm: f64) -> Self {
        Self {
            limit_mm,
            deviation_mm: 0.0,
        }
    }

    fn accept(&mut self, shift: Vec3, representative: Vec3) -> bool {
        let error = shift.distance(representative);
        if error <= self.limit_mm {
            self.deviation_mm = self.deviation_mm.max(error);
            true
        } else {
            false
        }
    }
}

/// An unchanged search can reuse the already projected tip footprint.
pub(super) fn guide_triangles(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    mesh: &TriMesh,
    mut reach: Vec<[Point3; 3]>,
    resolution_mm: f64,
) -> Option<GuideMesh> {
    let guides = job.pattern.guide_footprint();
    if guides == GuideFootprint::Tip {
        return None;
    }
    let search = ContactSearch::new(job, env)?;
    let mut snap = SupportSnap::new(resolution_mm);
    if guides == GuideFootprint::Contact
        && let Some(triangles) = search.translated_faces(mesh, &mut snap)
    {
        return Some(GuideMesh {
            triangles,
            deviation_mm: snap.deviation_mm,
        });
    }
    let base = reach.len();
    let mut snap = SupportSnap::new(resolution_mm);
    search.extend_reach(mesh, &mut reach, &mut snap);
    (reach.len() != base).then_some(GuideMesh {
        triangles: reach,
        deviation_mm: snap.deviation_mm,
    })
}

/// Lateral distance from a contact point to the tool axis for a pass
/// located normal to a plane chart. Other projections do not establish that
/// relation. A contact search can add candidate guides, never admit a cut.
struct ContactSearch {
    axis: Vec3,
    radius: f64,
    corner: f64,
    allowance: f64,
    exact: bool,
}

impl ContactSearch {
    fn new(job: &OpInput<'_>, env: &PlanEnv<'_>) -> Option<Self> {
        let ExplicitAxes::Fixed(axis) = job.policy.explicit_axes() else {
            return None;
        };
        let Some(StandardChart::Plane(_)) = job.chart.standard() else {
            return None;
        };
        match job.projection {
            Projection::ToolAxis | Projection::ChartNormal => {}
            Projection::Fixed(direction) if axis.angle_to(&direction) <= 1e-9 => {}
            _ => return None,
        }
        let normal = job.chart.lift(Point2::ZERO, job.depth).ok()?.normal;
        if axis.angle_to(&normal) > 1e-9 {
            return None;
        }
        Some(Self::for_cutter(
            axis.get(),
            env.assembly.cutter(),
            job.allowance,
        ))
    }

    fn for_cutter(axis: Vec3, cutter: &Cutter, allowance: f64) -> Self {
        let radius = cutter.profile().max_radius();
        let corner = match cutter.shape() {
            CutterShape::Ball { .. } => radius,
            CutterShape::Bull { corner_radius, .. } => *corner_radius,
            // The profile's maximum radius bounds other cutter shapes.
            _ => 0.0,
        };
        Self {
            axis,
            radius,
            corner,
            allowance: allowance.abs(),
            exact: allowance >= 0.0
                && matches!(
                    cutter.shape(),
                    CutterShape::Flat { .. } | CutterShape::Bull { .. } | CutterShape::Ball { .. }
                ),
        }
    }

    fn offset(&self, [a, b, c]: [Point3; 3]) -> Option<Vec3> {
        let normal = (b - a).cross(c - a).try_normalize()?;
        let along = normal.dot(self.axis);
        if along <= UPRIGHT {
            return None;
        }
        let outward = normal - self.axis * along;
        let sine = outward.length();
        if sine <= 1e-10 {
            return Some(Point3::ZERO);
        }
        // For a toroidal corner the centre of the nose circle sits
        // R-r from the axis. Its support adds r sin(slope). Normal
        // stock allowance displaces contact by the same sine factor.
        let radial = self.radius - self.corner + (self.corner + self.allowance) * sine;
        Some(outward * (radial / sine))
    }

    fn supports(&self, mesh: &TriMesh, mut visit: impl FnMut([Point3; 3], Vec3)) {
        for triangle in mesh_triangles(mesh) {
            if let Some(shift) = self.offset(triangle)
                && shift != Point3::ZERO
            {
                visit(triangle, shift);
            }
        }
    }

    // The original projected triangles are already in reach. On each line
    // parallel to a common support shift, only the forward end of each
    // covered interval needs extending. Oppositely oriented edges internal
    // to that patch cannot be such ends. Keep hole rims and steps between
    // different supports, even when they belong to the same CAD face.
    fn extend_reach(&self, mesh: &TriMesh, reach: &mut Vec<[Point3; 3]>, snap: &mut SupportSnap) {
        let mut edges = BTreeSet::new();
        let mut reference = BTreeMap::new();
        for (i, triangle @ [a, b, c]) in mesh_triangles(mesh).enumerate() {
            let Some(shift) = self.offset(triangle) else {
                continue;
            };
            if shift == Point3::ZERO {
                continue;
            }
            let first = *reference.entry(mesh.face_of()[i]).or_insert(shift);
            let shift = if snap.accept(shift, first) {
                first
            } else {
                shift
            };
            for [p, q] in [[a, b], [b, c], [c, a]] {
                edges.insert((point_key(shift), point_key(p), point_key(q)));
            }
        }
        let point = |bits: [u64; 3]| Point3::from_array(bits.map(f64::from_bits));
        for &(delta, from, to) in &edges {
            let (shift, p, q) = (point(delta), point(from), point(to));
            // offset() accepts only forward-facing triangles, so projected
            // interiors lie to the left of each directed edge.
            if (q - p).cross(shift).dot(self.axis) < 0.0 && !edges.contains(&(delta, to, from)) {
                sweep_edge(reach, p, q, shift);
            }
        }
    }

    // With uniform support on each selected patch the complete contact
    // domain, including any holes, is just a translation. Using the
    // original shadow too would roll the nose repeatedly over the same
    // upper rim. Where the support varies across a face or a shared
    // vertex the sweeps must still cover the transition between facets.
    fn translated_faces(&self, mesh: &TriMesh, snap: &mut SupportSnap) -> Option<Vec<[Point3; 3]>> {
        if !self.exact {
            return None;
        }
        let mut shifts = BTreeMap::new();
        let mut vertices = BTreeMap::new();
        let mut result = Vec::with_capacity(mesh.triangles().len());
        let mut changed = false;
        for (i, mut triangle) in mesh_triangles(mesh).enumerate() {
            let shift = self.offset(triangle)?;
            let face_shift = *shifts.entry(mesh.face_of()[i]).or_insert(shift);
            if !snap.accept(shift, face_shift) {
                return None;
            }
            for vertex in &mut triangle {
                // Weld coincident trims to the same position. Compare
                // directly to the raw support so errors cannot accumulate.
                let shared = *vertices.entry(point_key(*vertex)).or_insert(face_shift);
                if !snap.accept(shift, shared) {
                    return None;
                }
                *vertex += shared;
                changed |= shared != Point3::ZERO;
            }
            result.push(triangle);
        }
        changed.then_some(result)
    }
}

/// Include the tool positions needed to touch inclined faces at the edges
/// of a model. Only for an implicit model domain on a fixed, normal axis.
/// Supply the outer and corner radii of the cutting profile in mm. A
/// corner radius of zero gives a conservative bound for an unknown nose.
/// An authored centre limit must retain its own extent.
pub fn model_contact_domain(
    mut domain: Aabb2,
    mesh: &TriMesh,
    frame: chipwise_geom::Rigid<chipwise_geom::Chart, chipwise_geom::Part>,
    radius: f64,
    corner: f64,
    allowance: f64,
) -> Aabb2 {
    use chipwise_geom::{PointIn, Unit3, UnitIn};
    let axis = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner().get();
    let inverse = frame.inverse();
    let search = ContactSearch {
        axis,
        radius,
        corner,
        allowance: allowance.abs(),
        exact: false,
    };
    search.supports(mesh, |triangle, shift| {
        // On a planar facet the support shift is constant, so its three
        // shifted vertices bound every contact on it.
        for p in triangle {
            domain.include_point(
                inverse
                    .apply_point(PointIn::new(p + shift))
                    .into_inner()
                    .truncate(),
            );
        }
    });
    domain
}

// Within about 1° of parallel to the axis a face's own shadow is a sliver.
const UPRIGHT: f64 = 0.02;

fn sweep_edge(swept: &mut Vec<[Point3; 3]>, p: Point3, q: Point3, shift: Vec3) {
    swept.push([p, q, q + shift]);
    swept.push([p, q + shift, p + shift]);
}

/// The target triangles, with each upright one swept across the tool axis
/// by `reach` to either side. An upright face casts no shadow along the
/// axis, yet the tool positions that touch it lie within a radius of it.
pub(super) fn within_reach(
    chart: &dyn ChartGeometry,
    triangles: impl Iterator<Item = [Point3; 3]>,
    reach: f64,
    depth: f64,
) -> Result<Vec<[Point3; 3]>, Plane2dError> {
    let mut swept = Vec::new();
    for triangle @ [a, b, c] in triangles {
        swept.push(triangle);
        let normal = (b - a).cross(c - a);
        let length = normal.length();
        if length <= 0.0 || reach <= 0.0 {
            continue;
        }
        let axis = chart
            .lift(chart.to_chart((a + b + c) / 3.0)?, depth)?
            .normal
            .get();
        let along = normal.dot(axis);
        if along.abs() > UPRIGHT * length {
            continue;
        }
        let Some(out) = (normal - axis * along).try_normalize() else {
            continue;
        };
        for shift in [out * reach, -out * reach] {
            for [p, q] in [[a, b], [b, c], [c, a]] {
                sweep_edge(&mut swept, p, q, shift);
            }
        }
    }
    Ok(swept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chart::PlaneChart, select::projection};
    use chipwise_geom::{FaceId, FaceInfo, Rigid, SurfaceHint, glam::DQuat, plane2d::Region2};

    // Keep independent vertex indices so shared trims must be found from
    // their positions, even when the source is a triangle soup.
    fn patch(cells: impl IntoIterator<Item = ([Point3; 4], u32)>) -> TriMesh {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for ([a, b, c, d], face) in cells {
            for triangle in [[a, b, c], [c, d, a]] {
                let start = vertices.len() as u32;
                vertices.extend(triangle);
                triangles.push([start, start + 1, start + 2]);
                faces.push(FaceId(face));
            }
        }
        let info = faces
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|id| FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            })
            .collect();
        TriMesh::new(vertices, triangles, faces, info, Default::default()).unwrap()
    }

    fn ball() -> ContactSearch {
        let cutter = Cutter::new(CutterShape::Ball { diameter: 5.0 }, 8.0).unwrap();
        ContactSearch::for_cutter(Vec3::Z, &cutter, 0.0)
    }

    fn swept(mesh: &TriMesh) -> (Region2, usize) {
        let mut triangles: Vec<_> = mesh_triangles(mesh).collect();
        let before = triangles.len();
        ball().extend_reach(mesh, &mut triangles, &mut SupportSnap::new(1.0e-8));
        let added = triangles.len() - before;
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
        (
            projection::shadow(&chart, triangles, 0.0, 1e-5)
                .unwrap()
                .region,
            added,
        )
    }

    #[test]
    fn sweeps_follow_exposed_edges_and_hole_rims_independently_of_tessellation() {
        // z = -3x/4. The ball's support is 1.5 mm toward +X.
        // Projected rectangle [0,12] x [0,10], 4 x 4 opening.
        for scale in [1, 3] {
            let mut cells = Vec::new();
            let step = 1.0 / f64::from(scale);
            for i in 0..12 * scale {
                for j in 0..10 * scale {
                    if (4 * scale..8 * scale).contains(&i) && (3 * scale..7 * scale).contains(&j) {
                        continue;
                    }
                    let cell = [[i, j], [i + 1, j], [i + 1, j + 1], [i, j + 1]].map(|[u, v]| {
                        let x = f64::from(u) * step;
                        Point3::new(x, f64::from(v) * step, -0.75 * x)
                    });
                    cells.push((cell, 1));
                }
            }
            let (shape, added) = swept(&patch(cells));
            assert!((shape.area() - (13.5 * 10.0 - 2.5 * 4.0)).abs() < 1e-6);
            assert!(shape.signed_clearance(Point2::new(5.45, 5.0)) > 0.0);
            assert!(shape.signed_clearance(Point2::new(5.55, 5.0)) < 0.0);
            // Every exposed segment contributes two triangles. Refining
            // the interior must not add the diagonals of all its cells.
            assert_eq!(added, (10 + 4) * 2 * scale as usize);
        }
    }

    #[test]
    fn support_normalization_charges_displacement_and_respects_projection_resolution() {
        let point = |x: f64, y: f64| Point3::new(x, y, 0.5 * x + 1e-6 * x.max(0.0));
        for id in [1, 2] {
            let mesh = patch([(-1., 0., 1), (0., 1., id)].map(|(x, y, face)| {
                (
                    [point(x, 0.), point(y, 0.), point(y, 1.), point(x, 1.)],
                    face,
                )
            }));
            let search = ball();
            let raw: Vec<_> = mesh_triangles(&mesh)
                .map(|t| search.offset(t).unwrap())
                .collect();
            let delta = raw[0].distance(raw[2]);
            assert!(delta > 0.0);
            let mut coarse = SupportSnap::new(delta * 1.1);
            let moved = search.translated_faces(&mesh, &mut coarse).unwrap();
            assert_eq!(moved[0][1], moved[2][0]);
            assert!((coarse.deviation_mm - delta).abs() < 1e-12);
            let mut fine = SupportSnap::new(delta * 0.9);
            assert!(search.translated_faces(&mesh, &mut fine).is_none());
        }
    }

    #[test]
    fn opposite_supports_at_a_crease_need_the_shared_edge_in_both_directions() {
        // The normals of a narrow V point over the centre line. Only the
        // common edge reaches the outer 1.5 mm extents of the search.
        for second_face in [1, 2] {
            let strip = |x: f64, y: f64| Point3::new(x, y, 0.75 * x.abs());
            let mesh = patch(
                [(-0.25, 0.0, 1), (0.0, 0.25, second_face)].map(|(x0, x1, id)| {
                    (
                        [strip(x0, 0.), strip(x1, 0.), strip(x1, 1.), strip(x0, 1.)],
                        id,
                    )
                }),
            );
            assert!(
                ball()
                    .translated_faces(&mesh, &mut SupportSnap::new(1.0e-8))
                    .is_none()
            );
            let (shape, _) = swept(&mesh);
            assert!((shape.area() - 3.0).abs() < 1e-8);
            assert!((shape.bounds().min.x + 1.5).abs() < 1e-8);
            assert!((shape.bounds().max.x - 1.5).abs() < 1e-8);
        }
    }
}
