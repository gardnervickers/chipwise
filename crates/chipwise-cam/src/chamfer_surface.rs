//! Clearance surface for interior chamfers. Rebuild from STEP to check
//! convergence and omitted triangles, which the display mesh does not record.
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use serde_json::Value;
use specify_core::{mesh::ANGULAR_DEFLECTION, part::File};

use crate::Part;

pub struct ChamferSurface {
    source: Arc<Vec<u8>>,
    /// Which of the file's products the part is.
    product: usize,
    mesh: OnceLock<Result<TriMesh, String>>,
    // Body picks change the clearance mesh but preserve source face numbers.
    geometry: Arc<OnceLock<Result<haecceity::Part, String>>>,
    source_key: Arc<OnceLock<[u8; 32]>>,
}

impl ChamferSurface {
    pub fn new(source: Arc<Vec<u8>>, product: usize) -> Self {
        Self {
            source,
            product,
            mesh: OnceLock::new(),
            geometry: Arc::default(),
            source_key: Arc::default(),
        }
    }

    /// The same source, with its mesh built again when first asked.
    pub(crate) fn reopened(&self) -> Self {
        Self {
            source: self.source.clone(),
            product: self.product,
            mesh: OnceLock::new(),
            geometry: self.geometry.clone(),
            source_key: self.source_key.clone(),
        }
    }

    pub(crate) fn geometry(&self) -> Result<&haecceity::Part, &String> {
        self.geometry
            .get_or_init(|| self.load().map(|loaded| loaded.part))
            .as_ref()
    }

    fn load(&self) -> Result<specify_core::part::LoadedPart, String> {
        let file = File::of_shared(Path::new("part STEP"), self.source.clone())
            .map_err(|e| e.to_string())?;
        chipwise_part_insight::load_placed_product(&file, Some(self.product))
            .map_err(|e| e.to_string())
    }

    pub(crate) fn source_key(&self) -> crate::freeform::SourceKey {
        use sha2::{Digest, Sha256};
        let hash = *self
            .source_key
            .get_or_init(|| Sha256::digest(self.source.as_slice()).into());
        crate::freeform::SourceKey::new(hash, self.product)
    }

    pub(crate) fn mesh(&self, part: &Part) -> Result<&TriMesh, String> {
        self.mesh
            .get_or_init(|| self.build(part))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn build(&self, part: &Part) -> Result<TriMesh, String> {
        let source = self.load()?;
        let face_count = part.mesh["faces"].as_array().map(Vec::len);
        if face_count != Some(source.binding.face_count) || !source.unresolved_faces.is_empty() {
            return Err("Cannot certify the interior chamfer with unresolved STEP faces.".into());
        }
        let deflection = part.mesh["deflection_mm"]
            .as_f64()
            .ok_or("Missing chamfer mesh deflection.")?;
        // A part picked from a STEP of several bodies keeps only its own
        // faces: the stock and fixture bodies are not part to stay clear of
        // (ux40 r2 S10, where the stock body around the plate put every
        // pose of a hole chamfer inside "the part").
        let kept: Option<std::collections::BTreeSet<usize>> =
            part.analysis["machined_faces"].as_array().map(|faces| {
                faces
                    .iter()
                    .filter_map(Value::as_u64)
                    .map(|face| face as usize)
                    .collect()
            });
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        let mut face_ids = Vec::new();
        let mut faces = Vec::new();
        for (index, result) in source
            .part
            .mesh(deflection, ANGULAR_DEFLECTION)
            .into_iter()
            .enumerate()
        {
            let id = FaceId(u32::try_from(index).map_err(|_| "Too many STEP faces.")?);
            faces.push(FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            });
            if kept.as_ref().is_some_and(|kept| !kept.contains(&index)) {
                continue;
            }
            let face = result
                .map_err(|e| format!("Cannot tessellate chamfer clearance face {index}: {e}"))?;
            if !face.converged || face.folded_dropped.0 != 0 || face.triangles.is_empty() {
                return Err(format!(
                    "Cannot certify chamfer clearance face {index} at the part tolerance."
                ));
            }
            let base = points.len();
            points.extend(face.points.into_iter().map(Point3::from_array));
            for tri in face.triangles {
                let [a, b, c] = tri.map(|v| {
                    u32::try_from(v + base).map_err(|_| "Too many chamfer mesh vertices.")
                });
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
            return Err("The STEP chamfer clearance mesh does not form a closed shell.".into());
        }
        Ok(mesh)
    }
}

/// An inner wire of an incident planar face identifies a pocket or bore rim.
/// Other geometry keeps its existing planning surface.
pub(crate) fn interior(part: &Part, geometry: &Value) -> bool {
    if geometry.get("chamfer_guides").is_none() {
        return false;
    }
    let regions = geometry["regions"]
        .as_array()
        .map_or(std::slice::from_ref(geometry), Vec::as_slice);
    regions
        .iter()
        .flat_map(|r| r["chamfer_paths"].as_array().into_iter().flatten())
        .any(|path| {
            let Some(id) = path["edge_id"].as_str().and_then(|s| s.parse::<u64>().ok()) else {
                return false;
            };
            path["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .any(|face| {
                    let index = face as usize;
                    part.analysis["faces"][index]["kind"] == "plane"
                        && part.mesh["face_wires"][index]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .skip(1)
                            .flat_map(|wire| wire.as_array().into_iter().flatten())
                            .any(|edge| edge[0].as_u64() == Some(id))
                })
        })
}
