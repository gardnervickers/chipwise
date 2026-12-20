//! Placed STEP source shared by geometry queries and remeshing.
//!
//! The source product keeps its original face slots across body selection.
//! Each derived mesh belongs to one choice of retained bodies. The display
//! mesh lacks the convergence and trim evidence needed by these callers.
use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use haecceity::mesh::FaceMesh;
use specify_core::{
    mesh::ANGULAR_DEFLECTION,
    part::{File, LoadedPart},
};

use crate::Part;

pub(crate) struct StepSource {
    bytes: Arc<Vec<u8>>,
    /// Which of the file's products the part is.
    product: usize,
    /// The deflection admitted with this import. A derived triangulation
    /// may tighten the ceiling even when the STEP product is unchanged.
    deflection_mm: Option<f64>,
    chamfer: Mutex<Option<Arc<ChamferMesh>>>,
    roughing_projection: OnceLock<Option<(TriMesh, f64)>>,
    loaded: Arc<OnceLock<Result<LoadedPart, String>>>,
    source_key: Arc<OnceLock<[u8; 32]>>,
}

// One entry per retained body selection. A limit change must not reuse
// even a finer mesh: its facets can produce different contact witnesses.
struct ChamferMesh {
    deflection: f64,
    mesh: OnceLock<Result<Arc<TriMesh>, String>>,
}

impl StepSource {
    pub(crate) fn new(source: Arc<Vec<u8>>, product: usize, deflection_mm: Option<f64>) -> Self {
        Self {
            bytes: source,
            product,
            deflection_mm: deflection_mm.filter(|d| d.is_finite() && *d > 0.0),
            chamfer: Mutex::default(),
            roughing_projection: OnceLock::new(),
            loaded: Arc::default(),
            source_key: Arc::default(),
        }
    }

    /// Share the original product, but rebuild meshes for the selected bodies.
    pub(crate) fn reopened(&self) -> Self {
        Self {
            bytes: self.bytes.clone(),
            product: self.product,
            deflection_mm: self.deflection_mm,
            chamfer: Mutex::default(),
            roughing_projection: OnceLock::new(),
            loaded: self.loaded.clone(),
            source_key: self.source_key.clone(),
        }
    }

    pub(crate) fn geometry(&self) -> Result<&haecceity::Part, &String> {
        self.load().map(|source| &source.part)
    }

    fn load(&self) -> Result<&LoadedPart, &String> {
        self.loaded
            .get_or_init(|| {
                let file = File::of_shared(Path::new("part STEP"), self.bytes.clone())
                    .map_err(|e| e.to_string())?;
                crate::step_placement::load_placed_product(&file, Some(self.product))
            })
            .as_ref()
    }

    pub(crate) fn source_key(&self) -> crate::freeform::SourceKey {
        use sha2::{Digest, Sha256};
        let hash = *self
            .source_key
            .get_or_init(|| Sha256::digest(self.bytes.as_slice()).into());
        crate::freeform::SourceKey::new(hash, self.product)
    }

    fn build_at(
        source: &haecceity::Part,
        deflection: f64,
        keep: impl Fn(usize) -> bool,
        mut assess: impl FnMut(usize, &FaceMesh) -> Result<(), String>,
    ) -> Result<TriMesh, String> {
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut face_ids = Vec::new();
        let mut faces = Vec::new();
        for (index, result) in source
            .mesh(deflection, ANGULAR_DEFLECTION)
            .into_iter()
            .enumerate()
        {
            let id = FaceId(u32::try_from(index).map_err(|_| "Too many STEP faces.")?);
            faces.push(FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            });
            if !keep(index) {
                continue;
            }
            let face = result.map_err(|e| format!("Cannot tessellate STEP face {index}: {e}"))?;
            if !face.converged || face.folded_dropped.0 != 0 || face.triangles.is_empty() {
                return Err(format!(
                    "Cannot certify STEP face {index} at the part tolerance."
                ));
            }
            assess(index, &face)?;
            let base = points.len();
            points.extend(face.points.into_iter().map(Point3::from_array));
            for tri in face.triangles {
                let [a, b, c] = tri
                    .map(|v| u32::try_from(v + base).map_err(|_| "Too many STEP mesh vertices."));
                triangles.push([a?, b?, c?]);
                face_ids.push(id);
            }
        }
        let mesh = TriMesh::new(
            points,
            triangles,
            face_ids,
            faces,
            MeshBuildOptions {
                weld_tolerance_mm: Some(0.0),
                drop_degenerate: false,
            },
        )
        .map_err(|e| e.to_string())?;
        if !mesh.is_closed() {
            return Err("The STEP mesh does not form a closed shell.".into());
        }
        Ok(mesh)
    }
}

impl Part {
    pub(crate) fn chamfer_mesh_at(&self, limit: f64) -> Result<Arc<TriMesh>, String> {
        let model = self
            .model
            .as_ref()
            .ok_or("Missing STEP model for chamfer clearance.")?;
        let step = &model.source;
        let deflection = step
            .deflection_mm
            .ok_or("Missing chamfer mesh deflection.")?
            .min(limit);
        let source = step.load().map_err(Clone::clone)?;
        let face_count = self.mesh["faces"].as_array().map(Vec::len);
        if face_count != Some(source.binding.face_count) || !source.unresolved_faces.is_empty() {
            return Err("Cannot certify the chamfer with unresolved STEP faces.".into());
        }
        let entry = {
            let mut cached = step.chamfer.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = cached.as_ref().filter(|e| e.deflection == deflection) {
                entry.clone()
            } else {
                let entry = Arc::new(ChamferMesh {
                    deflection,
                    mesh: OnceLock::new(),
                });
                *cached = Some(entry.clone());
                entry
            }
        };
        entry
            .mesh
            .get_or_init(|| {
                StepSource::build_at(
                    &source.part,
                    deflection,
                    |index| model.retains_face(index),
                    |_, _| Ok(()),
                )
                .map(Arc::new)
            })
            .clone()
    }

    /// Optional analytic refinement for constructing fixed-axis part shadows.
    /// The bound relates the placed STEP boundary to this mesh in 3D. Motion
    /// checks continue to use the ordinary prepared part and incoming stock.
    #[doc(hidden)]
    pub fn roughing_projection_mesh(&self) -> Option<(&TriMesh, f64)> {
        use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
        let model = self.model.as_ref()?;
        let source = &model.source;
        let (mesh, error) = source
            .roughing_projection
            .get_or_init(|| {
                // Start at the same scale as construction of the planar
                // shadow. The certified error comes from the geometry of
                // the result, which can differ from this tessellation input.
                let target = ToleranceBudget::roughing().share(ToleranceStage::Contact) / 8.0;
                let deflection = source.deflection_mm?.min(target);
                let imported = source.load().ok()?;
                if !model.matches_projection_source(imported) {
                    return None;
                }
                let geometry = &imported.part;
                let keep = |index| model.retains_face(index);
                let precision = crate::roughing_projection::precision(geometry, self.bbox, keep)?;
                let mut error = 0.0_f64;
                let mesh = StepSource::build_at(geometry, deflection, keep, |index, face| {
                    let bound = crate::roughing_projection::face_bound(
                        geometry,
                        &geometry.faces[index],
                        face,
                        precision,
                    )
                    .ok_or("This STEP face has no bounded analytic roughing projection.")?;
                    error = error.max(bound);
                    Ok(())
                })
                .ok()?;
                Some((mesh, error))
            })
            .as_ref()?;
        Some((mesh, *error))
    }
}
