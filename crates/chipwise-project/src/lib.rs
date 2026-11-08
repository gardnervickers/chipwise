//! Persisted editable intent, separate from generated meshes, jobs, and toolpaths.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA_VERSION: u32 = 1;
pub type Values = BTreeMap<String, ValueLayers>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Auto,
    Tool,
    User,
}

/// A present null is an override. Missing map entries mean no value at that origin.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ValueLayers(pub BTreeMap<Origin, Value>);

impl ValueLayers {
    pub fn resolved(&self) -> Option<(&Value, Origin)> {
        [Origin::User, Origin::Tool, Origin::Auto]
            .into_iter()
            .find_map(|origin| self.0.get(&origin).map(|value| (value, origin)))
    }
    pub fn set(&mut self, origin: Origin, value: Value) {
        self.0.insert(origin, value);
    }
    pub fn reset_to_auto(&mut self) {
        self.0.remove(&Origin::User);
        self.0.remove(&Origin::Tool);
    }
}

pub fn resolved_values(values: &Values) -> Map<String, Value> {
    values
        .iter()
        .filter_map(|(name, layers)| {
            layers
                .resolved()
                .map(|(value, _)| (name.clone(), value.clone()))
        })
        .collect()
}

pub fn field_origins(values: &Values) -> Map<String, Value> {
    values
        .iter()
        .filter_map(|(name, layers)| {
            layers
                .resolved()
                .map(|(_, origin)| (name.clone(), json!(origin)))
        })
        .collect()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub filename: String,
    pub content_hash: String,
    pub selected_part: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Frame {
    pub origin: [f64; 3],
    pub x_axis: [f64; 3],
    pub y_axis: [f64; 3],
    pub z_axis: [f64; 3],
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            origin: [0.; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
            z_axis: [0., 0., 1.],
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntityOrigin {
    Detected,
    Manual,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DetectionStatus {
    Current,
    Missing,
    Ambiguous,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Selection {
    Automatic,
    Manual,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ResolutionStatus {
    Resolved,
    Missing,
    Ambiguous,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GeometryResolution {
    pub status: ResolutionStatus,
    pub source_hash: String,
    pub part_id: Option<String>,
    pub entity_keys: Vec<String>,
    pub candidates: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GeometryReference {
    /// Original selection identity remains intact when resolution is rebound.
    pub source_hash: String,
    pub part_id: Option<String>,
    pub entity_keys: Vec<String>,
    pub signature: Option<String>,
    pub selection: Selection,
    pub definition: Value,
    pub resolution: GeometryResolution,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub id: String,
    pub origin: EntityOrigin,
    pub source_key: Option<String>,
    pub detection_status: DetectionStatus,
    pub values: Values,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Feature {
    #[serde(flatten)]
    pub entity: Entity,
    pub geometry: Option<GeometryReference>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    #[serde(flatten)]
    pub entity: Entity,
    pub feature_ids: Vec<String>,
    pub geometry: Option<GeometryReference>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    #[serde(flatten)]
    pub entity: Entity,
    pub frame: Frame,
    #[serde(default)]
    pub fixtures: Vec<FixtureSolid>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FixtureRole {
    Jaw,
    Body,
    Fixture,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum FixtureShape {
    Box { size: [f64; 3] },
}

/// Centered full-size box, in the setup's work coordinates in millimeters.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureSolid {
    pub id: String,
    pub name: String,
    pub role: FixtureRole,
    pub shape: FixtureShape,
    pub frame: Frame,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    #[serde(flatten)]
    pub entity: Entity,
    pub setup_id: Option<String>,
    pub feature_ids: Vec<String>,
    pub region_ids: Vec<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshots {
    pub profiles: Vec<Value>,
    pub tools: Vec<Value>,
    pub material: Value,
}

impl Default for Snapshots {
    fn default() -> Self {
        Self {
            profiles: vec![],
            tools: vec![],
            material: Value::Null,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectDocument {
    pub schema_version: u32,
    pub id: String,
    pub revision: u64,
    pub source: Source,
    pub units: String,
    pub frame: Frame,
    pub snapshots: Snapshots,
    pub values: Values,
    pub features: Vec<Feature>,
    pub regions: Vec<Region>,
    pub setups: Vec<Setup>,
    pub operations: Vec<Operation>,
}

/// Bridges may echo these strings; generated outcomes are intentionally not fields
/// of ProjectDocument. request_id must be unique within an async client session.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputStamp {
    pub request_id: String,
    pub project_id: String,
    pub project_revision: u64,
    pub source_hash: String,
    #[serde(alias = "planFingerprint")]
    pub project_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationIssue {
    pub operation_id: String,
    pub entity_id: Option<String>,
    pub reason: String,
}

impl ProjectDocument {
    pub fn new(id: String, source: Source) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id,
            revision: 0,
            source,
            units: "mm".into(),
            frame: Frame::default(),
            snapshots: Snapshots::default(),
            values: Values::new(),
            features: vec![],
            regions: vec![],
            setups: vec![],
            operations: vec![],
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported project schema version: {}",
                self.schema_version
            ));
        }
        if self.id.is_empty() || self.source.content_hash.is_empty() {
            return Err("project id and source contentHash are required".into());
        }
        if self.revision > 9_007_199_254_740_991 {
            return Err("project revision must be a JavaScript safe integer".into());
        }
        if self.units != "mm" {
            return Err("project coordinates must use millimeters".into());
        }
        validate_frame(&self.frame)?;
        validate_values(&self.values)?;
        let entities = self
            .features
            .iter()
            .map(|item| &item.entity)
            .chain(self.regions.iter().map(|item| &item.entity))
            .chain(self.setups.iter().map(|item| &item.entity))
            .chain(self.operations.iter().map(|item| &item.entity));
        let mut ids = BTreeSet::new();
        for entity in entities {
            if entity.id.is_empty() || !ids.insert(&entity.id) {
                return Err(format!(
                    "duplicate or missing durable entity id: {}",
                    entity.id
                ));
            }
            validate_values(&entity.values)?;
        }
        for geometry in self
            .features
            .iter()
            .filter_map(|item| item.geometry.as_ref())
            .chain(
                self.regions
                    .iter()
                    .filter_map(|item| item.geometry.as_ref()),
            )
        {
            if geometry.source_hash.is_empty() || geometry.resolution.source_hash.is_empty() {
                return Err("geometry sourceHash is required".into());
            }
        }
        for setup in &self.setups {
            validate_frame(&setup.frame)?;
            for fixture in &setup.fixtures {
                if fixture.id.is_empty()
                    || !fixture.id.bytes().enumerate().all(|(index, byte)| {
                        byte.is_ascii_alphanumeric()
                            || (index > 0 && [b'_', b'.', b':', b'-'].contains(&byte))
                    })
                    || !ids.insert(&fixture.id)
                {
                    return Err(format!(
                        "invalid or duplicate durable fixture id: {}",
                        fixture.id
                    ));
                }
                let FixtureShape::Box { size } = fixture.shape;
                if !size
                    .into_iter()
                    .all(|dimension| dimension.is_finite() && dimension > 0.)
                {
                    return Err(format!(
                        "{} box requires positive millimeter dimensions",
                        fixture.id
                    ));
                }
                validate_frame(&fixture.frame)?;
            }
        }
        for refs in self.regions.iter().map(|item| &item.feature_ids).chain(
            self.operations
                .iter()
                .flat_map(|item| [&item.feature_ids, &item.region_ids]),
        ) {
            let mut seen = BTreeSet::new();
            if refs.iter().any(|id| id.is_empty() || !seen.insert(id)) {
                return Err("empty or duplicate entity references".into());
            }
        }
        if self
            .operations
            .iter()
            .any(|item| item.setup_id.as_ref().is_some_and(String::is_empty))
        {
            return Err("empty setup reference".into());
        }
        Ok(())
    }

    pub fn from_json(input: &str) -> Result<Self, String> {
        let mut value: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
        match value.get("schemaVersion").and_then(Value::as_u64) {
            Some(0) => {
                let source = value
                    .get_mut("source")
                    .and_then(Value::as_object_mut)
                    .ok_or("missing source")?;
                if !source.contains_key("contentHash") {
                    let hash = source.get("hash").cloned().ok_or("missing source hash")?;
                    source.insert("contentHash".into(), hash);
                }
                source.remove("hash");
                value["schemaVersion"] = json!(SCHEMA_VERSION);
                value
                    .as_object_mut()
                    .ok_or("project must be an object")?
                    .entry("values")
                    .or_insert(json!({}));
                for name in ["features", "regions", "setups", "operations"] {
                    for entity in value
                        .get_mut(name)
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        let object = entity.as_object_mut().ok_or("entity must be an object")?;
                        object.entry("detectionStatus").or_insert(json!("current"));
                        if let Some(geometry) = object.get_mut("geometry").filter(|v| !v.is_null())
                        {
                            let hash = geometry["sourceHash"].clone();
                            let part = geometry["partId"].clone();
                            let resolution = geometry
                                .get_mut("resolution")
                                .and_then(Value::as_object_mut)
                                .ok_or("missing geometry resolution")?;
                            resolution.entry("sourceHash").or_insert(hash);
                            resolution.entry("partId").or_insert(part);
                        }
                    }
                }
            }
            Some(1) => (),
            other => return Err(format!("unsupported project schema version: {other:?}")),
        }
        for (collection, fields) in [
            ("features", &["geometry"][..]),
            ("regions", &["geometry", "featureIds"][..]),
            ("setups", &["frame", "fixtures"][..]),
            (
                "operations",
                &["setupId", "featureIds", "regionIds", "enabled"][..],
            ),
        ] {
            for entity in value
                .get(collection)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let object = entity.as_object().ok_or("entity must be an object")?;
                if object.keys().any(|key| {
                    !["id", "origin", "sourceKey", "detectionStatus", "values"]
                        .contains(&key.as_str())
                        && !fields.contains(&key.as_str())
                }) {
                    return Err(format!(
                        "{collection} contains non-authoritative entity fields"
                    ));
                }
            }
        }
        let mut document: Self =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        document.validate()?;
        document.invalidate_changed_geometry();
        Ok(document)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|error| error.to_string())
    }

    /// Preserve original geometry identity while making stale resolution explicit.
    pub fn invalidate_changed_geometry(&mut self) {
        for geometry in self
            .features
            .iter_mut()
            .filter_map(|item| item.geometry.as_mut())
            .chain(
                self.regions
                    .iter_mut()
                    .filter_map(|item| item.geometry.as_mut()),
            )
        {
            if geometry.resolution.source_hash != self.source.content_hash
                || geometry.resolution.part_id != self.source.selected_part
            {
                geometry.resolution.status = ResolutionStatus::Missing;
                geometry.resolution.entity_keys.clear();
                geometry.resolution.candidates.clear();
            }
        }
    }

    /// Same canonical algorithm as packages/project: keys sorted as UTF-16,
    /// numbers represented by normalized IEEE-754 bits, and FNV-1a 64-bit.
    /// This is an invalidation checksum; source hashes are supplied independently.
    pub fn fingerprint(&self) -> Result<String, String> {
        self.validate()?;
        let mut value = serde_json::to_value(self).map_err(|error| error.to_string())?;
        let object = value.as_object_mut().ok_or("project must be an object")?;
        object.remove("id");
        object.remove("revision");
        let mut canonical = String::new();
        fingerprint_text(&value, &mut canonical)?;
        let hash = canonical
            .bytes()
            .fold(14_695_981_039_346_656_037_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
            });
        Ok(format!("fnv1a64:{hash:016x}"))
    }

    pub fn stamp(&self, request_id: impl Into<String>) -> Result<InputStamp, String> {
        Ok(InputStamp {
            request_id: request_id.into(),
            project_id: self.id.clone(),
            project_revision: self.revision,
            source_hash: self.source.content_hash.clone(),
            project_fingerprint: self.fingerprint()?,
            generation_id: None,
        })
    }

    pub fn generation_issues(&self) -> Result<Vec<GenerationIssue>, String> {
        self.validate()?;
        let features: BTreeMap<_, _> = self
            .features
            .iter()
            .map(|item| (item.entity.id.as_str(), item))
            .collect();
        let regions: BTreeMap<_, _> = self
            .regions
            .iter()
            .map(|item| (item.entity.id.as_str(), item))
            .collect();
        let setups: BTreeMap<_, _> = self
            .setups
            .iter()
            .map(|item| (item.entity.id.as_str(), item))
            .collect();
        let mut issues = vec![];
        for operation in self.operations.iter().filter(|item| item.enabled) {
            let mut issue = |id: Option<&str>, reason: &str| {
                issues.push(GenerationIssue {
                    operation_id: operation.entity.id.clone(),
                    entity_id: id.map(String::from),
                    reason: reason.into(),
                })
            };
            if operation.entity.detection_status != DetectionStatus::Current {
                issue(Some(&operation.entity.id), "unavailable operation");
            }
            if !operation
                .setup_id
                .as_deref()
                .and_then(|id| setups.get(id))
                .is_some_and(|setup| setup.entity.detection_status == DetectionStatus::Current)
            {
                issue(operation.setup_id.as_deref(), "missing setup");
            }
            if let Some(setup) = operation.setup_id.as_deref().and_then(|id| setups.get(id)) {
                for fixture in &setup.fixtures {
                    let z = fixture.frame.z_axis;
                    if z[0].abs() >= 1e-6 || z[1].abs() >= 1e-6 || (z[2].abs() - 1.).abs() >= 1e-6 {
                        issue(Some(&fixture.id), "unsupported tilted fixture");
                    }
                }
            }
            let mut check_feature = |id: &str| match features.get(id) {
                Some(feature) => {
                    if let Some(reason) =
                        geometry_issue(&feature.entity, feature.geometry.as_ref(), &self.source)
                    {
                        issue(Some(id), reason);
                    }
                }
                None => issue(Some(id), "missing target"),
            };
            for id in &operation.feature_ids {
                check_feature(id);
            }
            // End this borrow before checking regions, which can add their own issues.
            for id in &operation.region_ids {
                match regions.get(id.as_str()) {
                    Some(region) => {
                        if let Some(reason) =
                            geometry_issue(&region.entity, region.geometry.as_ref(), &self.source)
                        {
                            issue(Some(id), reason);
                        }
                        for feature_id in &region.feature_ids {
                            match features.get(feature_id.as_str()) {
                                Some(feature) => {
                                    if let Some(reason) = geometry_issue(
                                        &feature.entity,
                                        feature.geometry.as_ref(),
                                        &self.source,
                                    ) {
                                        issue(Some(feature_id), reason);
                                    }
                                }
                                None => issue(Some(feature_id), "missing target"),
                            }
                        }
                    }
                    None => issue(Some(id), "missing target"),
                }
            }
        }
        Ok(issues)
    }

    pub fn resolved_plan(&self) -> Result<Value, String> {
        self.resolved_plan_with_inputs(&BTreeMap::new(), &BTreeMap::new(), &json!({}), None)
    }

    /// Fresh mesh/toolpath prerequisites are overlaid at request time, never saved.
    pub fn resolved_plan_with_inputs(
        &self,
        feature_bindings: &BTreeMap<String, Vec<String>>,
        operation_inputs: &BTreeMap<String, Value>,
        metadata: &Value,
        input_stamp: Option<&InputStamp>,
    ) -> Result<Value, String> {
        let issues = self.generation_issues()?;
        if !issues.is_empty() {
            return Err(format!(
                "enabled operations have unresolved targets: {}",
                serde_json::to_string(&issues).map_err(|error| error.to_string())?
            ));
        }
        for (id, keys) in feature_bindings {
            if !self.features.iter().any(|feature| &feature.entity.id == id)
                || keys.iter().any(String::is_empty)
            {
                return Err(format!(
                    "derived binding references an unknown feature or invalid source geometry key: {id}"
                ));
            }
        }
        if !feature_bindings.is_empty()
            || !operation_inputs.is_empty()
            || metadata.as_object().is_some_and(|map| !map.is_empty())
        {
            let stamp = input_stamp.ok_or("derived geometry requires a current input stamp")?;
            if stamp.project_id != self.id
                || stamp.project_revision != self.revision
                || stamp.source_hash != self.source.content_hash
                || stamp.project_fingerprint != self.fingerprint()?
            {
                return Err(
                    "derived geometry does not match current project/source/part revision".into(),
                );
            }
        }
        for (id, input) in operation_inputs {
            if !self
                .operations
                .iter()
                .any(|operation| &operation.entity.id == id)
            {
                return Err(format!(
                    "derived geometry references unknown operation {id}"
                ));
            }
            let object = input
                .as_object()
                .ok_or("derived operation input must be an object")?;
            if object
                .keys()
                .any(|key| !["positions", "indices", "surface_error_mm"].contains(&key.as_str()))
            {
                return Err("derived operation inputs may contain only positions, indices, and surface_error_mm".into());
            }
        }
        let mut plan =
            json!({"version": 1, "covered_by_roughing": [], "skipped": [], "warnings": []})
                .as_object()
                .cloned()
                .unwrap_or_default();
        if let Some(metadata) = metadata.as_object() {
            plan.extend(metadata.clone());
        }
        plan.extend(resolved_values(&self.values));
        plan.insert("format".into(), json!("specify-cam-plan"));
        plan.insert("units".into(), json!("mm"));
        plan.insert(
            "source".into(),
            serde_json::to_value(&self.source).map_err(|error| error.to_string())?,
        );
        plan.insert(
            "frame".into(),
            serde_json::to_value(&self.frame).map_err(|error| error.to_string())?,
        );
        let region_value = |region: &Region| -> Value {
            let mut value = resolved_values(&region.entity.values);
            value.insert("id".into(), json!(region.entity.id));
            value.insert("featureIds".into(), json!(region.feature_ids));
            value.insert("geometry".into(), json!(region.geometry));
            value.insert(
                "fieldOrigins".into(),
                json!(field_origins(&region.entity.values)),
            );
            Value::Object(value)
        };
        let feature_value = |feature: &Feature| -> Value {
            let mut value = resolved_values(&feature.entity.values);
            value.insert("id".into(), json!(feature.entity.id));
            value.insert("sourceKey".into(), json!(feature.entity.source_key));
            value.insert("geometry".into(), json!(feature.geometry));
            value.insert(
                "fieldOrigins".into(),
                json!(field_origins(&feature.entity.values)),
            );
            Value::Object(value)
        };
        plan.insert(
            "features".into(),
            Value::Array(self.features.iter().map(feature_value).collect()),
        );
        plan.insert(
            "regions".into(),
            Value::Array(self.regions.iter().map(region_value).collect()),
        );
        plan.insert(
            "setups".into(),
            Value::Array(
                self.setups
                    .iter()
                    .map(|setup| {
                        let mut value = resolved_values(&setup.entity.values);
                        value.insert("id".into(), json!(setup.entity.id));
                        value.insert("frame".into(), json!(setup.frame));
                        value.insert("fixtures".into(), json!(setup.fixtures));
                        value.insert(
                            "operations".into(),
                            Value::Array(
                                self.operations
                                    .iter()
                                    .filter(|operation| {
                                        operation.enabled
                                            && operation.setup_id.as_deref()
                                                == Some(setup.entity.id.as_str())
                                    })
                                    .map(|operation| {
                                        let mut op = Map::new();
                                        if let Some(input) = operation_inputs
                                            .get(&operation.entity.id)
                                            .and_then(Value::as_object)
                                        {
                                            op.extend(input.clone());
                                        }
                                        op.extend(resolved_values(&operation.entity.values));
                                        op.insert("id".into(), json!(operation.entity.id));
                                        op.insert(
                                            "featureIds".into(),
                                            json!(operation.feature_ids),
                                        );
                                        op.insert(
                                            "fieldOrigins".into(),
                                            json!(field_origins(&operation.entity.values)),
                                        );
                                        op.insert("regionIds".into(), json!(operation.region_ids));
                                        let regions: Vec<_> = operation
                                            .region_ids
                                            .iter()
                                            .filter_map(|id| {
                                                self.regions
                                                    .iter()
                                                    .find(|region| &region.entity.id == id)
                                            })
                                            .collect();
                                        let target_ids: Vec<_> = operation
                                            .feature_ids
                                            .iter()
                                            .chain(
                                                regions
                                                    .iter()
                                                    .flat_map(|region| region.feature_ids.iter()),
                                            )
                                            .collect();
                                        let mut keys = vec![];
                                        let mut definitions = vec![];
                                        let mut seen_definitions = BTreeSet::new();
                                        for id in target_ids {
                                            if seen_definitions.insert(id) {
                                                if let Some(feature) = self
                                                    .features
                                                    .iter()
                                                    .find(|feature| &feature.entity.id == id)
                                                {
                                                    definitions.push(feature_value(feature));
                                                }
                                            }
                                            let binding = feature_bindings
                                                .get(id)
                                                .cloned()
                                                .unwrap_or_else(|| {
                                                    self.features
                                                        .iter()
                                                        .find(|feature| &feature.entity.id == id)
                                                        .and_then(|feature| {
                                                            feature.geometry.as_ref()
                                                        })
                                                        .map(|geometry| {
                                                            geometry.resolution.entity_keys.clone()
                                                        })
                                                        .unwrap_or_default()
                                                });
                                            for key in binding {
                                                if !keys.contains(&key) {
                                                    keys.push(key);
                                                }
                                            }
                                        }
                                        op.insert("features".into(), json!(keys));
                                        op.insert(
                                            "featureDefinitions".into(),
                                            Value::Array(definitions),
                                        );
                                        op.insert(
                                            "regions".into(),
                                            Value::Array(
                                                regions.into_iter().map(region_value).collect(),
                                            ),
                                        );
                                        Value::Object(op)
                                    })
                                    .collect(),
                            ),
                        );
                        Value::Object(value)
                    })
                    .collect(),
            ),
        );
        Ok(Value::Object(plan))
    }
}

fn validate_values(values: &Values) -> Result<(), String> {
    const DERIVED: [&str; 12] = [
        "mesh",
        "triangles",
        "positions",
        "normals",
        "indices",
        "surface_error_mm",
        "toolpath",
        "toolpaths",
        "gcode",
        "generated",
        "results",
        "processed",
    ];
    if let Some(field) = values
        .keys()
        .find(|field| DERIVED.contains(&field.as_str()))
    {
        return Err(format!("{field} is generated output, not project intent"));
    }
    Ok(())
}

fn validate_frame(frame: &Frame) -> Result<(), String> {
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis];
    let cross = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    if !frame
        .origin
        .iter()
        .chain(x.iter())
        .chain(y.iter())
        .chain(z.iter())
        .all(|n| n.is_finite())
        || ![x, y, z]
            .into_iter()
            .all(|axis| (dot(axis, axis) - 1.).abs() < 1e-6)
        || ![dot(x, y), dot(y, z), dot(z, x)]
            .into_iter()
            .all(|n| n.abs() < 1e-6)
        || dot(cross, z) <= 1. - 1e-6
    {
        return Err("frame must be finite, orthonormal and right-handed".into());
    }
    Ok(())
}

fn geometry_issue(
    entity: &Entity,
    geometry: Option<&GeometryReference>,
    source: &Source,
) -> Option<&'static str> {
    if entity.detection_status != DetectionStatus::Current {
        return Some("unavailable target");
    }
    let Some(geometry) = geometry else {
        return Some("missing geometry");
    };
    if geometry.resolution.source_hash != source.content_hash
        || geometry.resolution.part_id != source.selected_part
    {
        return Some("missing source geometry");
    }
    match geometry.resolution.status {
        ResolutionStatus::Resolved => None,
        ResolutionStatus::Missing => Some("missing"),
        ResolutionStatus::Ambiguous => Some("ambiguous"),
    }
}

fn fingerprint_text(value: &Value, out: &mut String) -> Result<(), String> {
    match value {
        Value::Number(number) => {
            let number = number
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or("project numbers must be finite")?;
            out.push_str(&format!(
                "n{:016x}",
                if number == 0. { 0. } else { number }.to_bits()
            ));
        }
        Value::Array(values) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                fingerprint_text(value, out)?;
            }
            out.push(']');
        }
        Value::Object(values) => {
            out.push('{');
            let mut keys: Vec<_> = values.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).map_err(|error| error.to_string())?);
                out.push(':');
                fingerprint_text(&values[key], out)?;
            }
            out.push('}');
        }
        _ => out.push_str(&serde_json::to_string(value).map_err(|error| error.to_string())?),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../../packages/project/example-project.json");
    const FINGERPRINT: &str =
        include_str!("../../../packages/project/example-project.fingerprint.txt");
    fn example() -> ProjectDocument {
        ProjectDocument::from_json(EXAMPLE).expect("shared project fixture")
    }

    #[test]
    fn native_browser_roundtrip_and_fingerprint_are_identical() {
        let project = example();
        assert_eq!(project.fingerprint().unwrap(), FINGERPRINT.trim());
        assert_eq!(project.source.selected_part.as_deref(), Some("0"));
        assert!(project.source.content_hash.starts_with("sha256:"));
        assert_eq!(
            ProjectDocument::from_json(&project.to_json().unwrap()).unwrap(),
            project
        );
        let plan = project.resolved_plan().unwrap();
        assert_eq!(plan["format"], "specify-cam-plan");
        assert_eq!(
            plan["setups"][0]["operations"][0]["id"],
            "operation-plate-hole-A"
        );
        assert_eq!(
            plan["setups"][0]["operations"][0]["featureIds"][0],
            "feature-plate-hole-A"
        );
        assert_eq!(plan["setups"][0]["operations"][0]["features"][0], "holes:0");
        assert_eq!(
            plan["setups"][0]["fixtures"],
            json!(project.setups[0].fixtures)
        );
    }

    #[test]
    fn null_override_is_distinct_from_absent_and_reset_to_auto() {
        let mut value = ValueLayers::default();
        value.set(Origin::Auto, json!(1000));
        value.set(Origin::Tool, json!(2000));
        value.set(Origin::User, Value::Null);
        let decoded: ValueLayers =
            serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
        assert_eq!(decoded.resolved(), Some((&Value::Null, Origin::User)));
        value.reset_to_auto();
        assert_eq!(value.resolved(), Some((&json!(1000), Origin::Auto)));
        assert!(ValueLayers::default().resolved().is_none());
    }

    #[test]
    fn missing_ambiguous_and_dangling_targets_survive_save_but_refuse_generation() {
        let mut project = example();
        project.features[0]
            .geometry
            .as_mut()
            .unwrap()
            .resolution
            .status = ResolutionStatus::Ambiguous;
        assert!(project.resolved_plan().unwrap_err().contains("ambiguous"));
        let reopened = ProjectDocument::from_json(&project.to_json().unwrap()).unwrap();
        assert_eq!(
            reopened.operations[0].entity.id,
            project.operations[0].entity.id
        );
        project.features.clear();
        assert!(
            project
                .generation_issues()
                .unwrap()
                .iter()
                .any(|issue| issue.reason == "missing target")
        );
        assert!(project.to_json().is_ok());
        project.operations[0].enabled = false;
        assert!(project.resolved_plan().is_ok());
    }

    #[test]
    fn scene_edits_change_fingerprint_and_tilt_is_an_explicit_readiness_gap() {
        let mut project = example();
        let initial = project.fingerprint().unwrap();
        project.setups[0].fixtures[0].frame.origin[1] += 1.;
        assert_ne!(project.fingerprint().unwrap(), initial);
        assert_eq!(
            ProjectDocument::from_json(&project.to_json().unwrap())
                .unwrap()
                .setups[0]
                .fixtures[0]
                .id,
            "plate-vise-body"
        );
        project.setups[0].fixtures[0].frame = Frame {
            origin: [0.; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 0., 1.],
            z_axis: [0., -1., 0.],
        };
        assert!(
            project
                .generation_issues()
                .unwrap()
                .iter()
                .any(|issue| issue.reason == "unsupported tilted fixture")
        );
        assert!(project.resolved_plan().is_err());
    }

    #[test]
    fn stale_source_binding_is_preserved_but_marked_missing() {
        let mut project = example();
        let original = project.features[0]
            .geometry
            .as_ref()
            .unwrap()
            .source_hash
            .clone();
        project.source.content_hash = "sha256:replacement".into();
        let reopened = ProjectDocument::from_json(&project.to_json().unwrap()).unwrap();
        let geometry = reopened.features[0].geometry.as_ref().unwrap();
        assert_eq!(geometry.source_hash, original);
        assert_eq!(geometry.resolution.status, ResolutionStatus::Missing);
        assert!(reopened.resolved_plan().is_err());
    }

    #[test]
    fn generated_geometry_requires_current_stamp_and_cannot_override_intent() {
        let mut project = example();
        let stamp = project.stamp("request").unwrap();
        let id = project.operations[0].entity.id.clone();
        let mut inputs = BTreeMap::from([(
            id.clone(),
            json!({"positions": [0., 0., 0.], "indices": [0, 0, 0]}),
        )]);
        assert!(
            project
                .resolved_plan_with_inputs(&BTreeMap::new(), &inputs, &json!({}), None)
                .is_err()
        );
        assert!(
            project
                .resolved_plan_with_inputs(&BTreeMap::new(), &inputs, &json!({}), Some(&stamp))
                .is_ok()
        );
        project.operations[0]
            .entity
            .values
            .entry("depth".into())
            .or_default()
            .set(Origin::User, json!(2));
        assert!(
            project
                .resolved_plan_with_inputs(&BTreeMap::new(), &inputs, &json!({}), Some(&stamp))
                .is_err()
        );
        let fresh = project.stamp("fresh").unwrap();
        inputs.insert(id, json!({"depth": 99, "tool": "old"}));
        assert!(
            project
                .resolved_plan_with_inputs(&BTreeMap::new(), &inputs, &json!({}), Some(&fresh))
                .is_err()
        );
        assert!(!project.to_json().unwrap().contains("positions"));
    }

    #[test]
    fn explicit_migration_preserves_ids_and_unknown_schemas_and_generated_plans_refuse() {
        let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
        value["schemaVersion"] = json!(0);
        value["source"]["hash"] = value["source"]["contentHash"].clone();
        value["source"]
            .as_object_mut()
            .unwrap()
            .remove("contentHash");
        value["operations"][0]
            .as_object_mut()
            .unwrap()
            .remove("detectionStatus");
        let migrated = ProjectDocument::from_json(&value.to_string()).unwrap();
        assert_eq!(migrated.operations[0].entity.id, "operation-plate-hole-A");
        value["schemaVersion"] = json!(99);
        assert!(ProjectDocument::from_json(&value.to_string()).is_err());
        assert!(
            ProjectDocument::from_json(r#"{"format":"specify-cam-plan","setups":[]}"#).is_err()
        );
        let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
        value["generated"] = json!({"jobs": []});
        assert!(ProjectDocument::from_json(&value.to_string()).is_err());
    }
}
