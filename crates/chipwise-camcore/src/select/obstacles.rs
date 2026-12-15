//! Part-frame checks for the three-dimensional avoid zones.

use std::borrow::Cow;

use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactBackend, ContactError, DistanceSource,
    MeshSource, ObstacleKind, PoseCurve, SweepOptions, SweepStatus, ToolPose, clearance, gouge,
    swept_clearance, swept_clearance_batch, swept_gouge, swept_gouge_batch,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Bvh, FaceId, Point3, TriMesh, Vec3, region::restrict_faces};

use super::AvoidGeometry;
use crate::pipeline::{OpInput, PlanError, PlanErrorKind, PlanWork, Stage, stats};

struct AvoidMesh<'a> {
    name: &'a str,
    mesh: Cow<'a, TriMesh>,
    clearance: f64,
    solid: bool,
    retained_flat: bool,
    protected_faces: &'a [FaceId],
}

pub(crate) struct AvoidMeshes<'a>(Vec<AvoidMesh<'a>>);

impl<'a> AvoidMeshes<'a> {
    /// `tolerance_mm` is the operation's error budget: a protected face's
    /// border gives way by that much (see [`inset_border`]).
    pub(crate) fn for_job(
        job: &'a OpInput<'_>,
        part: &TriMesh,
        stage: Stage,
        tolerance_mm: f64,
    ) -> Result<Option<Self>, PlanError> {
        if job.selection().avoid.is_empty() {
            return Ok(None);
        }
        let meshes = Self::new(job, part, stage, tolerance_mm)?;
        Ok((!meshes.0.is_empty()).then_some(meshes))
    }

    pub(crate) fn new(
        job: &'a OpInput<'_>,
        part: &TriMesh,
        stage: Stage,
        tolerance_mm: f64,
    ) -> Result<Self, PlanError> {
        let mut meshes = Vec::new();
        for avoid in &job.selection().avoid {
            let error = |message| {
                PlanError::new(
                    &job.op,
                    stage,
                    None,
                    PlanErrorKind::InvalidInput,
                    format!("Avoid zone '{}': {message}", avoid.name),
                )
            };
            let retained_flat = matches!(avoid.geometry, AvoidGeometry::RetainedFlat { .. });
            let (mesh, solid) = match &avoid.geometry {
                AvoidGeometry::Faces(faces)
                | AvoidGeometry::ProtectedFaces(faces)
                | AvoidGeometry::ProtectedFlat { faces, .. }
                | AvoidGeometry::RetainedFlat { faces, .. } => {
                    if faces.is_empty()
                        || faces
                            .iter()
                            .any(|face| part.face_triangle_ranges(*face).is_empty())
                    {
                        return Err(error("select one or more existing part faces."));
                    }
                    let mut mesh = restrict_faces(part, faces)
                        .materialize(part)
                        .map_err(|_| error("could not build the selected face mesh."))?;
                    if matches!(
                        avoid.geometry,
                        AvoidGeometry::ProtectedFaces(_) | AvoidGeometry::ProtectedFlat { .. }
                    ) {
                        mesh = inset_border(&mesh, tolerance_mm)
                            .map_err(|_| error("could not build the selected face mesh."))?;
                    }
                    let mut solid = false;
                    if let AvoidGeometry::ProtectedFlat {
                        axis, allowance_mm, ..
                    }
                    | AvoidGeometry::RetainedFlat {
                        axis, allowance_mm, ..
                    } = &avoid.geometry
                    {
                        if !allowance_mm.is_finite() || *allowance_mm < 0.0 {
                            return Err(error("supply a finite, nonnegative floor allowance."));
                        }
                        if retained_flat && *allowance_mm == 0.0 {
                            return Err(error("supply a positive retained floor allowance."));
                        }
                        if *allowance_mm > 0.0 {
                            mesh = raised_flat(&mesh, axis.get() * *allowance_mm)
                                .ok_or_else(|| error("could not enclose the floor allowance."))?;
                            solid = true;
                        }
                    }
                    (Cow::Owned(mesh), solid)
                }
                AvoidGeometry::Volume(mesh) => {
                    if !mesh.is_closed() {
                        return Err(error(
                            "supply a closed mesh with consistent triangle winding.",
                        ));
                    }
                    (Cow::Borrowed(mesh), true)
                }
                AvoidGeometry::Boundary { .. } => continue,
            };
            if !avoid.clearance.is_finite() || avoid.clearance < 0.0 {
                return Err(error("supply a finite, nonnegative clearance."));
            }
            meshes.push(AvoidMesh {
                name: &avoid.name,
                mesh,
                clearance: avoid.clearance,
                solid,
                retained_flat,
                protected_faces: match &avoid.geometry {
                    AvoidGeometry::ProtectedFaces(faces)
                    | AvoidGeometry::ProtectedFlat { faces, .. } => faces,
                    _ => &[],
                },
            });
        }
        Ok(Self(meshes))
    }

    pub(crate) fn scenes(
        &self,
        job: &OpInput<'_>,
        stage: Stage,
        backend: ContactBackend,
    ) -> Result<AvoidScenes<'_>, PlanError> {
        let mut scenes = Vec::new();
        for mesh in &self.0 {
            stats::record(|work| work.avoid_scenes += 1);
            let mut scene = ClearanceScene::with_backend(backend);
            let source = AvoidSource {
                mesh: MeshSource::new(&mesh.mesh),
                volume: mesh.solid,
            };
            // A raised flat has an interior but keeps the cutting-surface
            // rule of the owned face. Fixture volumes cover the whole assembly.
            let fixture = mesh.solid && mesh.protected_faces.is_empty() && !mesh.retained_flat;
            let result = if fixture {
                scene.add_source(
                    mesh.name,
                    ObstacleKind::Fixture,
                    source,
                    mesh.clearance.max(1e-9),
                    0.0,
                )
            } else {
                // Only a retained floor permits tangent machining contact
                // at zero clearance. Other avoided faces remain strictly
                // forbidden to cutting surfaces.
                scene.add_source(
                    mesh.name,
                    ObstacleKind::Part,
                    source,
                    0.0,
                    if mesh.retained_flat {
                        mesh.clearance
                    } else {
                        mesh.clearance.max(1e-9)
                    },
                )
            };
            result.map_err(|error| {
                PlanError::new(
                    &job.op,
                    stage,
                    None,
                    PlanErrorKind::InvalidInput,
                    format!("Could not prepare avoid zone '{}'. {error}", mesh.name),
                )
            })?;
            scenes.push(AvoidScene {
                name: mesh.name,
                scene,
                fixture,
                retained_flat: mesh.retained_flat,
                tangent_contact: mesh.retained_flat && mesh.clearance == 0.0,
                protected_faces: mesh.protected_faces,
            });
        }
        Ok(AvoidScenes(scenes))
    }

    /// AABBs including the requested margins. Use these for link route selection
    /// and independently sweep every eventual route against the exact geometry.
    pub(crate) fn bounds(&self) -> impl Iterator<Item = Aabb3> + '_ {
        self.0
            .iter()
            .map(|mesh| mesh.mesh.bounds().expanded(mesh.clearance))
    }

    pub(crate) fn support(&self) -> impl Iterator<Item = Point3> + '_ {
        self.bounds().flat_map(|bounds| {
            let Aabb3 { min, max } = bounds;
            [
                min,
                Point3::new(max.x, min.y, min.z),
                Point3::new(min.x, max.y, min.z),
                Point3::new(max.x, max.y, min.z),
                Point3::new(min.x, min.y, max.z),
                Point3::new(max.x, min.y, max.z),
                Point3::new(min.x, max.y, max.z),
                max,
            ]
        })
    }
}

/// A protected face meets the faces being finished along its border, where
/// the part mesh gives both the same vertices: a cutter finishing up to that
/// edge touches the face there without cutting it. Pull the border in by
/// `inset_mm` along the face, so only a cut into the face, not contact at
/// its edge, reaches it. Each border vertex moves toward the middle of its
/// triangles, at most halfway.
fn inset_border(mesh: &TriMesh, inset_mm: f64) -> Result<TriMesh, chipwise_geom::GeomError> {
    let mut vertices = mesh.vertices().to_vec();
    let mut border = vec![false; vertices.len()];
    for [a, b] in mesh.boundary_edges() {
        border[a as usize] = true;
        border[b as usize] = true;
    }
    let mut toward = vec![(Point3::ZERO, 0usize); vertices.len()];
    for triangle in mesh.triangles() {
        let centroid = triangle
            .iter()
            .map(|&v| mesh.vertices()[v as usize])
            .fold(Point3::ZERO, |sum, p| sum + p)
            / 3.0;
        for &v in triangle {
            let entry = &mut toward[v as usize];
            entry.0 += centroid;
            entry.1 += 1;
        }
    }
    for (v, point) in vertices.iter_mut().enumerate() {
        let (sum, count) = toward[v];
        if !border[v] || count == 0 {
            continue;
        }
        let middle = sum / count as f64;
        let distance = point.distance(middle);
        if distance > 0.0 {
            *point += (middle - *point) * (inset_mm.min(distance / 2.0) / distance);
        }
    }
    TriMesh::new(
        vertices,
        mesh.triangles().to_vec(),
        mesh.face_of().to_vec(),
        mesh.faces().to_vec(),
        chipwise_geom::MeshBuildOptions::default(),
    )
}

/// Sweep each flat along its operation axis. Close the top and bottom and
/// every rim (including holes), so a tool approaching from the side cannot
/// pass underneath the raised face. Preserve the originating face on each side.
fn raised_flat(mesh: &TriMesh, rise: Vec3) -> Option<TriMesh> {
    let n = u32::try_from(mesh.vertices().len()).ok()?;
    n.checked_mul(2)?;
    let mut vertices = mesh.vertices().to_vec();
    vertices.extend(mesh.vertices().iter().map(|&point| point + rise));
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for (&[a, b, c], &face) in mesh.triangles().iter().zip(mesh.face_of()) {
        triangles.extend([[a, c, b], [a + n, b + n, c + n]]);
        faces.extend([face; 2]);
    }
    for edge in mesh.edge_adjacency() {
        if let [side] = edge.uses.as_slice() {
            let [mut a, mut b] = edge.vertices;
            if !side.forward {
                std::mem::swap(&mut a, &mut b);
            }
            triangles.extend([[a, b, b + n], [a, b + n, a + n]]);
            faces.extend([mesh.face_of()[side.triangle as usize]; 2]);
        }
    }
    let solid = TriMesh::new(
        vertices,
        triangles,
        faces,
        mesh.faces().to_vec(),
        Default::default(),
    )
    .ok()?;
    solid.is_closed().then_some(solid)
}

struct AvoidSource<'a> {
    mesh: MeshSource<'a>,
    volume: bool,
}

impl DistanceSource for AvoidSource<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.mesh.bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.mesh.nearest_boundary(point)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        self.mesh.boundary_candidates(bounds, visit)
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        self.mesh.boundary_bvh()
    }

    fn contains(&self, point: Point3) -> bool {
        // Avoid faces are two-sided surfaces with no modeled interior.
        // For a closed volume, accept either global winding orientation.
        self.volume
            && self.mesh.boundary_bvh().is_some_and(|bvh| {
                let winding = bvh.winding_number(point).abs();
                let margin = Bvh::DEFAULT_WINDING_ERROR + 0.005;
                if (winding - 0.5).abs() <= margin {
                    bvh.winding_number_exact(point).abs() >= 0.5
                } else {
                    winding >= 0.5
                }
            })
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        true
    }
}

struct AvoidScene<'a> {
    name: &'a str,
    scene: ClearanceScene<'a>,
    fixture: bool,
    retained_flat: bool,
    tangent_contact: bool,
    protected_faces: &'a [FaceId],
}

impl AvoidScene<'_> {
    fn gouge_options(&self, options: SweepOptions) -> SweepOptions {
        // The ordinary gouge rule preserves the contact tolerance while
        // accepting a tangent cut. A positive travel reserve still requires
        // its full certified separation.
        if self.tangent_contact && options.required_margin == 0.0 {
            options
        } else {
            avoid_gouge_options(options)
        }
    }
}

pub(crate) struct AvoidScenes<'a>(Vec<AvoidScene<'a>>);

type AvoidSweep<'a> = (Result<Option<AvoidHit<'a>>, ContactError>, PlanWork);

#[derive(Clone, Copy)]
pub(crate) struct AvoidHit<'a> {
    pub(crate) name: &'a str,
    pub(crate) at: Point3,
    pub(crate) trim_pass: bool,
    pub(crate) retained_flat: bool,
}

impl AvoidHit<'_> {
    pub(crate) fn error(&self, job: &OpInput<'_>, stage: Stage, pass: Option<u32>) -> PlanError {
        let motion = pass.map_or_else(|| "The tool".into(), |id| format!("Pass {id}"));
        let mut error = PlanError::new(
            &job.op,
            stage,
            Some(self.at),
            PlanErrorKind::CollisionUnresolved,
            format!(
                "{motion} cannot clear avoid zone '{}' at {} mm.",
                self.name,
                crate::pipeline::point_text(self.at.to_array())
            ),
        );
        if stage == Stage::Linking {
            error.link_refusal = Some(crate::pipeline::LinkRefusal::AvoidZone);
        }
        error
    }
}

impl<'a> AvoidScenes<'a> {
    pub(crate) fn only_retained_flats(&self) -> bool {
        self.0.iter().all(|zone| zone.tangent_contact)
    }

    pub(crate) fn protects_contact(&self, face: FaceId) -> bool {
        self.0
            .iter()
            .any(|zone| zone.protected_faces.contains(&face))
    }

    pub(crate) fn pose_hit(
        &self,
        assembly: &Assembly,
        pose: ToolPose,
        options: SweepOptions,
    ) -> Result<Option<AvoidHit<'a>>, ContactError> {
        for zone in &self.0 {
            stats::record(|work| {
                work.avoid_pose_checks += 1;
                if zone.fixture {
                    work.pose_clearance_checks += 1;
                } else {
                    work.pose_gouge_checks += 1;
                }
            });
            let lower = if zone.fixture {
                clearance(&zone.scene, assembly, pose, options.tolerance)?.lower_bound
            } else {
                gouge(&zone.scene, assembly, pose, options.tolerance)?.lower_bound
            };
            let floor_tolerance = if zone.tangent_contact && options.required_margin == 0.0 {
                options.tolerance
            } else {
                0.0
            };
            if lower < options.required_margin - floor_tolerance {
                return Ok(Some(AvoidHit {
                    name: zone.name,
                    at: pose.tip,
                    trim_pass: !zone.protected_faces.is_empty(),
                    retained_flat: zone.retained_flat,
                }));
            }
        }
        Ok(None)
    }

    pub(crate) fn sweep_hit(
        &self,
        assembly: &Assembly,
        motion: &dyn PoseCurve,
        options: SweepOptions,
    ) -> Result<Option<AvoidHit<'a>>, ContactError> {
        for zone in &self.0 {
            stats::record(|work| work.avoid_swept_checks += 1);
            let fraction = if zone.fixture {
                let report = swept_clearance(&zone.scene, assembly, motion, options)?;
                stats::sweep_evaluations(report.evaluations);
                blocked(report.status)
            } else {
                let report =
                    swept_gouge(&zone.scene, assembly, motion, zone.gouge_options(options))?;
                stats::sweep_evaluations(report.evaluations);
                blocked(report.status)
            };
            if let Some(fraction) = fraction {
                return Ok(Some(AvoidHit {
                    name: zone.name,
                    at: motion.pose(fraction).tip,
                    trim_pass: !zone.protected_faces.is_empty(),
                    retained_flat: zone.retained_flat,
                }));
            }
        }
        Ok(None)
    }

    /// Each motion retains its first blocking zone in insertion order.
    /// Work remains attached to its motion so callers can stop in input order.
    pub(crate) fn sweep_hits<C: PoseCurve>(
        &self,
        assembly: &Assembly,
        motions: &[C],
        options: SweepOptions,
    ) -> Vec<AvoidSweep<'a>> {
        let mut results = vec![(Ok(None), PlanWork::default()); motions.len()];
        let mut active: Vec<_> = motions.iter().enumerate().collect();
        for zone in &self.0 {
            if active.is_empty() {
                break;
            }
            let curves: Vec<_> = active.iter().map(|&(_, curve)| curve).collect();
            let reports: Vec<_> = if zone.fixture {
                swept_clearance_batch(&zone.scene, assembly, &curves, options)
                    .into_iter()
                    .map(|report| report.map(|report| (blocked(report.status), report.evaluations)))
                    .collect()
            } else {
                swept_gouge_batch(&zone.scene, assembly, &curves, zone.gouge_options(options))
                    .into_iter()
                    .map(|report| report.map(|report| (blocked(report.status), report.evaluations)))
                    .collect()
            };
            for (&(i, curve), report) in active.iter().zip(reports) {
                let (outcome, work) = &mut results[i];
                work.avoid_swept_checks += 1;
                *outcome = report.map(|(fraction, evaluations)| {
                    work.swept_checks += 1;
                    work.sweep_evaluations += evaluations;
                    fraction.map(|s| AvoidHit {
                        name: zone.name,
                        at: curve.pose(s).tip,
                        trim_pass: !zone.protected_faces.is_empty(),
                        retained_flat: zone.retained_flat,
                    })
                });
            }
            active.retain(|&(i, _)| matches!(results[i].0, Ok(None)));
        }
        results
    }
}

fn avoid_gouge_options(options: SweepOptions) -> SweepOptions {
    SweepOptions {
        required_margin: options.required_margin + options.tolerance,
        ..options
    }
}

fn blocked<R>(status: SweepStatus<R>) -> Option<f64> {
    match status {
        SweepStatus::Clear => None,
        SweepStatus::Violation { s, .. } => Some(s),
        SweepStatus::Unknown { s_range: [lo, hi] } => Some(lo.midpoint(hi)),
    }
}

#[cfg(test)]
mod inset_tests {
    use super::*;
    use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint};

    /// A protected square's border gives way by the inset, so a cutter at
    /// its edge no longer touches it, while its middle stays where it was.
    #[test]
    fn a_protected_face_border_gives_way_by_the_inset() {
        let square = TriMesh::new(
            [
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
                [5.0, 5.0, 0.0],
            ]
            .map(Point3::from_array)
            .to_vec(),
            vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            vec![FaceId(3); 4],
            vec![FaceInfo {
                id: FaceId(3),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap();
        let inset = inset_border(&square, 0.01).unwrap();
        let corner = inset.vertices()[0];
        assert!((corner.x - corner.y).abs() < 1e-12);
        assert!((corner.length() - 0.01).abs() < 1e-12);
        assert_eq!(inset.vertices()[4], Point3::new(5.0, 5.0, 0.0));
        assert_eq!(inset.triangles(), square.triangles());
    }
}
