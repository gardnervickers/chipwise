//! Checked geometry internal to the part. The analysis and display JSON are
//! projections used by the workbench and the remaining legacy adapters.

use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
};

use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use specify_core::features::Face;

use crate::{
    Bounds,
    geometry_identity::{EdgeReference, FaceReference, GeometryIdentity, ImportedEntity},
    step_source::StepSource,
};

mod bores;
mod opening;

struct PartMesh {
    vertices: Arc<[Point3]>,
    triangles: Vec<[u32; 3]>,
    ranges: Vec<Range<usize>>,
    face_of: Vec<FaceId>,
}

impl PartMesh {
    fn read(mesh: &Value) -> Result<Self, String> {
        let positions: Vec<f64> = read(mesh, "positions")?;
        let indices: Vec<u32> = read(mesh, "indices")?;
        let raw_ranges: Vec<[usize; 2]> = read(mesh, "faces")?;
        let (positions, trailing_positions) = positions.as_chunks::<3>();
        let (triangles, trailing_indices) = indices.as_chunks::<3>();
        if !trailing_positions.is_empty()
            || !trailing_indices.is_empty()
            || positions.iter().flatten().any(|value| !value.is_finite())
            || triangles
                .iter()
                .flatten()
                .any(|&index| index as usize >= positions.len())
            || u32::try_from(raw_ranges.len()).is_err()
        {
            return Err("Invalid STEP mesh positions or indices".into());
        }

        // Use the original slots even when some faces have no triangles.
        let mut ranges = Vec::with_capacity(raw_ranges.len());
        let unassigned = FaceId(u32::MAX);
        let mut face_of = vec![unassigned; triangles.len()];
        for (slot, [start, count]) in raw_ranges.into_iter().enumerate() {
            let end = start
                .checked_add(count)
                .ok_or("Invalid STEP mesh face range")?;
            let owners = face_of
                .get_mut(start..end)
                .ok_or("STEP mesh face range is out of bounds")?;
            if owners.iter().any(|&owner| owner != unassigned) {
                return Err("STEP mesh face ranges overlap".into());
            }
            owners.fill(FaceId(slot as u32));
            ranges.push(start..end);
        }
        if face_of.contains(&unassigned) {
            return Err("STEP mesh triangles are missing source faces".into());
        }
        Ok(Self {
            vertices: positions.iter().copied().map(Point3::from_array).collect(),
            triangles: triangles.to_vec(),
            ranges,
            face_of,
        })
    }

    fn restricted(&self, kept: &[bool]) -> Self {
        let mut triangles = Vec::new();
        let mut ranges = Vec::with_capacity(kept.len());
        let mut face_of = Vec::new();
        for (slot, range) in self.ranges.iter().enumerate() {
            let start = triangles.len();
            if kept[slot] {
                triangles.extend_from_slice(&self.triangles[range.clone()]);
                face_of.resize(triangles.len(), FaceId(slot as u32));
            }
            ranges.push(start..triangles.len());
        }
        Self {
            vertices: self.vertices.clone(),
            triangles,
            ranges,
            face_of,
        }
    }
}

#[derive(Deserialize)]
struct FeatureAssociation {
    id: String,
    family: String,
    faces: Vec<u32>,
}

struct Recognition {
    // Indexed by the source face slot, independently of body filtering.
    faces: Vec<Face>,
    features: Vec<FeatureAssociation>,
    feature_slots: HashMap<String, usize>,
}

/// Geometry checked when the STEP import or its cached analysis is admitted.
pub struct PartModel {
    pub(crate) source: StepSource,
    source_sha256: String,
    pub(crate) mesh_limit_mm: Option<f64>,
    mesh: PartMesh,
    recognition: Arc<Recognition>,
    edge_faces: Arc<[Vec<usize>]>,
    polylines: Arc<[Vec<[f64; 3]>]>,
    active_faces: Vec<bool>,
    identity: Arc<GeometryIdentity>,
    face_slots: Arc<HashMap<ImportedEntity, usize>>,
    edge_slots: Arc<HashMap<ImportedEntity, usize>>,
    alias_slots: HashMap<String, usize>,
    identity_key: [u8; 32],
}

fn read<T: DeserializeOwned>(value: &Value, key: &str) -> Result<T, String> {
    T::deserialize(&value[key]).map_err(|error| format!("STEP {key}: {error}"))
}

fn checked_slots(
    keys: &[Option<ImportedEntity>],
) -> Result<HashMap<ImportedEntity, usize>, String> {
    let mut slots = HashMap::new();
    for (slot, entity) in keys
        .iter()
        .enumerate()
        .filter_map(|(i, item)| item.map(|key| (i, key)))
    {
        if slots.insert(entity, slot).is_some() {
            return Err("STEP entity is assigned to more than one geometry slot".into());
        }
    }
    Ok(slots)
}

fn checked_aliases(ids: &[String], count: usize) -> Result<HashMap<String, usize>, String> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let slots: HashMap<_, _> = ids
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    if ids.len() != count || slots.len() != count || ids.iter().any(|id| id.trim().is_empty()) {
        return Err("Host face IDs must name every imported face exactly once".into());
    }
    Ok(slots)
}

impl PartModel {
    pub(crate) fn new(
        source: Arc<Vec<u8>>,
        sha256: &str,
        bounds: Bounds,
        analysis: &mut Value,
        mesh: &Value,
        identity: GeometryIdentity,
        mesh_limit_mm: Option<f64>,
    ) -> Result<Self, String> {
        if mesh.get("mesh_limit_mm").is_some() {
            return Err("STEP mesh has obsolete import metadata".into());
        }
        crate::StepReference::validate_mesh_limit(mesh_limit_mm)?;
        if mesh_limit_mm.is_some_and(|limit| !crate::model::mesh_within_limit(mesh, limit)) {
            return Err("STEP mesh deflection exceeds its recorded import limit".into());
        }
        let binding: specify_core::part::Binding = read(analysis, "binding")?;
        let [min, max] = read(mesh, "bbox")?;
        if binding.source_sha256 != sha256
            || binding.loader_version != specify_core::part::LOADER_VERSION
            || binding.part != identity.product
            || analysis["product"].as_u64() != Some(identity.product as u64)
            || bounds != (Bounds { min, max })
            || analysis.get("machined_faces").is_some()
        {
            return Err("STEP analysis does not match the imported part".into());
        }

        let buffers = PartMesh::read(mesh)?;
        let slots = buffers.ranges.len();
        let edge_faces: Vec<Vec<usize>> = read(mesh, "edge_face_ids")?;
        let polylines: Vec<_> = read::<Vec<Vec<f64>>>(mesh, "edges")?
            .into_iter()
            .map(|edge| {
                let (points, tail) = edge.as_chunks::<3>();
                if !tail.is_empty() || edge.iter().any(|v| !v.is_finite()) {
                    return Err("Invalid STEP display edge positions");
                }
                Ok(points.to_vec())
            })
            .collect::<Result<_, _>>()?;
        let edge_count = polylines.len();
        if identity.faces.len() != slots
            || binding.face_count != slots
            || identity.edges.len() != edge_count
            || edge_faces.len() != edge_count
            || edge_faces.iter().flatten().any(|&face| face >= slots)
        {
            return Err("STEP identities and edge incidence must match the mesh slots".into());
        }

        let faces: Vec<Face> = read(analysis, "faces")?;
        if faces.len() != slots || faces.iter().enumerate().any(|(slot, face)| face.id != slot) {
            return Err("STEP face records must match the mesh slots".into());
        }
        bores::qualify(
            analysis,
            &buffers,
            &faces,
            mesh["deflection_mm"].as_f64().unwrap_or_default(),
        )?;
        let features: Vec<FeatureAssociation> = read(analysis, "features")?;
        let mut feature_slots = HashMap::new();
        for (slot, feature) in features.iter().enumerate() {
            if feature.id.is_empty()
                || feature.family.is_empty()
                || feature.faces.iter().any(|&face| face as usize >= slots)
                || feature_slots.insert(feature.id.clone(), slot).is_some()
            {
                return Err(format!("Invalid STEP feature association {}", feature.id));
            }
        }
        let face_slots = checked_slots(&identity.faces)?;
        let edge_slots = checked_slots(&identity.edges)?;
        let alias_slots = checked_aliases(&identity.host_faces, slots)?;
        let active_faces = vec![true; slots];
        let identity_key = Self::fingerprint(sha256, &identity, &active_faces);
        Ok(Self {
            source: StepSource::new(source, identity.product, mesh["deflection_mm"].as_f64()),
            source_sha256: sha256.to_owned(),
            mesh_limit_mm,
            mesh: buffers,
            recognition: Arc::new(Recognition {
                faces,
                features,
                feature_slots,
            }),
            edge_faces: edge_faces.into(),
            polylines: polylines.into(),
            active_faces,
            identity: Arc::new(identity),
            face_slots: Arc::new(face_slots),
            edge_slots: Arc::new(edge_slots),
            alias_slots,
            identity_key,
        })
    }

    pub(crate) fn restricted(&self, keep: &BTreeSet<usize>) -> Self {
        let active_faces: Vec<_> = self
            .active_faces
            .iter()
            .enumerate()
            .map(|(slot, active)| *active && keep.contains(&slot))
            .collect();
        let identity_key = Self::fingerprint(&self.source_sha256, &self.identity, &active_faces);
        Self {
            source: self.source.reopened(),
            source_sha256: self.source_sha256.clone(),
            mesh_limit_mm: self.mesh_limit_mm,
            mesh: self.mesh.restricted(&active_faces),
            recognition: self.recognition.clone(),
            edge_faces: self.edge_faces.clone(),
            polylines: self.polylines.clone(),
            active_faces,
            identity: self.identity.clone(),
            face_slots: self.face_slots.clone(),
            edge_slots: self.edge_slots.clone(),
            alias_slots: self.alias_slots.clone(),
            identity_key,
        }
    }

    fn fingerprint(sha256: &str, identity: &GeometryIdentity, active: &[bool]) -> [u8; 32] {
        crate::traces::input_key(&("checked-part-model-v1", sha256, identity, active))
            .expect("STEP identity uses only strings, integers and booleans")
    }

    pub(crate) fn placed(&self) -> bool {
        self.identity.placed
    }

    pub(crate) fn identity_key(&self) -> [u8; 32] {
        self.identity_key
    }

    pub(crate) fn set_host_face_ids(
        &mut self,
        ids: Vec<String>,
    ) -> Result<&GeometryIdentity, String> {
        if ids.is_empty() && !self.active_faces.is_empty() {
            return Err("Host face IDs must name every imported face exactly once".into());
        }
        self.alias_slots = checked_aliases(&ids, self.active_faces.len())?;
        Arc::make_mut(&mut self.identity).host_faces = ids;
        self.identity_key =
            Self::fingerprint(&self.source_sha256, &self.identity, &self.active_faces);
        Ok(&self.identity)
    }

    pub(crate) fn host_face_id(&self, slot: usize) -> Option<&str> {
        self.identity.host_faces.get(slot).map(String::as_str)
    }

    pub(crate) fn host_face_index(&self, name: &str) -> Option<usize> {
        self.alias_slots.get(name).copied()
    }

    pub(crate) fn edge_faces(&self) -> &[Vec<usize>] {
        &self.edge_faces
    }

    pub(crate) fn faces(&self) -> impl Iterator<Item = &Face> {
        self.recognition
            .faces
            .iter()
            .filter(|face| self.active_faces[face.id])
    }

    pub(crate) fn polylines(&self) -> impl Iterator<Item = Option<&[[f64; 3]]>> {
        self.polylines
            .iter()
            .enumerate()
            .map(|(slot, points)| self.machinable_edge(slot).then_some(points.as_slice()))
    }

    /// Recognition ids contain face numbers. Reissue only a unique feature
    /// of the same family with exactly the remapped source faces.
    pub(crate) fn remap_feature<'a>(
        &self,
        id: &str,
        next: &'a Self,
        faces: &std::collections::BTreeMap<usize, usize>,
    ) -> Option<&'a str> {
        let source = &self.recognition.features[*self.recognition.feature_slots.get(id)?];
        let mut expected = self
            .feature_faces(id)?
            .iter()
            .map(|&face| u32::try_from(*faces.get(&(face as usize))?).ok())
            .collect::<Option<Vec<_>>>()?;
        if expected.is_empty() {
            return None;
        }
        expected.sort_unstable();
        let mut candidates = next.recognition.features.iter().filter(|f| {
            f.family == source.family && f.faces == expected && next.feature_faces(&f.id).is_some()
        });
        let matched = candidates.next()?;
        candidates.next().is_none().then_some(matched.id.as_str())
    }

    pub(crate) fn feature_faces(&self, id: &str) -> Option<&[u32]> {
        let feature = &self.recognition.features[*self.recognition.feature_slots.get(id)?];
        feature
            .faces
            .iter()
            .all(|&slot| self.active_faces[slot as usize])
            .then_some(&feature.faces)
    }

    pub(crate) fn machinable_face(&self, slot: usize) -> bool {
        self.active_faces.get(slot) == Some(&true) && !self.mesh.ranges[slot].is_empty()
    }

    /// Original placed cylinder for a selected face. The recognition record
    /// rounds origins to six decimals and directions to nine.
    pub(crate) fn source_cylinder(
        &self,
        slot: usize,
        record: &Value,
    ) -> Option<(Point3, Unit3, f64)> {
        if !self.machinable_face(slot)
            || self.recognition.faces[slot] != Face::deserialize(record).ok()?
        {
            return None;
        }
        let part = self.source.geometry().ok()?;
        if part.faces.len() != self.active_faces.len() || part.unresolved_faces().contains(&slot) {
            return None;
        }
        let face = &part.faces[slot];
        let haecceity::geom::Surface::Cylinder { frame, radius } = &face.surface else {
            return None;
        };
        Some((
            Point3::from_array(frame.origin),
            Unit3::new(Point3::from_array(frame.z))?,
            *radius,
        ))
    }

    fn machinable_edge(&self, slot: usize) -> bool {
        self.edge_faces
            .get(slot)
            .is_some_and(|incident| incident.iter().any(|&face| self.machinable_face(face)))
    }

    fn same_source(&self, entity: &crate::geometry_identity::StepEntity) -> bool {
        self.identity.product == entity.product && self.source_sha256 == entity.source_sha256
    }

    pub(crate) fn face_slot(&self, reference: &FaceReference) -> Option<usize> {
        let slot = match reference {
            FaceReference::Step(entity) if self.same_source(entity) => {
                self.face_slots.get(&entity.topology).copied()
            }
            FaceReference::Step(_) => None,
            FaceReference::Host(name) => self.host_face_index(name),
        }?;
        self.machinable_face(slot).then_some(slot)
    }

    pub(crate) fn edge_slot(&self, reference: &EdgeReference) -> Option<usize> {
        let entity = &reference.0;
        if !self.same_source(entity) {
            return None;
        }
        let slot = *self.edge_slots.get(&entity.topology)?;
        self.machinable_edge(slot).then_some(slot)
    }

    pub(crate) fn face_reference(&self, slot: usize) -> Option<FaceReference> {
        if !self.machinable_face(slot) {
            return None;
        }
        if let Some(name) = self.host_face_id(slot) {
            return Some(FaceReference::Host(name.to_owned()));
        }
        let entity = self.identity.step_entity(
            &self.source_sha256,
            self.identity.faces.get(slot).copied().flatten()?,
        );
        Some(FaceReference::Step(entity))
    }

    pub(crate) fn edge_reference(&self, slot: usize) -> Option<EdgeReference> {
        if !self.machinable_edge(slot) {
            return None;
        }
        let entity = self.identity.step_entity(
            &self.source_sha256,
            self.identity.edges.get(slot).copied().flatten()?,
        );
        Some(EdgeReference(entity))
    }

    /// A second triangulation must preserve the active face slots and the
    /// imported source. A missing or ambiguous identity cannot qualify it.
    pub(crate) fn matches_projection_source(
        &self,
        source: &specify_core::part::LoadedPart,
    ) -> bool {
        !source.rebuilt
            && source.unresolved_faces.is_empty()
            && source.unresolved_edges.is_empty()
            && source.binding.source_sha256 == self.source_sha256
            && source.binding.part == self.identity.product
            && source.placements.first().is_some_and(|placement| {
                (*placement != haecceity::step::IDENTITY) == self.identity.placed
            })
            && source.binding.face_count == self.active_faces.len()
            && source.part.faces.len() == self.active_faces.len()
            && self.active_faces.iter().enumerate().all(|(slot, &active)| {
                !active
                    || self.identity.faces[slot].is_some_and(|id| {
                        source.part.face_source(slot).map(ImportedEntity::from) == Some(id)
                    })
            })
    }

    pub(crate) fn retains_face(&self, index: usize) -> bool {
        self.active_faces.get(index) == Some(&true)
    }

    pub(crate) fn prepared_mesh(&self, swarf: bool) -> Result<TriMesh, String> {
        let mesh = &self.mesh;
        let faces = mesh
            .ranges
            .iter()
            .enumerate()
            .map(|(slot, range)| {
                let id = FaceId(slot as u32);
                let hint = if swarf && self.active_faces[slot] {
                    let points = mesh.triangles[range.clone()]
                        .iter()
                        .flatten()
                        .map(|&i| mesh.vertices[i as usize]);
                    let face = &self.recognition.faces[slot];
                    ruled_hint(face, points).unwrap_or(SurfaceHint::Freeform)
                } else {
                    SurfaceHint::Freeform
                };
                FaceInfo { id, hint }
            })
            .collect();
        TriMesh::new(
            mesh.vertices.to_vec(),
            mesh.triangles.clone(),
            mesh.face_of.clone(),
            faces,
            MeshBuildOptions {
                drop_degenerate: true,
                weld_tolerance_mm: Some(0.0),
            },
        )
        .map_err(|error| error.to_string())
    }
}

fn ruled_hint(face: &Face, points: impl Iterator<Item = Point3>) -> Option<SurfaceHint> {
    let axis = Unit3::new(Point3::from_array(face.direction?))?;
    match face.kind.as_str() {
        "plane" => Some(SurfaceHint::Plane {
            normal: axis,
            offset_mm: Point3::from_array(face.centroid).dot(axis.get()),
        }),
        "cylinder" => Some(SurfaceHint::Cylinder {
            axis_point: Point3::from_array(face.origin?),
            axis,
            radius_mm: face.radius.filter(|&radius| radius > 0.0)?,
        }),
        "cone" => {
            crate::engine::environment::cone_hint(Point3::from_array(face.origin?), axis, points)
        }
        _ => None,
    }
}
