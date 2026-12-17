//! Importer-issued operation picks. Strategies continue to address geometry by
//! local slot after the authored references resolve against the current part.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{OperationTargets, Part};

/// The identity of a STEP entity within a particular file and product.
/// STEP exporters can reuse entity numbers when they rewrite a file.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct StepEntity {
    pub(crate) source_sha256: String,
    pub(crate) product: usize,
    pub(crate) topology: ImportedEntity,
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
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EdgeReference(pub(crate) StepEntity);

impl std::fmt::Display for EdgeReference {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(output, "STEP #{}", self.0.topology.number)
    }
}

/// Import-time mapping from face and display-edge slots to their STEP entities.
/// An unresolved or ambiguous slot has no reference.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct GeometryIdentity {
    // Required even for identity, so old unplaced imports are cache misses.
    pub(crate) placed: bool,
    pub(crate) product: usize,
    pub(crate) faces: Vec<Option<ImportedEntity>>,
    pub(crate) edges: Vec<Option<ImportedEntity>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) host_faces: Vec<String>,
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
    pub(crate) fn from_import(
        loaded: &specify_core::part::LoadedPart,
        edges: Vec<Option<ImportedEntity>>,
    ) -> Self {
        let unresolved: HashSet<_> = loaded.unresolved_faces.iter().copied().collect();
        let faces = unique_entities((0..loaded.binding.face_count).map(|index| {
            if unresolved.contains(&index) {
                return None;
            }
            loaded.part.face_source(index).map(ImportedEntity::from)
        }));
        Self {
            product: loaded.binding.part,
            placed: loaded.placements[0] != haecceity::step::IDENTITY,
            faces,
            edges: unique_entities(edges),
            host_faces: Vec::new(),
        }
    }

    pub(crate) fn step_entity(&self, sha256: &str, topology: ImportedEntity) -> StepEntity {
        StepEntity {
            source_sha256: sha256.to_owned(),
            product: self.product,
            topology,
        }
    }
}

impl Part {
    /// Attach the face names from a host B-rep writer that preserved face order.
    #[doc(hidden)]
    pub fn set_host_face_ids(&mut self, ids: Vec<String>) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("No imported face identities")?;
        self.analysis["geometry_identity"] = json!(model.set_host_face_ids(ids)?);
        Ok(())
    }

    #[doc(hidden)]
    pub fn host_face_id(&self, index: usize) -> Option<&str> {
        self.model.as_ref()?.host_face_id(index)
    }

    #[doc(hidden)]
    pub fn host_face_index(&self, id: &str) -> Option<usize> {
        self.model.as_ref()?.host_face_index(id)
    }

    pub(crate) fn face_slot(&self, reference: &FaceReference) -> Option<usize> {
        self.model.as_ref()?.face_slot(reference)
    }

    pub(crate) fn edge_slot(&self, reference: &EdgeReference) -> Option<usize> {
        self.model.as_ref()?.edge_slot(reference)
    }

    /// Issue a reference for the face displayed in this slot. Host names take
    /// precedence when the source was built by an embedding CAD application.
    pub fn face_reference(&self, slot: usize) -> Option<FaceReference> {
        self.model.as_ref()?.face_reference(slot)
    }

    /// Issue a reference for an unambiguously mapped display edge.
    pub fn edge_reference(&self, slot: usize) -> Option<EdgeReference> {
        self.model.as_ref()?.edge_reference(slot)
    }
}

impl OperationTargets {
    pub(crate) fn resolve_geometry_references(&self, part: &Part) -> Result<Self, String> {
        let mut resolved = self.clone();
        for reference in resolved.face_references.drain(..) {
            let index = part
                .face_slot(&reference)
                .ok_or_else(|| format!("The selected face is unresolved: {reference}."))?;
            resolved.faces.push(index as u64);
        }
        for reference in resolved.edge_references.drain(..) {
            let index = part
                .edge_slot(&reference)
                .ok_or_else(|| format!("The selected edge is unresolved: {reference}."))?;
            resolved.edges.push(index.to_string());
        }
        Ok(resolved)
    }
}
