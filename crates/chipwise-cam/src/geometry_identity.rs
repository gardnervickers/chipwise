//! Importer-issued operation picks. Strategies continue to address geometry by
//! local slot after the authored references resolve against the current part.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{OperationTargets, Part};

/// The identity of a STEP entity within a particular file and product.
/// STEP exporters can reuse entity numbers when they rewrite a file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StepEntity {
    source_sha256: String,
    product: usize,
    topology: ImportedEntity,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub(crate) struct ImportedEntity {
    number: u64,
    instance: usize,
}

impl From<haecceity::brep::Source> for ImportedEntity {
    fn from(source: haecceity::brep::Source) -> Self {
        Self {
            number: source.entity,
            instance: source.instance,
        }
    }
}

/// A face issued either by the STEP importer or by a host building its part.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaceReference {
    Step(StepEntity),
    /// A persistent face name assigned by the host within its part's lineage.
    Host(String),
}

impl std::fmt::Display for FaceReference {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Step(entity) => write!(output, "STEP #{}", entity.topology.number),
            Self::Host(id) => write!(output, "{id}"),
        }
    }
}

/// An edge issued by the STEP importer and backed by a selectable curve.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EdgeReference(StepEntity);

impl std::fmt::Display for EdgeReference {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "STEP #{}", self.0.topology.number)
    }
}

/// Import-time mapping from face and display-edge slots to their STEP entities.
/// An unresolved or ambiguous slot has no reference.
#[derive(Deserialize, Serialize)]
pub(crate) struct GeometryIdentity {
    product: usize,
    faces: Vec<Option<ImportedEntity>>,
    edges: Vec<Option<ImportedEntity>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    host_faces: Vec<String>,
}

fn unique_entities(
    entities: impl IntoIterator<Item = Option<ImportedEntity>>,
) -> Vec<Option<ImportedEntity>> {
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    let entities = entities.into_iter().collect::<Vec<_>>();
    for entity in entities.iter().flatten() {
        if !seen.insert(*entity) {
            ambiguous.insert(*entity);
        }
    }
    entities
        .into_iter()
        .map(|entity| entity.filter(|id| !ambiguous.contains(id)))
        .collect()
}

impl GeometryIdentity {
    pub(crate) fn record(
        loaded: &specify_core::part::LoadedPart,
        mesh: &Value,
        edges: Vec<Option<ImportedEntity>>,
        analysis: &mut Value,
    ) -> Result<(), String> {
        let ranges = mesh["faces"]
            .as_array()
            .ok_or("STEP mesh has no face ranges")?;
        let edge_count = mesh["edges"].as_array().map_or(0, Vec::len);
        if loaded.definition.faces.len() != ranges.len() || edges.len() != edge_count {
            return Err("STEP entity mapping does not match the mesh".into());
        }
        let unresolved: HashSet<_> = loaded.unresolved_faces.iter().copied().collect();
        let faces = unique_entities((0..ranges.len()).map(|index| {
            if unresolved.contains(&index) {
                return None;
            }
            loaded.part.face_source(index).map(ImportedEntity::from)
        }));
        analysis["geometry_identity"] = json!(Self {
            product: loaded.binding.part,
            faces,
            edges: unique_entities(edges),
            host_faces: Vec::new(),
        });
        Ok(())
    }

    fn step_slot(
        &self,
        part: &Part,
        ids: &[Option<ImportedEntity>],
        reference: &StepEntity,
    ) -> Option<usize> {
        if self.product != reference.product || part.sha256 != reference.source_sha256 {
            return None;
        }
        ids.iter()
            .position(|entity| *entity == Some(reference.topology))
    }

    pub(crate) fn face_slot(&self, part: &Part, reference: &FaceReference) -> Option<usize> {
        let slot = match reference {
            FaceReference::Step(reference) => self.step_slot(part, &self.faces, reference),
            FaceReference::Host(id) => self.host_faces.iter().position(|name| name == id),
        }?;
        part.machinable_face(slot).then_some(slot)
    }

    pub(crate) fn edge_slot(&self, part: &Part, reference: &EdgeReference) -> Option<usize> {
        let slot = self.step_slot(part, &self.edges, &reference.0)?;
        part.machinable_edge(slot).then_some(slot)
    }
}

impl Part {
    pub(crate) fn geometry_identity(&self) -> Option<GeometryIdentity> {
        GeometryIdentity::deserialize(&self.analysis["geometry_identity"]).ok()
    }

    /// Attach the face names from a host B-rep writer that preserved face order.
    #[doc(hidden)]
    pub fn set_host_face_ids(&mut self, ids: Vec<String>) -> Result<(), String> {
        let mut identity = self
            .geometry_identity()
            .ok_or("No imported face identities")?;
        if ids.len() != identity.faces.len()
            || ids.iter().any(|id| id.trim().is_empty())
            || ids.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err("Host face IDs must name every imported face exactly once".into());
        }
        identity.host_faces = ids;
        self.analysis["geometry_identity"] = json!(identity);
        Ok(())
    }

    fn machinable_face(&self, slot: usize) -> bool {
        self.mesh["faces"]
            .get(slot)
            .and_then(|range| range[1].as_u64())
            .is_some_and(|triangles| triangles > 0)
    }

    #[doc(hidden)]
    pub fn host_face_id(&self, index: usize) -> Option<&str> {
        self.analysis["geometry_identity"]["host_faces"]
            .get(index)?
            .as_str()
    }

    #[doc(hidden)]
    pub fn host_face_index(&self, id: &str) -> Option<usize> {
        self.analysis["geometry_identity"]["host_faces"]
            .as_array()?
            .iter()
            .position(|name| name.as_str() == Some(id))
    }

    fn machinable_edge(&self, slot: usize) -> bool {
        self.mesh["edge_face_ids"]
            .get(slot)
            .and_then(Value::as_array)
            .is_some_and(|incident| {
                incident.iter().any(|face| {
                    face.as_u64()
                        .is_some_and(|face| self.machinable_face(face as usize))
                })
            })
    }

    fn step_entity(&self, kind: &str, slot: usize) -> Option<StepEntity> {
        let identity = &self.analysis["geometry_identity"];
        Some(StepEntity {
            source_sha256: self.sha256.clone(),
            product: usize::try_from(identity["product"].as_u64()?).ok()?,
            topology: ImportedEntity::deserialize(identity[kind].get(slot)?).ok()?,
        })
    }

    /// Issue a reference for the face displayed in this slot. Host names take
    /// precedence when the source was built by an embedding CAD application.
    pub fn face_reference(&self, slot: usize) -> Option<FaceReference> {
        if !self.machinable_face(slot) {
            return None;
        }
        if let Some(name) = self.host_face_id(slot) {
            return Some(FaceReference::Host(name.to_owned()));
        }
        self.step_entity("faces", slot).map(FaceReference::Step)
    }

    /// Issue a reference for an unambiguously mapped display edge.
    pub fn edge_reference(&self, slot: usize) -> Option<EdgeReference> {
        if !self.machinable_edge(slot) {
            return None;
        }
        self.step_entity("edges", slot).map(EdgeReference)
    }
}

impl OperationTargets {
    pub(crate) fn resolve_geometry_references(&self, part: &Part) -> Result<Self, String> {
        let identity = part
            .geometry_identity()
            .ok_or("The part has no imported geometry identities.")?;
        let mut resolved = self.clone();
        for reference in resolved.face_references.drain(..) {
            let index = identity
                .face_slot(part, &reference)
                .ok_or_else(|| format!("The selected face is unresolved: {reference}."))?;
            resolved.faces.push(index as u64);
        }
        for reference in resolved.edge_references.drain(..) {
            let index = identity
                .edge_slot(part, &reference)
                .ok_or_else(|| format!("The selected edge is unresolved: {reference}."))?;
            resolved.edges.push(index.to_string());
        }
        Ok(resolved)
    }
}
