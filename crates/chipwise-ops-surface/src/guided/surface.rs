//! Recover contact and normal from an upward drive patch in chart XY.
//! The contact solver still places and checks the actual cutting motion.
use crate::scallop::analytic_normal;
use chipwise_geom::{
    Aabb2, Chart, FaceId, Part, Point2, Point3, PointIn, Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    plane2d::{BooleanOp, BoundsIndex, OffsetOptions, Region2},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Frame = Rigid<Chart, Part>;

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub point: Point3,
    pub normal: Unit3,
}

impl Sample {
    pub fn center(self, r: f64) -> Point3 {
        self.point + self.normal.get() * r
    }
}

#[derive(Clone, Copy)]
struct Triangle {
    xy: [Point2; 3],
    vertices: [u32; 3],
    face: FaceId,
    hint: SurfaceHint,
    normal: Unit3,
}

impl Triangle {
    fn bounds(&self) -> Aabb2 {
        let [a, b, c] = self.xy;
        Aabb2 {
            min: a.min(b).min(c),
            max: a.max(b).max(c),
        }
    }
    fn overlaps(&self, other: &Self) -> bool {
        // All selected triangles are counterclockwise. A shared edge or
        // vertex has a separating line and does not count as overlap.
        let separates = |a: [Point2; 3], b: [Point2; 3]| {
            (0..3).any(|i| {
                let edge = a[(i + 1) % 3] - a[i];
                let limit = 1e-8 * edge.length();
                b.iter().all(|&p| edge.perp_dot(p - a[i]) <= limit)
            })
        };
        !separates(self.xy, other.xy) && !separates(other.xy, self.xy)
    }
}

pub(super) struct Surface<'a> {
    mesh: &'a TriMesh,
    triangles: Vec<Triangle>,
    index: BoundsIndex,
    normals: BTreeMap<(FaceId, u32), Vec3>,
    edge_tol: f64,
}

impl<'a> Surface<'a> {
    pub fn new(
        mesh: &'a TriMesh,
        frame: Frame,
        faces: &[FaceId],
        region: &Region2,
        edge_tol: f64,
        abandoned: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        let mut triangles = Vec::new();
        let mut normals = BTreeMap::new();
        let mut selected: BTreeSet<_> = faces.iter().copied().collect();
        let chart = frame.inverse();
        for face in mesh.faces() {
            if !selected.contains(&face.id) {
                continue;
            }
            for id in mesh
                .face_triangle_ranges(face.id)
                .iter()
                .flat_map(|r| r.clone())
            {
                if id % 512 == 0 && abandoned() {
                    return Err(super::STOP);
                }
                let Some(normal) = mesh.triangle_normal(id) else {
                    continue;
                };
                let vertices = mesh.triangles()[id as usize];
                let p = vertices.map(|v| mesh.vertices()[v as usize]);
                let xy = p.map(|v| chart.apply_point(PointIn::new(v)).into_inner().truncate());
                if (xy[1] - xy[0]).perp_dot(xy[2] - xy[0]) <= 0. {
                    return Err("Choose faces that face the tool throughout or change the index.");
                }
                if face.hint == SurfaceHint::Freeform {
                    // A trim shared by the top and a vertical wall has two
                    // different limiting normals. Blend within one face only.
                    for j in 0..3 {
                        let a = Unit3::new(p[(j + 1) % 3] - p[j]);
                        let b = Unit3::new(p[(j + 2) % 3] - p[j]);
                        if let (Some(a), Some(b)) = (a, b) {
                            *normals.entry((face.id, vertices[j])).or_insert(Vec3::ZERO) +=
                                normal.get() * a.angle_to(&b);
                        }
                    }
                }
                selected.remove(&face.id);
                triangles.push(Triangle {
                    xy,
                    vertices,
                    normal,
                    face: face.id,
                    hint: face.hint,
                });
            }
        }
        if !selected.is_empty() {
            return Err(
                "One or more selected faces have no usable drive mesh. Reimport the part or pick the faces again.",
            );
        }
        if triangles.is_empty() {
            return Err("Select the faces between the two guides.");
        }
        let index = BoundsIndex::new(triangles.iter().map(Triangle::bounds));
        // A union can conceal a second sheet. Check triangle interiors
        // before taking that union, including strips between sampled rows.
        for (i, t) in triangles.iter().enumerate() {
            if i % 512 == 0 && abandoned() {
                return Err(super::STOP);
            }
            if !index.visit_overlaps(t.bounds(), |k| k <= i || !t.overlaps(&triangles[k])) {
                return Err(
                    "Selected faces overlap in the tool view. Choose a single layer of faces or change the index.",
                );
            }
        }
        // Test the entire projected strip, even between adjacent passes.
        // Ignore only a narrow rim where the CAD trim and the mesh differ.
        let options = OffsetOptions::default();
        let domain =
            Region2::from_projected_triangles(triangles.iter().map(|t| t.xy), options.tolerance_mm)
                .map_err(|_| "Cannot resolve the selected faces as an upward surface.")?;
        // A tiny through hole can lie entirely within the allowance for
        // CAD rim chord error. Check topology on the full strip first.
        let supported = region
            .boolean(&domain, BooleanOp::Intersection, options)
            .map_err(|_| "Cannot resolve the continuity of the selected surface.")?
            .region;
        let inner = region
            .offset(-edge_tol, options)
            .map_err(|_| "Cannot resolve the rims of the guided strip.")?
            .region;
        if supported.components().len() != 1
            || supported.components()[0].holes.len() != region.components()[0].holes.len()
            || inner.components().is_empty()
            || inner
                .boolean(&domain, BooleanOp::Difference, options)
                .map_err(|_| "Could not bound the guided strip against the selected faces.")?
                .region
                .area()
                > options.tolerance_mm.powi(2)
        {
            return Err(
                "The strip leaves the selected faces or crosses an opening. Choose a continuous surface or shorter guides.",
            );
        }
        Ok(Self {
            mesh,
            triangles,
            index,
            normals,
            edge_tol,
        })
    }

    pub fn locate(&self, q: Point2) -> Result<Sample, &'static str> {
        let radius = Point2::splat(self.edge_tol);
        let mut hit: Option<(f64, Sample)> = None;
        let mut ambiguous = false;
        self.index.visit_overlaps(
            Aabb2 {
                min: q - radius,
                max: q + radius,
            },
            |i| {
                let tr = self.triangles[i];
                let [a, b, c] = tr.xy;
                let den = (b - a).perp_dot(c - a);
                let b1 = (q - a).perp_dot(c - a) / den;
                let b2 = (b - a).perp_dot(q - a) / den;
                let mut weights = [1. - b1 - b2, b1, b2];
                let mut dist2 = 0.;
                if weights.iter().any(|v| *v < -1e-9) {
                    dist2 = f64::INFINITY;
                    for k in 0..3 {
                        let j = (k + 1) % 3;
                        let d = tr.xy[j] - tr.xy[k];
                        let t = ((q - tr.xy[k]).dot(d) / d.length_squared()).clamp(0., 1.);
                        let s = q.distance_squared(tr.xy[k] + t * d);
                        if s < dist2 {
                            dist2 = s;
                            weights = [0.; 3];
                            weights[k] = 1. - t;
                            weights[j] = t;
                        }
                    }
                }
                if dist2 > self.edge_tol.powi(2) || hit.is_some_and(|(d, _)| dist2 > d) {
                    return true;
                }
                let mut point = Point3::ZERO;
                let mut n = Vec3::ZERO;
                for (v, w) in tr.vertices.into_iter().zip(weights) {
                    point += self.mesh.vertices()[v as usize] * w;
                    if let Some(smooth) = self
                        .normals
                        .get(&(tr.face, v))
                        .and_then(|x| x.try_normalize())
                    {
                        n += smooth * w;
                    }
                }
                let normal = analytic_normal(tr.hint, point, Unit3::new(n).unwrap_or(tr.normal));
                if let Some((0., prior)) = hit
                    && dist2 == 0.
                    && (prior.point.distance(point) > 1e-6
                        || prior.normal.get().dot(normal.get()) < 0.95)
                {
                    ambiguous = true;
                    return false;
                }
                hit = Some((dist2, Sample { point, normal }));
                true
            },
        );
        if ambiguous {
            return Err(
                "Two surfaces disagree along the same projection. Split the selection or change the tool direction.",
            );
        }
        hit.map(|(_, sample)| sample).ok_or(
            "The guide runs off the selected surface. Check both chains and the tool direction.",
        )
    }
}
