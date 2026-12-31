//! Native STEP recognition, the job model, and canonical strategy dispatch.

pub mod authoring;
mod axial_selection;
#[cfg(test)]
mod boundary_tests;
pub use axial_selection::{
    AxialMode, AxialOrder, AxialPoint, AxialSelection, AxialSite, AxialSpan, DiameterRange,
};
pub mod bodies;
mod catalogs;
pub mod chain;
pub mod cutting;
pub mod engine;
pub use engine::spec;
pub use engine::spec::targets::axial_selection;
mod drill_exit;
mod feature_coverage;
mod linked_chains;
use crate::spec::OpKind;
use linked_chains::normalize_operations;
pub mod feature_groups;
pub mod finish_selection;
pub mod fixtures;
pub mod freeform;
pub mod geometry_identity;
pub mod intent;
pub mod job;
mod job_policy;
mod model;
mod operation_metadata;
use operation_targets::BoundaryCapture;
pub use operation_targets::{ChainReturn, OpenAreaBoundary, OpenClosure};
mod operation_settings;
mod operation_targets;
pub use linked_chains::ChainUse;
pub use operation_settings::{
    FinishAllowance, OperationPreferences, OperationTargets, TargetFilter,
};
pub use operation_targets::{ChainSide, FaceContourLoops, FaceContours, GeometryChain};
mod part_model;
mod region;
mod roughing_projection;
mod step_placement;
mod step_source;
mod thread_recognition;
pub use part_model::PartModel;
mod machine_fit;
pub use machine_fit::MachineFit;
pub mod plan;
mod plan_warning;
mod projection;
pub use plan_warning::{PlanWarning, PlanWarningCode, WarningTarget};
mod omissions;
mod outcome;
use omissions::coverage_warning;
pub use outcome::RetainedOperation;
mod problems;
mod publication;
pub mod reimport;
pub mod rotary_plan;
mod seams;
mod settings;
mod stickout;
mod ties;
pub mod timing;
pub mod tool_axis;
pub mod traces;
pub mod verification;
mod workholding;

pub use catalogs::job_library as effective_tool_library;
pub use catalogs::{MachineCatalog, machines_in_directory};
pub use chipwise_ops_rotary::indexed::Orientation;
pub use model::{
    BarAxis, BarBlank, Bounds, Coolant, DEFAULT_FINISH_TOLERANCE_MM, GeometryFrame, Job, Operation,
    OperationRegion, Origin, OriginAxis, OriginXY, OriginZ, Place, Reference, RotaryLine, Setup,
    SetupAxes, SetupAxis, SetupFixture, Size, StepFrame, StepReference, Stock, StockAccuracy,
    ToolLibrary, Workholding,
};
pub use settings::{
    CoolantCause, CoolantMissing, CoolantRequest, JobPreferences, MachineOverrides, ToolSelection,
    coolant_name,
};

pub use fixtures::{Fixture, FixtureKind, Fixtures};

pub use chipwise_camcore::pipeline::CancellationToken;
use chipwise_camcore::pipeline::{Omission, OmittedCut};
pub use chipwise_chain::{ValidatedPaths, ValidatedToolpath};
use chipwise_post::{PostOptions, tcp};
use chipwise_toolpath::{CoolantMode, Span};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use spec::targets as strategy_targets;
use specify_core::{api, mesh, part};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

pub struct Part {
    /// Checked STEP topology. Only synthetic in-memory fixtures omit it.
    #[doc(hidden)]
    pub model: Option<PartModel>,
    pub sha256: String,
    pub bbox: Bounds,
    pub analysis: Value,
    pub mesh: Value,
}

impl Part {
    /// Host-supplied analysis, mesh and selected faces can differ for the same STEP bytes.
    #[doc(hidden)]
    pub fn geometry_key(&self) -> Option<[u8; 32]> {
        traces::input_key(&(
            &self.sha256,
            self.bbox,
            &self.analysis,
            &self.mesh,
            self.model.as_ref().map(PartModel::identity_key),
        ))
    }

    /// Explicit nominal deflection ceiling used to import the STEP. This
    /// request is distinct from the deflection and buffers of the mesh.
    pub fn mesh_limit_mm(&self) -> Option<f64> {
        self.model.as_ref()?.mesh_limit_mm
    }

    /// Restore a cached STEP analysis through the same checks as a cold import.
    #[doc(hidden)]
    pub fn from_cached_import(
        source: Arc<Vec<u8>>,
        sha256: String,
        bbox: Bounds,
        analysis: Value,
        mesh: Value,
    ) -> Result<Self, String> {
        Self::from_cached_import_with_mesh_limit(source, sha256, bbox, analysis, mesh, None)
    }

    /// Restore a cached STEP import with the limit recorded by its host.
    #[doc(hidden)]
    pub fn from_cached_import_with_mesh_limit(
        source: Arc<Vec<u8>>,
        sha256: String,
        bbox: Bounds,
        mut analysis: Value,
        mesh: Value,
        mesh_limit_mm: Option<f64>,
    ) -> Result<Self, String> {
        if format!("{:x}", Sha256::digest(source.as_slice())) != sha256 {
            return Err("Cached STEP analysis is for different source bytes".into());
        }
        let bbox = bbox.validate("part")?;
        let identity =
            geometry_identity::GeometryIdentity::deserialize(&analysis["geometry_identity"])
                .map_err(|error| format!("Cached STEP geometry identity: {error}"))?;
        let model = PartModel::new(
            source,
            &sha256,
            bbox,
            &mut analysis,
            &mesh,
            identity,
            mesh_limit_mm,
        )?;
        Ok(Self {
            model: Some(model),
            sha256,
            bbox,
            analysis,
            mesh,
        })
    }

    pub(crate) fn step_source(&self) -> Option<&step_source::StepSource> {
        self.model.as_ref().map(|model| &model.source)
    }

    pub fn summary(&self) -> Value {
        let mut features = BTreeMap::<&str, usize>::new();
        for family in self.analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|feature| feature["family"].as_str())
        {
            *features.entry(family).or_default() += 1;
        }
        json!({
            "sha256": self.sha256,
            "bbox": self.bbox,
            "features": features,
            "mesh": self.mesh,
            "faces": self.analysis["faces"],
        })
    }
}

/// The widest leg of a modeled chamfer, in millimetres. A bevel wider than
/// this is a face of the part, such as the 30° face of `angled-hole.step`
/// with a hole in it, and is machined as one, not chamfered.
const MAX_CHAMFER_LEG_MM: f64 = 5.0;

/// Leave the recognized chamfers wider than [MAX_CHAMFER_LEG_MM] as plain
/// faces.
fn drop_wide_bevels(analysis: &mut Value) {
    if let Some(features) = analysis["features"].as_array_mut() {
        features.retain(|feature| {
            let record = &feature["record"];
            !matches!(
                feature["family"].as_str(),
                Some("chamfers" | "oriented_chamfers")
            ) || ["leg1", "leg2"]
                .iter()
                .filter_map(|leg| record[leg].as_f64())
                .all(|leg| leg <= MAX_CHAMFER_LEG_MM)
        });
    }
}

/// Normal STEP tessellation ceiling, in millimetres.
pub const DEFAULT_MESH_LIMIT_MM: f64 = 0.04;
/// Finest supported STEP tessellation ceiling, in millimetres.
pub const MIN_MESH_LIMIT_MM: f64 = 0.0001;

// Every solid offered for machining, workholding or stock needs the same
// tessellation and seam stitching, including other products of a STEP.
fn stitched_mesh(loaded: &part::LoadedPart, limit_mm: f64) -> Result<Value, String> {
    // Use a tighter tessellation when STEP's nominal deflection exceeds the limit.
    let deflection = mesh::deflection(loaded).min(limit_mm);
    seams::mesh(loaded, deflection)
}

pub fn analyse_step(bytes: &[u8]) -> Result<Part, String> {
    analyse_step_product(bytes, None)
}

/// Analyse one product of a STEP file: the one named, or for a file of
/// several (an assembly of one product per body) the one with the most
/// faces. Machine its first occurrence in STEP document coordinates.
/// Other occurrences and products use the same frame for stock and fixtures.
pub fn analyse_step_product(bytes: &[u8], product: Option<usize>) -> Result<Part, String> {
    analyse_product(bytes, product, None)
}

/// As [analyse_step], with a tighter ceiling on nominal triangle deflection.
/// The minimum supported limit is 0.0001 mm; smaller or non-finite limits
/// are refused. Mesh positions keep kernel precision. A limit above the
/// default does not coarsen the default mesh.
pub fn analyse_step_with_mesh_limit(bytes: &[u8], limit_mm: f64) -> Result<Part, String> {
    analyse_step_product_with_mesh_limit(bytes, None, limit_mm)
}

/// As [analyse_step_with_mesh_limit], for a selected product of an assembly.
pub fn analyse_step_product_with_mesh_limit(
    bytes: &[u8],
    product: Option<usize>,
    limit_mm: f64,
) -> Result<Part, String> {
    if !limit_mm.is_finite() || limit_mm < MIN_MESH_LIMIT_MM {
        return Err(format!(
            "Mesh deflection must be finite and at least {MIN_MESH_LIMIT_MM} mm"
        ));
    }
    analyse_product(bytes, product, Some(limit_mm.min(DEFAULT_MESH_LIMIT_MM)))
}

fn analyse_product(
    bytes: &[u8],
    product: Option<usize>,
    mesh_limit_mm: Option<f64>,
) -> Result<Part, String> {
    let limit_mm = mesh_limit_mm.unwrap_or(DEFAULT_MESH_LIMIT_MM);
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let (file, loaded) = {
        let _timing = timing::stage("STEP parse");
        let file = part::File::of_bytes(std::path::Path::new("uploaded STEP"), bytes.to_vec())
            .map_err(|error| error.to_string())?;
        let product = product.unwrap_or_else(|| bodies::default_product(&file));
        let loaded = step_placement::load_placed_product(&file, Some(product))?;
        (file, loaded)
    };
    let mut analysis = {
        let _timing = timing::stage("STEP analysis");
        let mut analysis = api::analyse(&loaded).map_err(|error| error.to_string())?;
        plan::spline_walls::recognize(&loaded, &mut analysis);
        analysis["recognized_threads"] = json!(crate::thread_recognition::recognized_threads(
            &loaded, &analysis
        ));
        drop_wide_bevels(&mut analysis);
        analysis
    };
    let _timing = timing::stage("STEP mesh");
    let mut mesh = stitched_mesh(&loaded, limit_mm)?;
    let edge_entities = plan::chamfer_edge_data(&loaded, &mut mesh);
    let identity = geometry_identity::GeometryIdentity::from_import(&loaded, edge_entities);
    let [min, max] = serde_json::from_value(mesh["bbox"].clone())
        .map_err(|error| format!("part bounds: {error}"))?;
    let bbox = Bounds { min, max }.validate("part")?;
    let solids: Vec<Vec<usize>> = loaded
        .part
        .solids
        .iter()
        .map(|solid| solid.faces.clone())
        .collect();
    plan::opposed::recognize(&loaded.part, &mut analysis, &mesh);
    if solids.len() == 1 {
        plan::join_prongs(&mut analysis, &mesh)?;
    }
    let product = loaded.binding.part;
    let others = bodies::other_products(&file, product, limit_mm)?;
    analysis["product"] = json!(product);
    analysis["default_product"] = json!(bodies::default_product(&file));
    analysis["geometry_identity"] = json!(&identity);
    let model = PartModel::new(
        loaded.bytes,
        &sha256,
        bbox,
        &mut analysis,
        &mesh,
        identity,
        mesh_limit_mm,
    )?;
    let mut part = Part {
        model: Some(model),
        sha256,
        bbox,
        analysis,
        mesh,
    };
    bodies::record(&mut part, product, &loaded.name, &solids, others);
    Ok(part)
}

#[derive(Clone, Deserialize, Serialize)]
pub struct SetupProgram {
    pub setup: String,
    pub work_offset: String,
    /// Each toolpath with the limits it passed when it was published. It is
    /// written as `toolpaths` and `toolpath_limits`, and read back only by
    /// validating each path again under its own limits.
    #[serde(flatten, with = "publication")]
    pub toolpaths: ValidatedPaths,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub allowances: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub authorized_removal: BTreeMap<String, chipwise_geom::removal::RemovalVolumes>,
    /// Cuts the linker left out of each operation's toolpath, by operation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub omitted: BTreeMap<String, Vec<chipwise_camcore::pipeline::OmittedCut>>,
    /// Geometric XYZABC representatives supplied to indexed lowering.
    /// Query [Planned::rotary_index] for the winding chosen with the rest
    /// of a checked program. Do not substitute that answer into these inputs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rotary_indexes: BTreeMap<String, chipwise_kinematics::Joints>,
    /// Incoming material for checked boundaries, shared with the stock cache.
    #[serde(skip)]
    pub incoming_stock: BTreeMap<String, Arc<dyn chipwise_stockview::StockSnapshot>>,
    /// The stock each operation was planned on, by operation. Empty unless
    /// the planner was asked to record it ([Planner::set_stock_record]).
    #[serde(skip)]
    pub stock_before: BTreeMap<String, Arc<dyn chipwise_stockview::StockSnapshot>>,
    /// The stock this setup starts from, in the part frame, once earlier
    /// setups have cut it. The machine's own bodies clear it (#186).
    #[serde(skip)]
    pub entry_stock: Option<Arc<dyn chipwise_stockview::StockSnapshot>>,
}

#[derive(Clone, serde::Deserialize, Serialize)]
pub struct ExportEligibility {
    pub eligible: bool,
    pub blocking_reasons: Vec<String>,
}

/// One operation's deterministic outcome and its activity during this plan.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct OperationOutcome {
    /// Objective supplied to the generator, even for a successful empty plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intent: Option<Arc<intent::MachiningIntent>>,
    #[serde(flatten)]
    value: Value,
    /// Planner refusal or omission, before setup-frame presentation.
    /// Replay findings are reported separately for emitted motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning_finding: Option<chipwise_finding::Finding>,
    /// Each contact kept on the published path, at its part-frame witness
    /// and on the published move it was found on. Every projection of a
    /// contact is made from this record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    retained_contacts: Vec<chipwise_finding::Finding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    adaptive_gaps: Vec<engine::AdaptiveGap>,
    /// Runtime metadata is excluded from the canonical plan bytes.
    #[serde(skip)]
    pub planning: Option<OperationPlanning>,
}

fn planning_finding(
    outcome: &Value,
    source: Option<chipwise_finding::Finding>,
) -> Option<chipwise_finding::Finding> {
    use chipwise_finding::{Class, Code, Finding, Severity};
    let status = outcome["status"].as_str()?;
    // The refused operation is absent from this program. Report the
    // omission without turning it into a collision on the emitted motion.
    let severity = match status {
        "refused" | "unavailable" => Severity::Warning,
        "skipped" if source.is_some() => Severity::Warning,
        _ => return None,
    };
    let mut finding = source.unwrap_or_else(|| {
        let code = outcome["diagnostic"]["code"]
            .as_str()
            .unwrap_or(if status == "unavailable" {
                "no_strategy"
            } else {
                "invalid_input"
            });
        Finding::new(Code::scoped("plan", code), Class::Unsupported, severity)
    });
    finding.severity = severity;
    finding.op = outcome["id"].as_str().map(str::to_owned);
    finding.setup = outcome["setup"].as_str().map(str::to_owned);
    if finding.detail.is_none() {
        finding.detail = outcome["reason"].as_str().map(str::to_owned);
    }
    Some(finding)
}

const STOCK_COLLISION_OMISSION: &str = "Simulation shows this cut. Because it collides with stock, later toolpaths ignore its stock removal.";

/// Merge a batch of contacts in encounter order. A planning check and
/// the stock replay may report the same station with different wording.
fn retain_contacts(
    kept: &mut Vec<chipwise_finding::Finding>,
    contacts: impl Iterator<Item = chipwise_finding::Finding>,
    setup: &str,
    op: &str,
) {
    let mut seen: HashSet<_> = kept.iter().map(chipwise_finding::Finding::id).collect();
    for mut contact in contacts {
        contact.setup = Some(setup.to_owned());
        contact.op = Some(op.to_owned());
        if seen.insert(contact.id()) {
            kept.push(contact);
        }
    }
}

/// Disabling an unplannable suggestion changes its inclusion in the job.
/// Capture the planning result first, while a refusal and a user-disabled
/// operation are still distinguishable.
fn finish_planning(
    outcome: &mut Value,
    source: Option<chipwise_finding::Finding>,
    switch_off: bool,
) -> Option<chipwise_finding::Finding> {
    let finding = planning_finding(outcome, source);
    if switch_off {
        outcome["status"] = json!("disabled");
    }
    finding
}

impl OperationOutcome {
    /// What this operation aimed to machine. A retained target makes no
    /// claim about the material actually removed.
    pub fn intent(&self) -> Option<&intent::MachiningIntent> {
        self.intent.as_deref()
    }

    /// Fixtures that trimmed this operation's published cutting path.
    pub fn fixture_leftovers(&self) -> impl Iterator<Item = &str> {
        self.value["fixture_leftovers"]
            .as_array()
            .into_iter()
            .filter(move |_| self.value["status"] == "planned")
            .flatten()
            .filter_map(Value::as_str)
    }

    /// Collisions the planner cut out of the path it kept, and the cuts it
    /// left out with them, on a planned operation. Each blocks posting.
    pub fn collision_errors(&self) -> impl Iterator<Item = &Value> {
        self.value["errors"]
            .as_array()
            .into_iter()
            .filter(move |_| self.value["status"] == "planned")
            .flatten()
    }

    /// The contacts kept on the published path, in the order they were
    /// found. Each blocks posting and has its own identity: its witness in
    /// the part frame, its published move and the place on it, and what met
    /// what.
    pub fn retained_contacts(&self) -> &[chipwise_finding::Finding] {
        &self.retained_contacts
    }

    /// Whether the published path is held for collision review: it keeps a
    /// contact, or a collision was cut out of it.
    pub fn holds_collision(&self) -> bool {
        !self.retained_contacts.is_empty() || self.collision_errors().next().is_some()
    }

    /// A clearance hold can include confirmed interference, checks the
    /// planner could not settle, and pieces it left out. Keep those counts
    /// separate, even when all three block the same operation.
    pub fn clearance_summary(&self) -> String {
        use chipwise_finding::Class;
        let mut collisions = 0;
        let mut unresolved = 0;
        let mut other = 0;
        for contact in self.retained_contacts() {
            match contact.class {
                Class::Collision | Class::Gouge => collisions += 1,
                Class::Inconclusive => unresolved += 1,
                _ => other += 1,
            }
        }
        for error in self.collision_errors() {
            if error["code"] == "collision" {
                collisions += 1;
            } else {
                other += 1;
            }
        }
        [
            (collisions, "collision"),
            (unresolved, "unverified clearance check"),
            (other, "toolpath issue"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}{}", if count == 1 { "" } else { "s" }))
        .collect::<Vec<_>>()
        .join(", ")
    }

    /// Trimmed or lifted stretches of the published cutting path.
    pub fn avoidance_leftovers(&self) -> impl Iterator<Item = &Value> {
        self.value["avoidance"]
            .as_array()
            .into_iter()
            .filter(move |_| self.value["status"] == "planned")
            .flatten()
            .filter(|entry| entry["action"] != "tilted")
    }

    /// Whether the plan already says this operation leaves part of its cut
    /// undone: pieces with no clear entry, cuts left out, or stretches
    /// trimmed for a fixture, an avoid zone or a wall.
    pub fn declares_cuts_left_out(&self) -> bool {
        self.collision_errors()
            .any(|error| matches!(error["code"].as_str(), Some("no_entry" | "left_out")))
            || self.fixture_leftovers().next().is_some()
            || self.avoidance_leftovers().next().is_some()
            || self.wall_leftovers().next().is_some()
    }

    /// Named leftovers from the published cutting path: wall and slot
    /// corners it could not reach, through holes a drill left short, and
    /// pieces left out of a path that keeps no collision, or of a finish
    /// skipped because it left out every piece.
    pub fn wall_leftovers(&self) -> impl Iterator<Item = &Value> {
        self.value["wall_leftovers"]
            .as_array()
            .into_iter()
            .filter(move |_| matches!(self.value["status"].as_str(), Some("planned" | "skipped")))
            .flatten()
    }

    /// Stock regions left at the adaptive strategy's certified levels.
    pub fn adaptive_gaps(&self) -> &[engine::AdaptiveGap] {
        &self.adaptive_gaps
    }
}

impl std::ops::Deref for OperationOutcome {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.value
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPlanning {
    pub source: OperationPlanningSource,
    pub time_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationPlanningSource {
    Planned,
    Reused,
}

impl OperationPlanning {
    pub const REUSED: Self = Self {
        source: OperationPlanningSource::Reused,
        time_ms: 0.0,
    };

    pub(crate) fn planned(time: std::time::Duration) -> Self {
        Self {
            source: OperationPlanningSource::Planned,
            time_ms: time.as_secs_f64() * 1000.0,
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct Planned {
    /// Only in memory, never carried by a preview or a changed path.
    #[serde(skip, default = "chain::motion::RotaryBindings::missing")]
    motion: chain::motion::RotaryBindings,
    /// Linker-originated availability. This is never authority to release.
    #[serde(skip)]
    route_choices: Vec<String>,
    pub job: Job,
    pub plan: Value,
    setup_geometry: Arc<Value>,
    pub programs: Vec<SetupProgram>,
    pub operation_outcomes: Vec<OperationOutcome>,
    /// Workholding estimates are advisory for release. The native setup
    /// assessment separately classifies a configuration as OK, WARN or REFUSE.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workholding_findings: Vec<chipwise_finding::Finding>,
    pub warnings: Vec<PlanWarning>,
    pub export: ExportEligibility,
    pub readiness: Value,
    pub effective_post_options: PostOptions,
    #[serde(skip)]
    committed_stock: Option<Arc<dyn chipwise_stockview::StockSnapshot>>,
}

pub const PLAN_CANCELED: &str = "Planning was canceled.";
pub const NO_TOOLPATHS: &str = "no toolpaths yet: no strategies are available";

/// Effective refusal for a draft area. Only an actual tie on the queried
/// receiver supports a local Closest repair. Dependency errors remain Other.
#[derive(Debug)]
pub enum OpenAreaError {
    ClosestTie { chain_index: usize, reason: String },
    Other(String),
}

impl Planned {
    /// This plan's job, setups and settings with other toolpaths in each
    /// setup's program: a preview of a plan still being made, from the
    /// toolpaths finished so far. It has no outcomes of its own.
    pub fn with_toolpaths(&self, mut toolpaths: BTreeMap<String, ValidatedPaths>) -> Self {
        Self {
            job: self.job.clone(),
            plan: self.plan.clone(),
            setup_geometry: Arc::clone(&self.setup_geometry),
            programs: self
                .programs
                .iter()
                .map(|program| SetupProgram {
                    setup: program.setup.clone(),
                    work_offset: program.work_offset.clone(),
                    toolpaths: toolpaths.remove(&program.setup).unwrap_or_default(),
                    allowances: program.allowances.clone(),
                    authorized_removal: program.authorized_removal.clone(),
                    omitted: program.omitted.clone(),
                    rotary_indexes: program.rotary_indexes.clone(),
                    incoming_stock: BTreeMap::new(),
                    stock_before: BTreeMap::new(),
                    entry_stock: program.entry_stock.clone(),
                })
                .collect(),
            operation_outcomes: Vec::new(),
            workholding_findings: Vec::new(),
            warnings: Vec::new(),
            export: self.export.clone(),
            readiness: Value::Null,
            effective_post_options: self.effective_post_options.clone(),
            motion: Default::default(),
            route_choices: vec![],
            committed_stock: None,
        }
    }

    /// In-memory stock after the last accepted canonical toolpath, when
    /// requested with [Planner::plan_with_final_stock].
    pub fn committed_stock(&self) -> Option<&Arc<dyn chipwise_stockview::StockSnapshot>> {
        self.committed_stock.as_ref()
    }

    #[doc(hidden)]
    pub fn has_route_choices(&self, op: &str) -> bool {
        self.route_choices.iter().any(|id| id == op)
    }
    pub fn has_toolpaths(&self) -> bool {
        self.programs
            .iter()
            .any(|setup| !setup.toolpaths.is_empty())
    }

    /// Resolve an edited target selection against the same setup geometry as this plan.
    /// Only a geometry refusal blocks the edit. Tool or cutting-data issues remain editable.
    pub fn validate_target_edit(&self, job: Job, id: &str, part: &Part) -> Result<(), String> {
        self.resolve_target_edit(job, id, part, None)
            .map_err(|e| match e {
                OpenAreaError::Other(reason) | OpenAreaError::ClosestTie { reason, .. } => reason,
            })
    }

    /// Resolve the complete selected area before tool offsets, allowance and
    /// roughing-region intersection. None for a valid pick without an open
    /// planar area chain. Returns the same geometry refusals as validation.
    /// The caller supplies a full draft against this plan's unchanged part
    /// (including sampling), setups, stock, mounting and machine. Resolve
    /// again on any edit, including changes to a linked donor.
    pub fn open_area_boundary(
        &self,
        job: Job,
        id: &str,
        part: &Part,
    ) -> Result<Option<OpenAreaBoundary>, OpenAreaError> {
        let capture = BoundaryCapture::default();
        self.resolve_target_edit(job, id, part, Some(&capture))?;
        Ok(capture.area.into_inner())
    }

    fn resolve_target_edit(
        &self,
        mut job: Job,
        id: &str,
        part: &Part,
        boundary: Option<&BoundaryCapture>,
    ) -> Result<(), OpenAreaError> {
        let mut geometry = (*self.setup_geometry).clone();
        let library = effective_tool_library(&job).map_err(OpenAreaError::Other)?;
        let tools = job::Library::new(&library)
            .map_err(OpenAreaError::Other)?
            .with_max_shank(max_shank(&job));
        normalize_operations(
            &mut geometry,
            &mut job,
            part,
            Some(&tools),
            boundary.map(|out| (id, out)),
        )
        .map_err(OpenAreaError::Other)?;
        let target = geometry["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
            .find(|op| op["id"] == id)
            .ok_or_else(|| OpenAreaError::Other("Geometry selection was not applied. This setup no longer has the operation's geometry.".into()))?;
        if let Some(reason) = target["refusal"].as_str() {
            let reason = format!("Geometry selection was not applied. {reason}");
            return Err(match boundary.and_then(|b| b.tie.get()) {
                Some(chain_index) => OpenAreaError::ClosestTie {
                    chain_index,
                    reason,
                },
                None => OpenAreaError::Other(reason),
            });
        }
        Ok(())
    }
}

pub fn operation_catalog() -> Value {
    Value::Array(
        spec::specs()
            .iter()
            .filter(|strategy| strategy.listed)
            .map(|strategy| {
                let primary = &strategy.ui_kinds[0];
                let fields: Vec<_> = strategy
                    .settings
                    .iter()
                    .map(|setting| setting.native)
                    .collect();
                let mut entry = json!({
                    "id": primary.kind,
                    "display_name": primary.label,
                    "editable_params": fields,
                });
                if !strategy.parameter_condition.is_empty() {
                    entry["parameter_condition"] = Value::Object(
                        strategy
                            .parameter_condition
                            .iter()
                            .map(|&(key, condition)| (key.into(), json!(condition)))
                            .collect(),
                    );
                }
                entry
            })
            .collect(),
    )
}

pub fn unavailable_operation_reason(_kind: &str) -> Option<&'static str> {
    None
}

/// An enabled operation without a strategy would be silently missing from
/// the posted program, so it blocks export until it is disabled.
fn block_unavailable(op: &Operation, unavailable: &mut Vec<(String, Value)>) {
    let text = format!(
        "{} has no strategy yet, so the program would skip it. Disable it to post the other operations.",
        op.name
    );
    unavailable.push((
        format!("{}: {text}", op.id),
        json!({"kind":"unavailable","text":text,"target":{"op":op.id}}),
    ));
}

/// The widest shank the job's machine holds, when its profile says.
fn max_shank(job: &Job) -> Option<f64> {
    job.machine_definition()
        .ok()
        .and_then(|machine| machine.max_shank_diameter)
}

pub fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    Planner::default().plan_preview(part, job)
}

/// One operation is about to be planned.
#[derive(Clone, Copy, Debug)]
pub struct PlanProgress<'a> {
    pub operation: &'a str,
    /// Operations finished in this pass.
    pub done: usize,
    pub total: usize,
    /// Shared tool assemblies can require the operations to be planned again.
    pub pass: usize,
}

type PlanProgressFn = Box<dyn Fn(PlanProgress) + Send>;

/// One operation's toolpath has just been planned, or the operation was
/// refused. A preview only: the plan that is published can still differ,
/// and a later pass can plan it again.
#[derive(Clone, Copy)]
pub struct PlanBuilt<'a> {
    pub operation: &'a str,
    pub kind: &'a str,
    /// The plan's setup record, with its `origin_model` and `rotation`.
    pub setup: &'a Value,
    /// `None` when the operation was refused.
    pub path: Option<&'a ValidatedToolpath>,
    /// The operation's outcome so far: its status, and its reason,
    /// diagnostic and errors when it has them.
    pub outcome: &'a Value,
    /// The contacts kept on `path`, as [OperationOutcome::retained_contacts]
    /// will give them unless a later check adds to them.
    pub contacts: &'a [chipwise_finding::Finding],
    pub pass: usize,
}

type PlanBuiltFn = Box<dyn Fn(PlanBuilt) + Send>;

/// Ordered cutting pieces before linking. For display only. Entries,
/// connections, stock checks and machine clearance may still fail.
/// A later attempt may omit, replace or refuse any piece.
#[derive(Clone, Copy)]
pub struct DraftGeometry<'a> {
    /// Operation ID in this request.
    pub operation: &'a str,
    /// Native operation kind.
    pub kind: &'a str,
    /// Parent setup, as in [PlanBuilt]. The pieces use part coordinates.
    pub setup: &'a Value,
    /// Planning pass, as in [PlanProgress].
    pub pass: usize,
    /// Zero-based draft sequence for this operation in this pass.
    pub attempt: usize,
    /// Separate pieces in scheduled direction. Use each piece's analytic
    /// curves when present, implicit lines otherwise, and its sample axes.
    /// Never infer a connecting move between pieces.
    pub pieces: &'a [chipwise_camcore::pipeline::ResolvedPass],
}

type DraftFn = Arc<dyn Fn(DraftGeometry<'_>) + Send + Sync>;

// The strategy panic guard must never turn an observer unwind into a
// machining refusal, or permit the interrupted operation to be cached.
struct ObserverPanic(Box<dyn std::any::Any + Send>);

fn observe(report: impl FnOnce()) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(report)) {
        std::panic::resume_unwind(Box::new(ObserverPanic(payload)));
    }
}

#[derive(Clone, Copy)]
enum PlanScope<'a> {
    /// Setups, operations and tools without toolpaths.
    Outline,
    /// A read-only calculation requested for one operation. No paths or commits.
    Calculator(&'a str),
    /// Outline explicit candidate setups and keep the ones with work.
    #[cfg(feature = "test-programs")]
    SetupSuggestions,
    Paths {
        final_stock: bool,
        pass: usize,
    },
}

/// Caches STEP target recognition and committed operation results during job edits.
pub struct Planner {
    machine_retry: Option<(String, usize)>,
    contact_backend: chipwise_contact::ContactBackend,
    progress: Option<PlanProgressFn>,
    built: Option<PlanBuiltFn>,
    intent: Option<intent::IntentObserver>,
    draft_geometry: Option<DraftFn>,
    cancellation: CancellationToken,
    operations: engine::operation_cache::OperationCache,
    setups: engine::resolved_setup::SetupTraces,
    stock_builder: Option<Arc<dyn chipwise_stockview::StockBuilder>>,
    record_stock: bool,
}

impl Default for Planner {
    fn default() -> Self {
        Self::with_operations(Default::default())
    }
}

impl Planner {
    /// Recompute this planner's operation, commit and cut tile hits, and
    /// panic on disagreement. Independent planners keep their own mode.
    #[doc(hidden)]
    pub fn verify_read_reuse_for_test(&mut self, enabled: bool) {
        self.operations.commits.set_verify(enabled);
    }

    /// Construct with explicit snapshot and tile cache limits, bypassing
    /// standalone environment settings and the host memory probe.
    pub fn with_stock_cache_bytes(bytes: u64) -> Self {
        Self::with_operations(engine::operation_cache::OperationCache::new(bytes))
    }

    fn with_operations(operations: engine::operation_cache::OperationCache) -> Self {
        Self {
            machine_retry: None,
            contact_backend: Default::default(),
            progress: None,
            built: None,
            intent: None,
            draft_geometry: None,
            cancellation: Default::default(),
            operations,
            setups: Default::default(),
            stock_builder: None,
            record_stock: false,
        }
    }

    /// Plans on the stock `builder` makes from a job's blank, in place of
    /// the built-in stock model. Plans cached under one builder are not
    /// reused under another.
    pub fn with_stock_builder(
        mut self,
        builder: Arc<dyn chipwise_stockview::StockBuilder>,
    ) -> Self {
        // Only native records are known to preserve the entire committed
        // state in a fresh query view, including spindle and diagnostics.
        self.operations.commits.disable_live();
        self.stock_builder = Some(builder);
        self
    }

    /// Reserve part of the tile budget for native material sections.
    /// The snapshot budget is unchanged. Return the store for diagnostics.
    pub fn with_native_sections(
        bytes: u64,
        reserve: usize,
    ) -> (Self, Option<Arc<chipwise_stockview::SectionStore>>) {
        if reserve == 0 || !traces::reuse_enabled() {
            return (Self::with_stock_cache_bytes(bytes), None);
        }
        let reserve = bytes.min(reserve as u64);
        let Some(store) = chipwise_stockview::SectionStore::new(reserve as usize) else {
            return (Self::with_stock_cache_bytes(bytes), None);
        };
        let operations =
            engine::operation_cache::OperationCache::with_limits(bytes, bytes - reserve);
        let mut planner = Self::with_operations(operations);
        planner.stock_builder = Some(Arc::new(engine::stock::Dexels {
            sections: Some(store.clone()),
        }));
        (planner, Some(store))
    }

    /// Start an isolated whole-job trial for a machine refusal. The retry
    /// shares immutable providers and cancellation, but no ordinary path or
    /// stock cache entries and no externally visible preview callbacks.
    #[doc(hidden)]
    pub fn machine_alternative(&self, operation: &str, rank: usize) -> Self {
        let mut trial = Self::without_plan_reuse().with_contact_backend(self.contact_backend);
        if let Some(builder) = self.stock_builder.as_ref() {
            trial = trial.with_stock_builder(builder.clone());
        }
        trial.machine_retry = Some((operation.to_owned(), rank));
        trial.cancellation = self.cancellation.clone();
        trial.record_stock = self.record_stock;
        trial
    }

    /// Selects the contact backend for operations planned by this instance.
    pub fn with_contact_backend(mut self, backend: chipwise_contact::ContactBackend) -> Self {
        self.contact_backend = backend;
        self
    }

    /// A planner that keeps no plan or stock between runs and plans every
    /// operation with its settings' values, for comparing against.
    #[doc(hidden)]
    pub fn without_plan_reuse() -> Self {
        let mut planner = Self::default();
        planner.operations.disable();
        planner
    }

    /// Use a persistent cache for the production registry's canonical paths.
    pub fn with_operation_paths(store: Arc<dyn engine::OperationPathStore>) -> Self {
        let mut planner = Self::default();
        planner.operations.set_path_store(store);
        planner
    }

    /// Keeps the stock each operation is planned on, in
    /// [SetupProgram::stock_before]: the blank until something is cut.
    ///
    /// It changes no toolpath, report or cache hit, only what a plan holds
    /// on to. Each snapshot lives as long as the plan, outside the planner's
    /// cache budget. The built-in stock shares what a cut left unchanged, so
    /// a record costs about what each operation removed; on a job of heavy
    /// roughing that approaches one whole stock per operation.
    pub fn set_stock_record(&mut self, record: bool) {
        self.record_stock = record;
    }

    /// Reports each operation before it is planned. `None` stops the reports.
    pub fn set_progress(&mut self, progress: Option<PlanProgressFn>) {
        self.progress = progress;
    }

    /// Hands over each operation's toolpath as soon as it is planned. `None` stops it.
    pub fn set_built(&mut self, built: Option<PlanBuiltFn>) {
        self.built = built;
    }

    /// Observe provisional targets synchronously before generation. Clear
    /// the observer between requests. Cache hits need no generation.
    pub fn set_intent_observer(&mut self, observer: Option<intent::IntentObserver>) {
        self.intent = observer;
    }

    /// Observe scheduled geometry for direct standard submissions only.
    /// Called synchronously. Later attempts and [PlanBuilt] replace it.
    pub fn set_draft_geometry(&mut self, draft: Option<DraftFn>) {
        self.draft_geometry = draft;
    }

    /// Stops the plans that follow once the token is canceled. They return
    /// [PLAN_CANCELED] and cache nothing from the operation they stopped in.
    pub fn set_cancellation(&mut self, cancellation: CancellationToken) {
        self.cancellation = cancellation;
    }

    #[cfg(feature = "test-programs")]
    /// The setups a part calls for: the top, and each other face whose
    /// features only that face's tool reaches, named by the face, with the
    /// job's origin. A job given these setups and asked for its suggestions
    /// plans what the part's features call for.
    pub fn suggest_setups(
        &mut self,
        part: &Part,
        job: &Job,
        registry: &engine::NextRegistry,
    ) -> Result<Vec<Setup>, String> {
        let mut candidates = job.clone();
        candidates.operations.clear();
        candidates.setups = ["top", "bottom", "front", "back", "left", "right"]
            .into_iter()
            .map(|face| Setup {
                id: face.into(),
                axes: SetupAxes::facing(face).expect("known setup direction"),
                fixture_program: true,
                ..Setup::default()
            })
            .collect();
        let planned = plan_with_assemblies(
            part,
            candidates,
            self,
            registry,
            PlanScope::SetupSuggestions,
            &job_policy::SetupAssemblies::default(),
        )?;
        let mut setups = planned.job.setups;
        for setup in setups.iter_mut().skip(1) {
            setup.secondary_roughing = planned
                .job
                .operations
                .iter()
                .any(|op| op.setup == setup.id && op.kind == OpKind::Roughing);
        }
        Ok(setups)
    }

    #[cfg(feature = "test-programs")]
    /// The job with [`Planner::suggest_setups`]'s setups when it has none of
    /// its own, each offering its suggested operations.
    pub fn with_suggested_setups(&mut self, part: &Part, mut job: Job) -> Result<Job, String> {
        if job.setups.is_empty() {
            job.setups = self.suggest_setups(part, &job, &engine::NextRegistry::default())?;
        } else {
            for setup in &mut job.setups {
                setup.fixture_program = true;
            }
        }
        Ok(job)
    }

    /// Run the cutting calculator for one chosen cutter and operation. The
    /// document, authored overrides and planning defaults remain unchanged.
    pub fn calculate_cut(
        &mut self,
        part: &Part,
        job: Job,
        operation: &str,
        registry: &engine::NextRegistry,
    ) -> Result<Operation, String> {
        let planned = plan_with_assemblies(
            part,
            job,
            self,
            registry,
            PlanScope::Calculator(operation),
            &job_policy::SetupAssemblies::default(),
        )?;
        let op = planned
            .job
            .operations
            .into_iter()
            .find(|op| op.id == operation)
            .ok_or("Choose an operation in this job.")?;
        if op
            .calculated
            .as_ref()
            .is_some_and(|c| c["tool"].is_string() && c["spindle_rpm"].is_number())
        {
            Ok(op)
        } else {
            Err(op.readouts["calculationNote"]
                .as_str()
                .or(op.reason.as_deref())
                .unwrap_or(
                    "Select one tool and complete the operation geometry before calculating.",
                )
                .to_owned())
        }
    }

    pub fn outline(
        &mut self,
        part: &Part,
        job: Job,
        registry: &engine::NextRegistry,
    ) -> Result<Planned, String> {
        let mut planned = plan_with_assemblies(
            part,
            job,
            self,
            registry,
            PlanScope::Outline,
            &job_policy::SetupAssemblies::default(),
        )?;
        // Coverage and readiness describe a finished plan.
        planned.warnings.clear();
        planned.export = ExportEligibility {
            eligible: false,
            blocking_reasons: Vec::new(),
        };
        planned.readiness = json!({"state":"working", "message":null, "blockers":[], "notes":[]});
        Ok(planned)
    }

    pub fn plan_preview(&mut self, part: &Part, job: Job) -> Result<Planned, String> {
        self.plan_preview_with_registry(part, job, engine::NextRegistry::production())
    }

    pub fn plan_preview_with_registry(
        &mut self,
        part: &Part,
        job: Job,
        registry: &engine::NextRegistry,
    ) -> Result<Planned, String> {
        plan_inner(part, job, self, registry, false)
    }

    /// What a rotary finish would take with each of `tools`: its rows,
    /// minutes and the faces it cannot reach, from the tool's reach map
    /// alone, without laying out toolpaths or changing `job`. Information
    /// for comparing tools; nothing here picks one.
    pub fn rotary_finish_estimates(
        &self,
        part: &Part,
        job: &Job,
        operation: &str,
        tools: &[String],
        registry: &engine::NextRegistry,
    ) -> Result<Vec<Value>, String> {
        let Some(original) = job.operations.iter().find(|op| op.id == operation) else {
            return Err(format!("unknown operation {operation}"));
        };
        if original.kind != spec::targets::ROTARY_FINISH {
            return Err(format!("operation {operation} is not a rotary finish"));
        }
        // Each tool plans the finish alone, asked for its cost only, side
        // by side.
        let estimate = |tool: &String| -> Result<Value, String> {
            let mut copy = job.clone();
            for op in &mut copy.operations {
                if op.id == operation {
                    op.overrides.insert("tool".into(), json!(tool));
                    op.overrides
                        .insert(engine::ROTARY_ESTIMATE_ONLY.into(), json!(true));
                } else {
                    op.enabled = false;
                }
            }
            let planned = Planner::default().plan_preview_with_registry(part, copy, registry)?;
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == operation);
            let readouts = planned
                .job
                .operations
                .iter()
                .find(|op| op.id == operation)
                .map(|op| op.readouts.clone())
                .unwrap_or_default();
            let estimate = &readouts[engine::ROTARY_ESTIMATE];
            // An estimate means the tool can run the finish; otherwise
            // the reason it cannot.
            let (status, reason) = if estimate.is_null() {
                (
                    outcome.map_or(Value::Null, |outcome| outcome["status"].clone()),
                    outcome.map_or(Value::Null, |outcome| outcome["reason"].clone()),
                )
            } else {
                (json!("estimated"), Value::Null)
            };
            Ok(json!({
                "toolId": tool,
                "status": status,
                "reason": reason,
                "estimate": estimate,
                "notes": readouts["limitNotes"],
            }))
        };
        std::thread::scope(|scope| {
            let handles: Vec<_> = tools
                .iter()
                .map(|tool| scope.spawn(|| estimate(tool)))
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .map_err(|_| "A tool's estimate failed".to_owned())?
                })
                .collect()
        })
    }
    /// Replay through the last operation for export eligibility. Session plans
    /// keep the findings without retaining the final stock grid.
    pub fn plan_with_stock_checks(
        &mut self,
        part: &Part,
        job: Job,
        registry: &engine::NextRegistry,
    ) -> Result<Planned, String> {
        let mut plan = self.plan_with_final_stock_with_registry(part, job, registry)?;
        plan.committed_stock = None;
        Ok(plan)
    }

    /// Plan and replay through the last operation. A failed final sweep is
    /// reflected in the operation outcome and the returned last good stock.
    pub fn plan_with_final_stock(&mut self, part: &Part, job: Job) -> Result<Planned, String> {
        self.plan_with_final_stock_with_registry(part, job, engine::NextRegistry::production())
    }

    /// [Planner::plan_with_final_stock] with the application's planners.
    pub fn plan_with_final_stock_with_registry(
        &mut self,
        part: &Part,
        job: Job,
        registry: &engine::NextRegistry,
    ) -> Result<Planned, String> {
        plan_inner(part, job, self, registry, true)
    }

    fn check_canceled(&self) -> Result<(), String> {
        if self.cancellation.is_cancelled() {
            Err(PLAN_CANCELED.into())
        } else {
            Ok(())
        }
    }

    fn geometry(
        &mut self,
        part: &Part,
        part_key: Option<[u8; 32]>,
        options: &plan::Options,
    ) -> Result<Arc<Value>, String> {
        let key = part_key.and_then(|part_key| traces::input_key(&(part_key, options)));
        if let Some(key) = key
            && let Some(geometry) = self.setups.geometry.get(&key, |_, _| true)
        {
            return Ok(geometry.clone());
        }
        let geometry = Arc::new(plan::plan(&part.analysis, Some(&part.mesh), options)?);
        if let Some(key) = key {
            // The geometry partition retains exactly one active part.
            self.setups.geometry.insert(key, (), geometry.clone(), 0);
        }
        Ok(geometry)
    }
}

fn plan_inner(
    part: &Part,
    job: Job,
    cache: &mut Planner,
    registry: &engine::NextRegistry,
    final_stock: bool,
) -> Result<Planned, String> {
    let mut assemblies = job_policy::SetupAssemblies::default();
    let mut prior_planning = HashMap::<String, f64>::new();
    let mut pass = 0;
    loop {
        let scope = PlanScope::Paths { final_stock, pass };
        let result = plan_with_assemblies(part, job.clone(), cache, registry, scope, &assemblies);
        // Even an interrupted pass or a run of commit hits may build indexes.
        cache.operations.commits.trim_views();
        let mut planned = result?;
        // Indexed targets and the set of actual users depend on successful
        // preceding paths. Replan from the original job with the shared
        // assemblies so feeds, clearance, and incoming stock agree.
        if !assemblies.reconcile(&planned)? {
            for outcome in &mut planned.operation_outcomes {
                if let Some(time_ms) = outcome["id"].as_str().and_then(|id| prior_planning.get(id))
                {
                    outcome.planning = Some(OperationPlanning {
                        source: OperationPlanningSource::Planned,
                        time_ms: *time_ms + outcome.planning.map_or(0., |item| item.time_ms),
                    });
                }
            }
            return Ok(planned);
        }
        for outcome in &planned.operation_outcomes {
            if let Some(item) = outcome.planning
                && item.source == OperationPlanningSource::Planned
                && let Some(id) = outcome["id"].as_str()
            {
                *prior_planning.entry(id.to_owned()).or_default() += item.time_ms;
            }
        }
        pass += 1;
    }
}

/// One setup-level blocker when the setup's stock and workholding cannot be
/// mounted on the machine's table bodies at zero rotary angles.
/// A later setup's clearance starts at the stock the earlier setups left
/// (#175). Run once at the setup boundary, before anything in the setup
/// reads its stock, so every reader sees one value: `setup["stock"]` becomes
/// the entry enclosure, which contains all the material there, and the
/// stock top each target recorded in the geometry stage comes down to it.
/// Targets keep the identities they were given from the blank. When the
/// typed resolved setup of the document API (#125) lands, this belongs in
/// it.
fn clear_from_entry(setup: &mut Value, enclosure: Bounds) {
    let top = enclosure.max[2];
    setup["stock"] = json!(enclosure);
    for target in setup["operations"].as_array_mut().into_iter().flatten() {
        if let Some(z) = target["top_z"].as_f64().filter(|z| *z > top) {
            target["top_z"] = json!(z.min(top));
        }
    }
}

/// Resolve an operation's Fusion-style heights in its own frame and write
/// the plane levels its planner reads. Returns the resolved readout.
fn apply_heights(
    operation: &mut Operation,
    setup: &Value,
    target: &Value,
) -> Result<Option<Value>, String> {
    engine::spec::heights::apply_operation(operation, setup, target)
}

fn cutting_setup(setup: &Value) -> Value {
    json!({
        // The lower face distinguishes an interior exit from an opening
        // onto the table. Drill sizing and generation need the same datum.
        "part_bounds":setup["part_bounds"],
        "stock":setup["stock"],
        "work_offset":setup["work_offset"],
        "vise_lowest_side_z":setup["vise_lowest_side_z"],
        // A depth picked on the part is placed in the setup's frame.
        "origin_model":setup["origin_model"],
        "rotation":setup["rotation"],
    })
}

fn plan_with_assemblies(
    part: &Part,
    job: Job,
    cache: &mut Planner,
    registry: &engine::NextRegistry,
    scope: PlanScope<'_>,
    assemblies: &job_policy::SetupAssemblies,
) -> Result<Planned, String> {
    plan_job(part, job, cache, registry, scope, assemblies)
}

fn plan_job(
    part: &Part,
    mut job: Job,
    cache: &mut Planner,
    registry: &engine::NextRegistry,
    scope: PlanScope<'_>,
    assemblies: &job_policy::SetupAssemblies,
) -> Result<Planned, String> {
    if !job.step.sha256.is_empty() {
        job.check_step_frame(part)?;
    }
    job.step.frame = part.step_frame();
    for op in &mut job.operations {
        finish_selection::normalize_slopes(&mut op.overrides);
    }
    // Overrides are the operator's pins. Planning writes resolved heights
    // into them for the planners to read; the returned job carries only the
    // pins it was given, so a host that saves it never pins a computed value.
    let pins: HashMap<String, serde_json::Map<String, Value>> = job
        .operations
        .iter()
        .map(|op| (op.id.clone(), op.overrides.clone()))
        .collect();
    // The stock and fixture bodies become the job's; the rest is machined.
    let machined = bodies::apply(part, &mut job)?;
    let part = machined.as_ref().unwrap_or(part);
    job.stock = rotary_plan::held_stock(&job, part)?;
    tool_axis::relink(part, &mut job);
    job.validate(&part.sha256)?;
    if job.step.sha256.is_empty()
        && job
            .operations
            .iter()
            .any(|op| !op.group_overrides.is_empty())
    {
        return Err("Finish group settings require the job's referenced STEP checksum.".into());
    }
    #[cfg(feature = "test-programs")]
    let setup_suggestions = matches!(scope, PlanScope::SetupSuggestions);
    #[cfg(not(feature = "test-programs"))]
    let setup_suggestions = false;
    job.step.sha256.clone_from(&part.sha256);
    cutting::validate_material(&job.material)?;
    if job
        .tools
        .max_stickout
        .is_some_and(|mm| !mm.is_finite() || mm <= 0.)
    {
        return Err("tools.maxStickout must be finite and positive".into());
    }
    let definition = job.machine_definition()?.clone();
    let machine = &definition;
    let kinematics = catalogs::job_machine_model(&job)?;
    let rotary = !kinematics.rotaries().is_empty();
    let dialect = tcp::lookup(&job.postprocessor)
        .ok_or_else(|| format!("Unknown postprocessor {}", job.postprocessor))?;
    let tcp_options = tcp::Options {
        air_via_m7: job.post_options.air_via_m7,
        ..Default::default()
    };
    let coolant = settings::coolant_setting(&job, machine, dialect.as_ref(), &tcp_options);
    let coolant_unavailable =
        |mode| settings::coolant_unavailable(mode, machine, dialect.as_ref(), &tcp_options);
    let effective_coolant = coolant.value;
    let coolant_details = json!(coolant);
    let effective_post_options = settings::post_options(&job, effective_coolant)?;
    job.machine.clone_from(&machine.name);
    let machine_profile = job.machine_overrides.resolve(machine)?;
    let rigid_tap = job.rigid_tapping();
    rotary_plan::seat_on_rotary(&mut job, part)?;
    let stock = job.stock.bounds(part.bbox)?;
    // Roughing runs in the first setup, or from the top when the job has no
    // setups of its own.
    let rough_from = job
        .setups
        .first()
        .map_or_else(|| "top".to_owned(), |setup| setup.id.clone());
    let rough_up = job.setups.first().map_or(Ok([0., 0., 1.]), |setup| {
        setup.axes.rows().map(|rows| rows[2])
    })?;
    let plastic_finish = job.prefs.plastic_finish();
    let finish_outer = plastic_finish || settings::has_side_stock(part.bbox, stock, rough_up);
    let primary_frame = plan::setup_coordinates(
        part.bbox,
        &job.stock,
        &job.setups.first().map_or_else(Setup::default, |setup| {
            let mut setup = setup.clone();
            settings::configure_setup(&job, true, &mut setup);
            setup
        }),
    )?;
    let primary_fixture = job.effective_workholding(job.setups.first());
    let primary_fixtures = job
        .fixtures
        .for_setup(job.setups.first().and_then(|setup| setup.vise.as_ref()));
    // The first side's side cuts stop a clearance above the jaws
    // (`vise_lowest_side_z`), so the second side takes the grip and that
    // clearance.
    let second_side_grip = primary_fixtures
        .effective_grip(
            Some(primary_fixture.into()),
            primary_frame.stock.max[2] - primary_frame.stock.min[2],
        )
        .filter(|depth| *depth > 0.)
        .map(|depth| depth + primary_fixtures.vise_side_clearance());
    let saved_tapping = job
        .operations
        .iter()
        .filter(|operation| {
            matches!(
                operation.kind,
                strategy_targets::TAP_KIND | strategy_targets::THREAD
            ) && operation.targets.is_none()
                && operation.geometry.is_none()
                && operation
                    .id
                    .starts_with(&format!("{}-{}-", operation.setup, operation.kind))
        })
        .map(|operation| operation.kind == strategy_targets::TAP_KIND)
        .max();
    // Stock and kinematics constrain paths, never the authored setup list.
    // Only the test generator may collapse its own trial orientations.
    let rotary_bar = rotary_plan::carries_bar(&job, part)?;
    #[cfg(feature = "test-programs")]
    if rotary_bar {
        let authored: HashSet<_> = job
            .operations
            .iter()
            .filter(|op| op.targets.is_some() || op.geometry.is_some())
            .map(|op| op.setup.clone())
            .collect();
        let mut index = 0;
        job.setups.retain(|setup| {
            index += 1;
            !setup.builds_fixture() || index == 1 || authored.contains(&setup.id)
        });
    }
    let options = plan::Options {
        stock: Some(stock),
        second_side: !rotary_bar
            && (setup_suggestions || job.setups.iter().any(|setup| setup.secondary_roughing)),
        setups: settings::effective_setups(&job),
        omit_empty_setups: setup_suggestions,
        finish_outer,
        second_side_grip,
        tap_threads: rigid_tap && saved_tapping.unwrap_or(true),
        ..plan::Options::default()
    };
    // Part is a public host-supplied value. Several machined bodies can
    // share the same source STEP checksum, with distinct meshes and faces.
    let part_key = cache
        .operations
        .is_enabled()
        .then(|| part.geometry_key())
        .flatten();
    let setup_geometry = {
        let _timing = timing::stage("setup geometry");
        cache.geometry(part, part_key, &options)?
    };
    let mut geometry = (*setup_geometry).clone();
    let stock_result = settings::stock_result(part.bbox, stock, rough_up);
    geometry["stock_result"] = json!(stock_result);
    // The setup geometry carries its warnings as records, so each keeps the
    // target its producer gave it through the geometry cache.
    let mut warnings = Vec::<PlanWarning>::deserialize(&geometry["warnings"])
        .map_err(|error| format!("setup geometry warnings: {error}"))?;
    let production_registry = registry.uses_builtin_strategies();
    let library = effective_tool_library(&job)?;
    let tools = job::Library::new(&library)?
        .with_max_shank(max_shank(&job))
        .with_bore_tolerance(job.finish_tolerance_mm);
    let (mut outcomes, suggestions) = normalize_operations(
        &mut geometry,
        &mut job,
        part,
        production_registry.then_some(&tools),
        None,
    )?;
    let shortest_stickout = job.tools.shortest_stickout.unwrap_or(false);
    let (workholding, workholding_source) = job.workholding_setting(None);
    // Which way the rotary turns for a positive angle. A profile's sign is
    // not measured on the machine, so it stays unverified until the job
    // states it.
    let rotary_sign =
        machine
            .rotary_axes()
            .first()
            .map(|rotary| match job.machine_overrides.rotary_sign {
                Some(sign) => json!({"value":sign,"source":"job","verified":true}),
                None => json!({"value":rotary.sign,"source":"machine","verified":false}),
            });
    geometry["job_settings"] = json!({
        "rotarySign":rotary_sign,
        "material":{"value":job.material,"source":"job"},
        "coolant":coolant,
        "machine":{"value":{
            "profileId":job.machine,
            "powerKw":machine_profile.spindle_power_kw,
            "rpmMin":machine_profile.min_rpm,
            "rpmMax":machine_profile.max_rpm,
            "maxFeed":machine_profile.max_feed_mm_min,
            "rigidTap":rigid_tap,
            "cornerBlendMm":job.machine_overrides.corner_blend_mm,
        },"source":"job"},
        "shortestStickout":{"value":shortest_stickout,"source":if job.tools.shortest_stickout.is_some() {"job"} else {"auto"}},
        "maxStickout":{"value":job.tools.max_stickout,"source":if job.tools.max_stickout.is_some() {"job"} else {"auto"}},
        "plasticFinish":{"value":plastic_finish,"source":if job.prefs.plastic_finish.is_some() {"job"} else {"auto"}},
        "stock":{"value":job.stock,"source":"job","result":geometry["stock_result"]},
        "workholding":{"value":workholding,"source":workholding_source},
        "wcs":{"value":job.post_options.work_offset.map(|wcs| wcs.code()),
            "source":if job.post_options.work_offset.is_some() {"job"} else {"auto"}},
        "tools":{"value":job.tools,"source":"job"},
    });
    let mut programs = Vec::with_capacity(job.setups.len());
    let mut cutting_operations = HashSet::new();
    // The coolant a published path asked for that was posted off, and what
    // does not declare it, by operation.
    let mut coolant_off = HashMap::new();
    let mut route_choices = Vec::new();
    let mut operation_outcomes: Vec<OperationOutcome> = Vec::with_capacity(job.operations.len());
    let mut engagement_notes = Vec::new();
    let mut blocking_reasons = Vec::new();
    let mut blockers = Vec::new();
    let mut unavailable = Vec::new();
    let mut failed_sweeps = Vec::new();
    // The operation whose stock after it is kept once its cut is settled.
    let mut carried_centers = HashMap::new();
    let mut predecessor_setup: Option<&Value> = None;
    let chain_geometry = engine::ChainGeometry::default();
    let outline = !matches!(scope, PlanScope::Paths { .. });
    let total = job.operations.iter().filter(|op| op.enabled).count();
    let mut done = 0;
    let bar_blank = job.stock.bar(part.bbox)?;
    let bar = bar_blank.map(|bar| (bar.start, bar.end, bar.radius));
    let stock_builder = cache
        .stock_builder
        .clone()
        .unwrap_or_else(|| Arc::new(engine::stock::Dexels::default()));
    let cache_scope = part_key.and_then(|part_key| {
        engine::operation_cache::scope(
            part_key,
            &job,
            &library,
            &machine_profile,
            registry.revision,
            stock_builder.identity(),
            // What the cut calculations read of the coolant setting. Its
            // reason and the modes the post cannot command name the post
            // and are left out: they are shown, read fresh on every plan,
            // and a planner that reads them is keyed by its read.
            (&coolant_details["value"], &coolant_details["source"]),
        )
    });
    let mut job_stock =
        engine::stock::JobStock::shaped(stock, job.finish_tolerance_mm, bar, stock_builder);
    if !outline && let Stock::Mesh { mesh, .. } = &job.stock {
        job_stock.seed_body(&mesh.part_mesh(|point| point)?, job.finish_tolerance_mm)?;
    }
    let operation_indices: HashMap<_, _> = job
        .operations
        .iter()
        .enumerate()
        .map(|(index, op)| (op.id.clone(), index))
        .collect();
    for setup in geometry["setups"]
        .as_array_mut()
        .ok_or("invalid setup geometry")?
    {
        let setup_id = setup["id"].as_str().ok_or("setup has no id")?.to_owned();
        let offset = setup["work_offset"]
            .as_str()
            .ok_or("setup has no work offset")?
            .to_owned();
        // The fit is about the machine, so report it once for the job.
        if !blockers
            .iter()
            .any(|blocker: &Value| blocker["kind"] == "machine_fit")
            && let Some(blocker) =
                machine_fit::blocker(&kinematics, &job.machine, &setup_id, setup)?
        {
            blockers.push(blocker);
        }
        let own_vise = job
            .setups
            .iter()
            .find(|own| own.id == setup_id)
            .and_then(|own| own.vise.as_ref());
        let mut entry_stock = None;
        // What this setup starts from is fixed here, before anything in it
        // is planned. Its vise grips and seats on what the earlier setups
        // left, not on the blank. A setup that plans no paths has nothing
        // cut against its fixtures: it stays shown on the blank, and the
        // stock is not committed for it.
        let plans_paths = !outline
            && setup["operations"].as_array().is_some_and(|targets| {
                targets.iter().any(|target| {
                    target["id"]
                        .as_str()
                        .and_then(|id| operation_indices.get(id))
                        .is_some_and(|&index| job.operations[index].enabled)
                })
            });
        if plans_paths && let Err(error) = job_stock.settle(&mut cache.operations.commits) {
            failed_sweeps.push(error);
        }
        if plans_paths
            && (cache
                .setups
                .resolve(setup, &job.fixtures.for_setup(own_vise), &job_stock)?
                || matches!(&job.stock, Stock::Mesh { .. }))
        {
            entry_stock = job_stock.program_view();
        }
        let setup_inputs = cutting_setup(setup);
        let cut_context = job::CutContext {
            calculator: if let PlanScope::Calculator(id) = scope {
                Some(id)
            } else {
                None
            },
            choose_tools: job
                .setups
                .iter()
                .any(|s| s.id == setup_id && s.builds_fixture()),
            tools: &tools,
            job_material: &job.material,
            machine: &machine_profile,
            rigid_tap,
            coolant: effective_coolant,
            coolant_details: &coolant_details,
            setup: &setup_inputs,
            stickout_cap: job.tools.max_stickout,
            shortest_stickout,
            setup_stickouts: None,
            preferences: &job.prefs,
            finish_tolerance_mm: job.finish_tolerance_mm,
            roughing_full_depth: false,
            facing_handoff: job::FacingHandoff::default(),
            previous_finish: None,
        };
        let mut toolpaths = ValidatedPaths::default();
        let mut finishes = Vec::new();
        let mut allowances = BTreeMap::new();
        let mut authorized_removal = BTreeMap::new();
        let mut omitted = BTreeMap::new();
        let mut rotary_indexes = BTreeMap::new();
        let mut incoming_stock = BTreeMap::new();
        let mut stock_before = BTreeMap::new();
        let mut measure_carried_center = predecessor_setup.is_some();
        let mut near = [0.0; 6];
        let mount = rotary
            .then(|| engine::environment::setup_mount(setup))
            .transpose()?;
        let mut setup_operations = std::mem::take(&mut setup["operations"]);
        let targets = setup_operations
            .as_array_mut()
            .ok_or("setup has no operations")?;
        let facing_handoffs = job::facing_handoffs(
            targets,
            |target| {
                &job.operations[operation_indices[target["id"].as_str().expect("operation id")]]
            },
            |kind| registry.supports(kind),
        );
        let last_finish = |bounded: bool| {
            targets.iter().rposition(|target| {
                target["enabled"] == true
                    && target["kind"] == strategy_targets::OUTSIDE_PROFILE
                    && engine::contour::has_walls(target) == bounded
                    && target.get("refusal").is_none()
            })
        };
        let wall_finish = last_finish(true);
        let outside_profile = last_finish(false);
        // A later wall finish needs exterior clearance to the full floor
        // unless a profile will remove the lower stock.
        let roughing_full_depth = |at| {
            wall_finish.is_some_and(|finish| finish > at)
                && outside_profile.is_none_or(|profile| profile <= at)
        };
        let mut setup_stickouts = HashMap::new();
        if production_registry
            && (shortest_stickout
                || targets.iter().any(|target| {
                    target["id"].as_str().is_some_and(|id| {
                        job.operations[operation_indices[id]]
                            .overrides
                            .contains_key("stickout_mm")
                    })
                }))
        {
            let candidates = targets.iter().enumerate().filter_map(|(at, target)| {
                let mut operation =
                    job.operations[*operation_indices.get(target["id"].as_str()?)?].clone();
                if !operation.enabled
                    || !registry.supports(operation.kind.as_str())
                    || target["refusal"].is_string()
                    || !finish_selection::issues(operation.kind.as_str(), Some(part), |key| {
                        operation.overrides.get(key)
                    })
                    .is_empty()
                {
                    return None;
                }
                let mut indexed_target;
                let (target, operation_setup) = if let Some(mount) = &mount
                    && !engine::spec::turns_during_cut(operation.kind)
                    && !registry.requires_simultaneous_axes(operation.kind)
                {
                    // The requested axis determines the cutting chart. Nearby
                    // joints only select the winding used by the final path.
                    let index =
                        engine::indexed::resolve(&kinematics, mount, &operation, [0.; 6]).ok()?;
                    indexed_target = target.clone();
                    let chart = engine::indexed::prepare(
                        index,
                        mount,
                        setup,
                        &operation,
                        &mut indexed_target,
                        part,
                        &job,
                        stock,
                        &library,
                        &chain_geometry,
                    )
                    .ok()?;
                    (&indexed_target, chart)
                } else {
                    if operation.orientation.is_some() {
                        return None;
                    }
                    (target, None)
                };
                apply_heights(
                    &mut operation,
                    operation_setup.as_ref().unwrap_or(&*setup),
                    target,
                )
                .ok()?;
                let chart = operation_setup.as_ref().map(cutting_setup);
                job::CutContext {
                    setup: chart.as_ref().unwrap_or(&setup_inputs),
                    roughing_full_depth: roughing_full_depth(at),
                    facing_handoff: facing_handoffs[at],
                    ..cut_context
                }
                .update_operation(&mut operation, target);
                Some(operation)
            });
            setup_stickouts = job_policy::SetupAssemblies::prospective_stickouts(candidates);
        }
        if let Some(reconciled) = assemblies.stickouts_for(&setup_id) {
            setup_stickouts.extend(reconciled.iter().map(|(id, &length)| (id.clone(), length)));
        }
        let fixed_gap = own_vise
            .filter(|vise| {
                vise.parallels && vise.under_stock_clearance > 0. && setup["vise"].is_object()
            })
            .map(|vise| vise.under_stock_clearance);
        if fixed_gap.is_some() || job.fixtures.for_setup(own_vise).automatic_vise(setup) {
            let mut drills = Vec::new();
            let inputs = job::CutContext {
                setup_stickouts: Some(&setup_stickouts),
                ..cut_context
            };
            for target in targets.iter() {
                cache.check_canceled()?;
                let id = target["id"].as_str().ok_or("missing operation ID")?;
                let operation = &job.operations[operation_indices[id]];
                if !operation.enabled
                    || operation.orientation.is_some()
                    || !matches!(operation.kind, OpKind::Holes | OpKind::Drilling)
                    || !registry.supports(operation.kind.as_str())
                {
                    continue;
                }
                let mut operation = operation.clone();
                if apply_heights(&mut operation, setup, target).is_err() {
                    continue;
                }
                inputs.update_operation(&mut operation, target);
                let Some(cut) = operation.calculated.as_ref() else {
                    continue;
                };
                if cut["operation_kind"] == "drilling"
                    && let Some(tool) = library["tools"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|tool| tool["id"] == cut["tool"])
                {
                    drills.extend(
                        engine::breakthroughs(
                            &operation,
                            target,
                            tool,
                            setup,
                            job.finish_tolerance_mm,
                        )
                        .into_iter()
                        .flatten(),
                    );
                }
            }
            fixtures::seat_vise(setup, &drills, job.finish_tolerance_mm, fixed_gap)?;
        }
        for (target_index, target) in targets.iter_mut().enumerate() {
            cache.check_canceled()?;
            let id = target["id"]
                .as_str()
                .ok_or("missing operation ID")?
                .to_owned();
            let operation_index = *operation_indices
                .get(&id)
                .ok_or("operation is missing from the job")?;
            let mut refusal = None;
            let mut outcome = outcomes.remove(&id).ok_or("missing operation outcome")?;
            let suggested = production_registry && suggestions.contains(&id);
            let operation = &job.operations[operation_index];
            let selection_issues =
                finish_selection::issues(operation.kind.as_str(), Some(part), |key| {
                    operation.overrides.get(key)
                });
            if let Some((_, reason)) = selection_issues.first() {
                target["refusal"] = json!(reason);
                outcome["diagnostic"] = json!({
                    "code":"invalid_selection", "stage":"Selection", "detail":reason,
                    "settings":selection_issues.iter().cloned().collect::<BTreeMap<_,_>>()
                });
            }
            // A saved option the method refuses stops only this operation.
            let option_problem = selection_issues
                .is_empty()
                .then(|| {
                    if registry.has_replacement(operation.kind) {
                        authoring::pinned_problem(operation)
                    } else {
                        authoring::option_problem(operation)
                    }
                })
                .flatten();
            if let Some(reason) = &option_problem {
                target["refusal"] = json!(reason);
                outcome["diagnostic"] = json!({
                    "code":"invalid_option", "stage":"Selection", "detail":reason,
                });
            }
            let refused_inputs = !selection_issues.is_empty() || option_problem.is_some();
            let operation_index_result = if !operation.enabled
                || !registry.supports(operation.kind.as_str())
                || refused_inputs
            {
                Ok(None)
            } else if registry.requires_simultaneous_axes(operation.kind) {
                if operation.orientation.is_some() || !rotary {
                    Err(engine::NextPlanError::Input {
                        operation: id.clone(),
                        message: if operation.orientation.is_some() {
                            "A simultaneous strategy cannot use a fixed rotary orientation"
                        } else {
                            "A simultaneous strategy needs active rotary axes"
                        }
                        .into(),
                    })
                } else {
                    Ok(None)
                }
            } else if engine::spec::turns_during_cut(operation.kind) {
                // The rotary turns while it cuts, so lowering chooses its
                // angles along the path instead of holding one index.
                Ok(None)
            } else if let Some(mount) = &mount {
                engine::indexed::resolve(&kinematics, mount, operation, near).map(Some)
            } else if operation.orientation.is_some() {
                Err(engine::NextPlanError::Input {
                    operation: id.clone(),
                    message: "Indexed operations require a rotary profile with TCP".into(),
                })
            } else {
                Ok(None)
            };
            let (index, operation_setup) = match operation_index_result {
                Ok(Some(index)) if !target["refusal"].is_string() => {
                    match engine::indexed::prepare(
                        index,
                        mount.as_ref().expect("rotary mount"),
                        setup,
                        operation,
                        target,
                        part,
                        &job,
                        stock,
                        &library,
                        &chain_geometry,
                    ) {
                        Ok(operation_setup) => (Some(index), operation_setup),
                        Err(error) => {
                            refusal = Some(error.finding());
                            outcome["diagnostic"] = error.diagnostic(setup);
                            target["refusal"] = json!(error.to_string());
                            (None, None)
                        }
                    }
                }
                Err(error) => {
                    refusal = Some(error.finding());
                    outcome["diagnostic"] = error.diagnostic(setup);
                    target["refusal"] = json!(error.to_string());
                    (None, None)
                }
                _ => (None, None),
            };
            let operation = &mut job.operations[operation_index];
            let indexed_cut_inputs = operation_setup.as_ref().map(cutting_setup);
            let inputs = job::CutContext {
                setup: indexed_cut_inputs.as_ref().unwrap_or(&setup_inputs),
                setup_stickouts: Some(&setup_stickouts),
                roughing_full_depth: roughing_full_depth(target_index),
                facing_handoff: facing_handoffs[target_index],
                previous_finish: job::FinishedSurface::reference(&finishes, operation),
                ..cut_context
            };
            let heights = if operation.enabled && !target["refusal"].is_string() {
                apply_heights(
                    operation,
                    operation_setup.as_ref().unwrap_or(&*setup),
                    target,
                )
                .unwrap_or_else(|reason| {
                    outcome["diagnostic"] = json!({
                        "code":"invalid_heights", "stage":"Selection", "detail":reason,
                    });
                    target["refusal"] = json!(reason);
                    None
                })
            } else {
                None
            };
            let decline = inputs.update_operation(operation, target);
            if let Some(mut heights) = heights {
                let floor = &operation.params[spec::settings::FLOOR_Z.native];
                if let Some(level) = floor["value"].as_f64() {
                    let bottom = &mut heights["bottom"];
                    if operation.kind == OpKind::Roughing && bottom["z"].is_null() {
                        bottom["z"] = json!(level);
                    }
                    if bottom["z"].as_f64().is_some_and(|z| level > z + 1e-4)
                        && (operation.kind == OpKind::Facing || floor["source"] == "auto")
                    {
                        bottom["limitZ"] = json!(level);
                        bottom["limitLabel"] = json!(if operation.kind == OpKind::Facing {
                            "Facing allowance or maximum stock removal"
                        } else {
                            "Vise side limit"
                        });
                    }
                }
                operation.readouts["heights"] = heights;
            }
            // Cutting data that was declined before a tool was chosen, as
            // for a tool the spindle cannot hold, leaves the planner
            // nothing to plan with. Its reason is the operation's refusal,
            // not the first value the planner then finds missing (#231).
            if operation.enabled
                && !target["refusal"].is_string()
                && let Some(decline) = decline
            {
                outcome["diagnostic"] = json!({
                    "code":decline.code(), "stage":"Selection", "detail":decline.message(),
                });
                target["refusal"] = json!(decline.message());
            }
            if let Some(error) = job_policy::SetupAssemblies::refusal(&setup_stickouts, operation) {
                refusal = Some(error.finding());
                outcome["diagnostic"] = error.diagnostic(setup);
                target["refusal"] = json!(error.to_string());
            }
            operation.params["rigidTap"] = settings::rigid_tap_param(rigid_tap);
            operation.planned_order = None;
            operation.tool_ids.clear();
            if let Some(regions) = target["regions"].as_array_mut() {
                for (region, detail) in regions.iter_mut().zip(&operation.regions) {
                    region["id"] = json!(detail.id);
                    region["name"] = json!(detail.name);
                    remove_internal_mesh(region);
                }
            }
            remove_internal_mesh(target);
            let operation = &job.operations[operation_index];
            let mut planning = None;
            let mut intent = None;
            let mut adaptive_gaps = Vec::new();
            let mut contacts = Vec::new();
            let mut no_material = false;
            let mut hole_tolerance = None;
            let mut lengthened_operation = None;
            let planned = match registry.planner_for(operation) {
                _ if operation.enabled && refused_inputs => {
                    outcome["status"] = json!("refused");
                    outcome["reason"] = target["refusal"].clone();
                    None
                }
                Err(error) => {
                    if operation.enabled {
                        outcome["status"] = json!("unavailable");
                        refusal = Some(error.finding());
                        if !suggested {
                            block_unavailable(operation, &mut unavailable);
                        }
                    }
                    outcome["reason"] = json!(error.to_string());
                    None
                }
                Ok(_) if !operation.enabled => None,
                Ok(_) if target["refusal"].is_string() => {
                    outcome["status"] = json!("refused");
                    outcome["reason"] = target["refusal"].clone();
                    None
                }
                Ok(_) if outline => {
                    outcome["status"] = json!("planning");
                    None
                }
                Ok(planner) => {
                    // The pending stock transition belongs to the preceding
                    // operation. Complete it while its audit is still owned
                    // here, before announcing that the next operation begins.
                    cache.check_canceled()?;
                    if let Err(error) = job_stock.settle(&mut cache.operations.commits) {
                        failed_sweeps.push(error);
                    }
                    if let PlanScope::Paths { pass, .. } = scope
                        && let Some(progress) = &cache.progress
                    {
                        progress(PlanProgress {
                            operation: &id,
                            done,
                            total,
                            pass,
                        });
                        cache.check_canceled()?;
                    }
                    if std::mem::take(&mut measure_carried_center)
                        && let Some(stock) = job_stock.query_view()
                        && let Some(center) = workholding::carried_center(setup, stock.as_ref())
                    {
                        carried_centers.insert(setup_id.clone(), center);
                    }
                    let job_inputs = || engine::JobInputs {
                        part,
                        job: &job,
                        stock_bounds: stock,
                        library: &library,
                        machine: &machine_profile,
                        setup,
                        operation_setup: operation_setup.as_ref(),
                        index,
                        chain_geometry: &chain_geometry,
                        cache_scope,
                        production: production_registry,
                        contact_backend: cache.contact_backend,
                        cancellation: &cache.cancellation,
                    };
                    if cache.record_stock
                        && let Some(snapshot) = engine::stock_record(
                            &job_inputs(),
                            &job_stock,
                            &mut cache.operations.commits,
                        )
                    {
                        stock_before.insert(id.clone(), snapshot);
                    }
                    let drafts = cache.draft_geometry.as_ref().and_then(|report| {
                        let PlanScope::Paths { pass, .. } = scope else {
                            return None;
                        };
                        let attempt = std::sync::atomic::AtomicUsize::new(0);
                        let kind = operation.kind.as_str();
                        let operation = &id;
                        let setup = &*setup;
                        Some(move |pieces: &[chipwise_camcore::pipeline::ResolvedPass]| {
                            let event = DraftGeometry {
                                operation,
                                kind,
                                setup,
                                pass,
                                pieces,
                                attempt: attempt.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                            };
                            observe(|| report(event));
                        })
                    });
                    let (mut publication, mut activity) = cache.operations.plan(
                        planner,
                        operation,
                        target,
                        job_inputs(),
                        &mut job_stock,
                        &coolant_unavailable,
                        Some(engine::Observers {
                            route_rank: cache
                                .machine_retry
                                .as_ref()
                                .filter(|(op, _)| op == &id)
                                .map_or(0, |(_, rank)| *rank),
                            intent: cache.intent.as_ref(),
                            draft: drafts
                                .as_ref()
                                .map(|f| f as &chipwise_camcore::link::DraftObserver<'_>),
                        }),
                    );
                    cache.check_canceled()?;
                    // A holder or spindle nose that hits something can often be
                    // lifted over it with a longer automatically sized tool.
                    let mut lengthened: Option<Operation> = None;
                    let mut shortfall = None;
                    for _ in 0..3 {
                        let current = lengthened.as_ref().unwrap_or(operation);
                        let (result, _) = &publication;
                        let retry = match stickout::lengthened_operation(
                            result,
                            current,
                            target,
                            &job::CutContext {
                                // The shared mount follows on the next reconcile pass.
                                setup_stickouts: None,
                                ..inputs
                            },
                            &library,
                            &kinematics,
                            operation_setup.as_ref().unwrap_or(&*setup),
                        ) {
                            Some(stickout::Lengthen::Operation(retry)) => *retry,
                            other => {
                                shortfall = other.and_then(|short| short.shortfall());
                                break;
                            }
                        };
                        cache.check_canceled()?;
                        let (retried, retry_activity) = cache.operations.plan(
                            planner,
                            &retry,
                            target,
                            job_inputs(),
                            &mut job_stock,
                            &coolant_unavailable,
                            None, // speculative lengthening
                        );
                        activity.time_ms += retry_activity.time_ms;
                        cache.check_canceled()?;
                        // A speculative longer tool can fail to generate a route.
                        // Keep the last inspectable path and its matching stickout.
                        if result.is_ok() && matches!(retried, (Err(_), _)) {
                            break;
                        }
                        publication = retried;
                        lengthened = Some(retry);
                    }
                    let (mut result, published) = publication;
                    lengthened_operation = lengthened.filter(|_| result.is_ok());
                    if let (Ok(planned), Some(text)) = (&result, &shortfall)
                        && (planned.collisions_kept || !planned.collisions.is_empty())
                    {
                        outcome["collision_advice"] = json!(text);
                    }
                    if let (Err(engine::NextPlanError::Pipeline { message, .. }), Some(text)) =
                        (&mut result, &shortfall)
                    {
                        message.push(' ');
                        message.push_str(text);
                    }
                    if let Some(note) = lengthened_operation
                        .as_ref()
                        .and_then(|operation| operation.calculated.as_ref())
                        .and_then(|cut| cut.get("stickout_reason"))
                    {
                        outcome["stickout_lengthened"] = note.clone();
                    }
                    planning = Some(activity);
                    cache.check_canceled()?;
                    match result {
                        Ok(result) => {
                            if !result.hole_notes.is_empty() {
                                outcome["hole_notes"] = engine::hole_notes(&result.hole_notes);
                            }
                            if !result.chamfer_notes.is_empty() {
                                outcome["chamfer_notes"] =
                                    engine::chamfer::notes_json(&result.chamfer_notes);
                            }
                            if published.is_some() {
                                outcome["status"] = json!("planned");
                                if let Some(gaps) = omissions::readout(&result.omitted) {
                                    outcome["cutOmissions"] = gaps;
                                }
                                if !result.fixture_leftovers.is_empty() {
                                    outcome["fixture_leftovers"] = json!(result.fixture_leftovers);
                                }
                                if !result.avoidance.is_empty()
                                    && let Ok(to_setup) = plan::setup_transform(setup)
                                {
                                    // Collisions kept on the path are errors;
                                    // everything else is a note.
                                    let (errors, rest): (Vec<_>, Vec<_>) =
                                        result.avoidance.iter().cloned().partition(|entry| {
                                            result.collisions_kept
                                                && entry.action
                                                    == chipwise_camcore::pipeline::AvoidanceAction::Trimmed
                                        });
                                    if !rest.is_empty() {
                                        outcome["avoidance"] =
                                            avoidance_json(&rest, setup, &to_setup);
                                    }
                                    if let (false, Some(path)) =
                                        (errors.is_empty(), published.as_deref())
                                    {
                                        outcome["errors"] = collision_errors(
                                            &errors,
                                            &result.omitted,
                                            path,
                                            setup,
                                            &to_setup,
                                        );
                                    }
                                }
                                // Pieces left out of a path that keeps no
                                // collision, such as a pencil crease the
                                // holder cannot reach, are named leftovers.
                                if outcome["errors"].is_null()
                                    && let Ok(to_setup) = plan::setup_transform(setup)
                                {
                                    let left_out = named_left_out(&result.omitted, Some(&to_setup));
                                    if !left_out.is_empty() {
                                        outcome["wall_leftovers"] = json!(left_out);
                                    }
                                }
                                if let Some(diagnostic) = &result.preview_diagnostic {
                                    outcome["diagnostic"] = diagnostic.clone();
                                }
                                // The contacts kept on the path, on the spans
                                // it is published with.
                                if result.publication_contact.is_some() {
                                    outcome["stockOmission"] = json!(STOCK_COLLISION_OMISSION);
                                }
                                retain_contacts(
                                    &mut contacts,
                                    result
                                        .collisions
                                        .iter()
                                        .map(|hit| hit.finding())
                                        .chain(result.publication_contact.as_deref().cloned()),
                                    &setup_id,
                                    &id,
                                );
                                allowances.insert(id.clone(), result.allowance);
                            } else {
                                outcome["status"] = json!("skipped");
                                use chipwise_ops_prismatic::holes::HoleNote;
                                no_material = !result.hole_notes.is_empty()
                                    && result.hole_notes.iter().all(|note| match note {
                                        HoleNote::AxisMismatch { .. } => false,
                                        HoleNote::AlreadyCleared { .. } => true,
                                        HoleNote::WithinTolerance { tolerance_mm, .. } => {
                                            hole_tolerance = Some(*tolerance_mm);
                                            true
                                        }
                                    });
                                outcome["reason"] = if operation.kind == OpKind::EdgeChamfer {
                                    outcome["chamfer_notes"][0]["message"].as_str().map_or_else(
                                        || json!("No eligible chamfer edges"),
                                        |message| json!(message),
                                    )
                                } else if target["axialSites"].as_array().is_some_and(Vec::is_empty)
                                {
                                    json!("No holes match this selection in the current setup.")
                                } else {
                                    json!("No selected holes require machining in this setup.")
                                };
                            }
                            Some((result, published))
                        }
                        Err(engine::NextPlanError::Pipeline { source, .. })
                            if source.kind
                                == chipwise_camcore::pipeline::PlanErrorKind::NoMaterialRemaining
                                && (operation.kind != OpKind::Facing
                                    || job_stock.query_view().is_some()) =>
                        {
                            no_material = true;
                            outcome["status"] = json!("skipped");
                            None
                        }
                        // Roughing that can cut nothing it was aimed at warns
                        // with where the stock stands; it does not block the
                        // job's other toolpaths.
                        Err(
                            error @ (engine::NextPlanError::NoAdaptiveCuts { .. }
                            | engine::NextPlanError::Pipeline { .. }
                            | engine::NextPlanError::Strategy { .. }),
                        ) if operation.kind == crate::spec::targets::ROUGHING
                            && error.leaves_stock() =>
                        {
                            outcome["status"] = json!("skipped");
                            outcome["reason"] = json!(error.reason(setup));
                            refusal = Some(error.finding());
                            outcome["diagnostic"] = error.diagnostic(setup);
                            if let engine::NextPlanError::NoAdaptiveCuts { gaps, .. } = error {
                                adaptive_gaps = gaps;
                            }
                            None
                        }
                        Err(engine::NextPlanError::NoRest { readouts, .. }) => {
                            outcome["status"] = json!("skipped");
                            outcome["reason"] = json!("No rest cuts in the selected region.");
                            outcome["readouts"] = readouts;
                            None
                        }
                        // A pencil or rest finish that left out every piece
                        // warns with each one; it does not block the job.
                        Err(error @ engine::NextPlanError::Pipeline { .. })
                            if error.left_out_every_piece() =>
                        {
                            refusal = Some(error.finding());
                            if let Value::Object(skip) = skipped_left_out(&error, setup) {
                                for (key, value) in skip {
                                    outcome[key] = value;
                                }
                            }
                            None
                        }
                        Err(error) => {
                            outcome["status"] = json!("refused");
                            if let engine::NextPlanError::Pipeline { source, .. } = &error
                                && let Some(cut) = source.omitted.as_deref()
                                && let Some(gaps) = omissions::readout(std::slice::from_ref(cut))
                            {
                                outcome["cutOmissions"] = gaps;
                            }
                            outcome["reason"] = json!(error.reason(setup));
                            refusal = Some(error.finding());
                            outcome["diagnostic"] = error.diagnostic(setup);
                            if let engine::NextPlanError::NoAdaptiveCuts { gaps, .. } = error {
                                adaptive_gaps = gaps;
                            }
                            // A colliding sweep stays in the preview but is absent
                            // from planning stock. Keep that distinction with a
                            // stock refusal even if its path result came from cache.
                            if matches!(
                                outcome["diagnostic"]["code"].as_str(),
                                Some(
                                    "flute_length"
                                        | "finish_stock"
                                        | "stock_clearance"
                                        | "entry_blocked"
                                        | "thread_pilot_missing"
                                )
                            ) && let Some((omitted, _)) =
                                failed_sweeps.iter().find(|(_, failure)| {
                                    matches!(failure, engine::stock::SweepFailure::Contacts(_))
                                })
                            {
                                outcome["diagnostic"]["firstOmittedSweep"] = json!(omitted);
                            }
                            if let Some(text) = &shortfall
                                && let Some(detail) = outcome["diagnostic"]["detail"].as_str()
                            {
                                outcome["diagnostic"]["detail"] =
                                    json!(format!("{detail} {text}").trim_start().to_owned());
                            }
                            None
                        }
                    }
                }
            };
            if let Some(operation) = lengthened_operation {
                job.operations[operation_index] = operation;
            }
            if no_material {
                outcome["diagnostic"] = json!({"code":"no_material_remaining","stage":"Stock"});
                if let Some(tolerance) = hole_tolerance {
                    outcome["reason"] = json!("Remaining stock is within the requested tolerance.");
                    outcome["diagnostic"]["detail"] = json!(format!(
                        "No further machining is required at the requested {tolerance} mm tolerance."
                    ));
                } else {
                    outcome["reason"] = json!("No material remaining.");
                }
            }
            let operation = &mut job.operations[operation_index];
            // Stock an adaptive leaves is reported once, by verification, as
            // located stock-left issues; it is not repeated level by level
            // among the operation's notes.
            done += usize::from(operation.enabled);
            // A suggestion becomes part of the default job only when the
            // strategy can plan it against the selected tool and incoming stock.
            // Keep witnessed breakthrough refusals and finishes taking stock
            // from facing visible so the user can resolve them.
            let switch_off = suggested
                && facing_handoffs[target_index].finish_skin_mm.is_none()
                && !no_material
                && outcome["status"] != "planned"
                && outcome["status"] != "planning"
                && outcome["diagnostic"]["code"] != "breakthrough_fixture";
            let mut finding = finish_planning(&mut outcome, refusal, switch_off);
            if switch_off {
                operation.enabled = false;
                target["enabled"] = json!(false);
            }
            if operation.orientation.is_some() && index.is_some() {
                let frame = operation_setup.as_ref().unwrap_or(setup);
                operation.readouts["selectionFrame"] = json!({
                    "rotation": frame["rotation"],
                    "originModel": frame["origin_model"],
                    "stockBounds": frame["stock"],
                    "partBounds": frame.get("selection_part_bounds").unwrap_or(&frame["part_bounds"]),
                });
            }
            if let Some((planned, published)) = planned {
                if published.is_some() && planned.route_choices {
                    route_choices.push(operation.id.clone());
                }
                intent = planned.intent;
                adaptive_gaps = planned.adaptive_gaps;
                if let Some(execution) = planned.execution {
                    if let Value::Object(readouts) = execution.readouts {
                        // Only this plan's published cut can carry an engagement
                        // warning. Keep its typed witness separate from general
                        // planning notes and the final stock display.
                        if published.is_some()
                            && let Some(diagnostic) = readouts.get(engine::FINISH_STOCK_WARNING)
                        {
                            engagement_notes.push(json!({
                                "kind":"finish_engagement", "severity":"warning",
                                "text":diagnostic["detail"], "diagnostic":diagnostic,
                                "target":{"op":operation.id, "setup":operation.setup},
                            }));
                        }
                        if let Some(leftovers) = readouts
                            .get("wallFinish")
                            .or_else(|| readouts.get("slot"))
                            .or_else(|| readouts.get("drillDepths"))
                            .and_then(|wall| {
                                wall["leftovers"]
                                    .as_array()
                                    .filter(|items| !items.is_empty())
                            })
                        {
                            outcome["wall_leftovers"] = json!(leftovers);
                        }
                        for (key, value) in readouts {
                            operation.readouts[key] = value;
                        }
                    }
                    if !execution.notes.is_empty() {
                        operation.readouts["operationNotes"] = json!(execution.notes);
                    }
                }
                if !planned.record.is_empty() {
                    // The typed record travels with the toolpath, and its
                    // lines join the notes on where the plan stopped short
                    // of the settings.
                    operation.readouts[engine::PlanningRecord::READOUT] = json!(planned.record);
                    let limit_notes = engine::contour::bands::LIMIT_NOTES;
                    let mut lines = operation.readouts[limit_notes]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    // Places are given in the setup frame, as the avoidance
                    // notes give theirs.
                    let to_setup = plan::setup_transform(setup).ok();
                    let to_setup = to_setup
                        .as_ref()
                        .map(|to_setup| to_setup as &dyn Fn([f64; 3]) -> [f64; 3]);
                    lines.extend(planned.record.notes(to_setup).into_iter().map(Value::from));
                    operation.readouts[limit_notes] = json!(lines);
                }
                if let Some(path) = published {
                    if finding.is_none()
                        && let Some(limit) = planned.coverage_limit
                    {
                        finding = Some(*limit);
                    }
                    // What the plan used for each height, beside any heights the user set.
                    if let Some(report) = engine::heights::report(
                        operation.kind,
                        operation_setup.as_ref().unwrap_or(setup),
                        &path,
                    ) {
                        let readout = &mut operation.readouts[spec::heights::KEY];
                        if readout.is_object() {
                            for (key, value) in report.as_object().into_iter().flatten() {
                                readout[key] = value.clone();
                            }
                        } else {
                            *readout = report;
                        }
                    }
                    if !planned.authorized_removal.is_empty() {
                        authorized_removal.insert(id.clone(), planned.authorized_removal);
                    }
                    if !planned.omitted.is_empty() {
                        omitted.insert(id.clone(), planned.omitted);
                    }
                    operation.tool_ids.push(path.tool.0.clone());
                    if let Some(index) = index {
                        near = index.joints;
                        rotary_indexes.insert(id.clone(), near);
                        operation.readouts["rotaryIndex"] =
                            engine::indexed::words(&kinematics, near);
                        if let Some(snapshot) = job_stock.program_view() {
                            incoming_stock.insert(id.clone(), snapshot);
                        }
                    }
                    if path.cutting_length() > 0. {
                        // Only accepted surface cuts in this setup can be a
                        // reference. A refusal or drill cannot replace one.
                        if let Some(tool) =
                            tools.finish_reference(operation.kind, &path.tool.0, planned.allowance)
                        {
                            finishes.push(job::FinishedSurface::new(operation, tool));
                        }
                        cutting_operations.insert(id.clone());
                    }
                    if let PlanScope::Paths { pass, .. } = scope
                        && let Some(built) = &cache.built
                    {
                        built(PlanBuilt {
                            operation: &id,
                            kind: operation.kind.as_str(),
                            setup,
                            path: Some(&path),
                            outcome: &outcome,
                            contacts: &contacts,
                            pass,
                        });
                    }
                    if let Some(missing) = planned.coolant_off {
                        coolant_off.insert(id.clone(), missing);
                    }
                    toolpaths.push(path);
                }
            }
            // A refusal is shown as soon as it is known, like a toolpath.
            if operation.enabled
                && outcome["status"] == "refused"
                && let PlanScope::Paths { pass, .. } = scope
                && let Some(built) = &cache.built
            {
                built(PlanBuilt {
                    operation: &id,
                    kind: operation.kind.as_str(),
                    setup,
                    path: None,
                    outcome: &outcome,
                    contacts: &[],
                    pass,
                });
            }
            if let Some(notes) = outcome
                .get("readouts")
                .and_then(|readouts| readouts.get("restNotes"))
            {
                operation.readouts["restNotes"] = notes.clone();
            }
            publish_operation(operation, &outcome);
            if let Some(notes) = outcome.get("chamfer_notes") {
                operation.readouts["chamferNotes"] = notes.clone();
            }
            if !registry.supports(operation.kind.as_str()) {
                operation.readouts["strategyNote"] = outcome["reason"].clone();
            }
            if let Some(notes) = outcome.get("hole_notes") {
                operation.readouts["holeNotes"] = notes.clone();
            }
            target["params"] = operation.params.clone();
            target["readouts"] = operation.readouts.clone();
            target["status"] = outcome["status"].clone();
            if let Some(reason) = &operation.reason {
                target["reason"] = json!(reason);
            }
            if outcome["status"] == "refused" {
                let reason = operation
                    .reason
                    .as_deref()
                    .unwrap_or("operation was refused");
                blocking_reasons.push(format!("{id}: {reason}"));
                blockers.push(json!({"kind":"refused","text":reason,"target":{"op":id}}));
            }
            // The stock an adaptive leaves is one plain line on its row,
            // besides the located issues verification reports.
            if let Some(warning) = engine::stock_left_warning(
                &adaptive_gaps,
                operation
                    .calculated
                    .as_ref()
                    .and_then(|cut| cut["readouts"]["cuttingLoad"]["effectiveDiameterMm"].as_f64()),
            ) {
                outcome["stockLeft"] = warning;
            }
            operation_outcomes.push(OperationOutcome {
                intent,
                planning_finding: finding,
                value: outcome,
                retained_contacts: contacts,
                adaptive_gaps,
                planning,
            });
        }
        setup["operations"] = setup_operations;
        predecessor_setup = Some(setup);
        programs.push(SetupProgram {
            setup: setup_id,
            work_offset: offset,
            toolpaths,
            allowances,
            authorized_removal,
            omitted,
            rotary_indexes,
            incoming_stock,
            stock_before,
            entry_stock,
        });
    }
    for op in &mut job.operations {
        if let Some(mut outcome) = outcomes.remove(&op.id) {
            if !registry.supports(op.kind.as_str()) {
                outcome["status"] = json!(if op.enabled {
                    "unavailable"
                } else {
                    "disabled"
                });
                if op.enabled {
                    block_unavailable(op, &mut unavailable);
                }
                outcome["reason"] = json!(format!("no strategy available yet for {}", op.kind));
            } else if op.enabled {
                let reason = outcome["reason"]
                    .as_str()
                    .unwrap_or("operation has no setup");
                blocking_reasons.push(format!("{}: {reason}", op.id));
                blockers.push(json!({"kind":"refused","text":reason,"target":{"op":op.id}}));
            }
            op.calculated = None;
            op.params = settings::parameters(&Value::Null, &op.overrides);
            op.readouts = json!({});
            op.regions.clear();
            op.tool_ids.clear();
            op.planned_order = None;
            publish_operation(op, &outcome);
            operation_outcomes.push(OperationOutcome {
                intent: None,
                planning_finding: planning_finding(&outcome, None),
                value: outcome,
                retained_contacts: Vec::new(),
                adaptive_gaps: Vec::new(),
                planning: None,
            });
        }
    }
    let final_stock = matches!(
        scope,
        PlanScope::Paths {
            final_stock: true,
            ..
        }
    );
    if final_stock && let Err(error) = job_stock.settle(&mut cache.operations.commits) {
        failed_sweeps.push(error);
    }
    for (id, failure) in failed_sweeps {
        let operation = job
            .operations
            .iter_mut()
            .find(|op| op.id == id)
            .expect("stock producer belongs to the job");
        let outcome = operation_outcomes
            .iter_mut()
            .find(|outcome| outcome["id"] == id)
            .expect("stock producer has an outcome");
        let error = match failure {
            engine::stock::SweepFailure::Contacts(contacts) => {
                outcome.value["stockOmission"] = json!(STOCK_COLLISION_OMISSION);
                // The replay ran the published path, so each contact names
                // one of its moves.
                let path = programs
                    .iter()
                    .filter(|program| program.setup == operation.setup)
                    .flat_map(|program| program.toolpaths.iter())
                    .find(|path| path.op.0 == id)
                    .ok_or("Stock replay operation has no toolpath")?;
                retain_contacts(
                    &mut outcome.retained_contacts,
                    contacts
                        .iter()
                        .map(|hit| engine::stock::contact_finding(path, hit)),
                    &operation.setup,
                    &id,
                );
                continue;
            }
            engine::stock::SweepFailure::Invalid(refusal) => engine::NextPlanError::Stock {
                operation: id.clone(),
                refusal: Box::new(refusal),
            },
        };
        let reason = error.to_string();
        outcome.value["status"] = json!("refused");
        outcome.value["reason"] = json!(reason);
        outcome.value["diagnostic"] = error.diagnostic(&Value::Null);
        outcome.planning_finding = planning_finding(&outcome.value, Some(error.finding()));
        if let Some(fields) = outcome.value.as_object_mut() {
            fields.shift_remove("fixture_leftovers");
            fields.shift_remove("wall_leftovers");
            fields.shift_remove("cutOmissions");
        }
        outcome.adaptive_gaps.clear();
        outcome.retained_contacts.clear();
        operation.tool_ids.clear();
        publish_operation(operation, outcome);
        for setup in geometry["setups"].as_array_mut().into_iter().flatten() {
            if let Some(target) = setup["operations"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .find(|target| target["id"] == id)
            {
                target["status"] = outcome["status"].clone();
                target["reason"] = outcome["reason"].clone();
                break;
            }
        }
        if let Some(program) = programs
            .iter_mut()
            .find(|program| program.setup == operation.setup)
        {
            program.toolpaths.retain(|path, _| path.op.0 != id);
            program.allowances.remove(&id);
            program.authorized_removal.remove(&id);
            program.rotary_indexes.remove(&id);
            program.incoming_stock.remove(&id);
        }
        cutting_operations.remove(&id);
        blocking_reasons.push(format!("{id}: {reason}"));
        blockers.push(json!({"kind":"refused","text":reason,"target":{"op":id}}));
    }
    if rotary {
        for program in &mut programs {
            let setup = geometry["setups"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|setup| setup["id"] == program.setup)
                .ok_or("Missing rotary setup")?;
            let mount = engine::environment::setup_mount(setup)?;
            let bounds = chipwise_geom::Aabb3 {
                min: chipwise_geom::Point3::from_array(stock.min),
                max: chipwise_geom::Point3::from_array(stock.max),
            };
            connect_indexes(
                &mut program.toolpaths,
                &mut operation_outcomes,
                &mut job.operations,
                &kinematics,
                &mount,
                bounds,
            )?;
        }
    }
    warnings.extend(
        programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .filter(|path| path.uses_wear_compensation())
            .map(|path| {
                PlanWarning::operation(
                    PlanWarningCode::WearCompensation,
                    &path.op.0,
                    "Uses controller wear compensation (G41/G42).",
                )
            }),
    );
    drill_exit::reconcile(
        &mut warnings,
        &job,
        stock,
        &library,
        &programs,
        &operation_outcomes,
    );
    warnings.extend(feature_coverage::notes(
        &part.analysis,
        &mut geometry,
        operation_outcomes.iter().map(|outcome| &outcome.value),
        &cutting_operations,
        &rough_from,
    ));
    let empty = programs.iter().all(|program| program.toolpaths.is_empty());
    let operations: HashMap<_, _> = job
        .operations
        .iter()
        .map(|op| (op.id.as_str(), op))
        .collect();
    // A coolant the machine or the post cannot give is a warning (Gardner,
    // 2026-12-09): the toolpath is posted with the coolant off instead, as
    // it was published, and the line says so. The setting is named first,
    // then what the path asked for. The typed cause goes with the line.
    let mut coolant_blocked = HashSet::new();
    for program in &programs {
        for path in &program.toolpaths {
            let id = path.op.0.clone();
            let setting = operations
                .get(id.as_str())
                .and_then(|op| {
                    serde_json::from_value::<CoolantMode>(op.params["coolant"]["value"].clone())
                        .ok()
                })
                .unwrap_or_else(|| settings::toolpath_coolant(effective_coolant));
            let Some((request, selected, missing)) = coolant_unavailable(setting)
                .map(|missing| (CoolantRequest::Setting, setting, missing))
                .or_else(|| {
                    let &(mode, missing) = coolant_off.get(&id)?;
                    Some((CoolantRequest::Path, mode, missing))
                })
            else {
                continue;
            };
            if coolant_blocked.insert(id.clone()) {
                let cause = CoolantCause {
                    operation: Some(id.clone()),
                    setup: Some(program.setup.clone()),
                    ..CoolantCause::new(
                        request,
                        selected,
                        CoolantMode::Off,
                        missing,
                        machine,
                        dialect.as_ref(),
                    )
                };
                blockers.push(json!({
                    "kind":"unsupported_coolant", "severity":"warning",
                    "text":format!("{}, so it is posted with the coolant off.", cause.reason()),
                    "target":{"op":id, "setup":program.setup},
                    "coolantCause":cause,
                }));
            }
        }
    }
    if empty {
        blocking_reasons.push(NO_TOOLPATHS.into());
    } else {
        for (reason, blocker) in unavailable {
            blocking_reasons.push(reason);
            blockers.push(blocker);
        }
    }
    let mut adequacy_notes = Vec::new();
    let mut workholding_findings = Vec::new();
    if !outline {
        // A fresh bar is already round before the first stock commit.
        let round_blank = bar.and_then(|(start, end, radius)| {
            chipwise_stockview::AnalyticStock::new(
                chipwise_stockview::StockBlank::Cylinder {
                    start: start.into(),
                    end: end.into(),
                    radius,
                },
                job.finish_tolerance_mm,
            )
            .ok()
        });
        for (setup, program) in geometry["setups"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .zip(&programs)
        {
            // Keep the jaw geometry check separate from the force model. A
            // large nominal holding factor cannot establish flat contact.
            let entry = program.entry_stock.as_deref().or_else(|| {
                round_blank
                    .as_ref()
                    .map(|blank| blank as &dyn chipwise_stockview::StockSnapshot)
            });
            if let Some(mut findings) = workholding::grip_findings(setup, entry) {
                for finding in &mut findings {
                    finding.setup = Some(program.setup.clone());
                }
                let text = findings
                    .iter()
                    .map(chipwise_finding::Finding::text)
                    .collect::<Vec<_>>()
                    .join(" ");
                adequacy_notes.push(json!({
                    "kind":"vise_grip", "severity":"warning", "text":text,
                    "target":{"setup":program.setup}, "workholdingFindings":findings,
                }));
                workholding_findings.extend(findings);
            }
            let Some(assessment) = workholding::assess(
                setup,
                program,
                &operations,
                &library,
                &job.material,
                carried_centers.get(&program.setup).copied(),
                bar_blank,
            ) else {
                continue;
            };
            let text = format!(
                "Setup {} workholding. {}",
                program.setup, assessment.summary
            );
            let mut target = json!({"setup":program.setup});
            if let Some(load) = &assessment.heaviest_operation {
                target["op"] = json!(load.id);
            }
            match assessment.classification {
                workholding::Classification::Ok | workholding::Classification::Unrated => {},
                workholding::Classification::Warn => adequacy_notes.push(json!({
                    "kind":"workholding_adequacy_warning", "severity":"warning", "text":text, "target":target,
                    "workholdingFindings":assessment.findings, "overhangMm":assessment.overhang_mm,
                })),
                workholding::Classification::Refuse => {
                    blocking_reasons.push(text.clone());
                    blockers.push(json!({
                        "kind":"workholding_adequacy_refused", "severity":"error", "text":text, "target":target,
                        "workholdingFindings":assessment.findings, "overhangMm":assessment.overhang_mm,
                    }));
                }
            }
            setup["workholding_adequacy"] = json!(assessment);
            workholding_findings.extend(assessment.findings);
        }
    }
    for blocker in fixtures::rotary_blockers(&job.setups, bar_blank)
        .chain(fixtures::plan_blockers(&geometry, &job.stock, bar_blank))
    {
        blocking_reasons.push(blocker["text"].as_str().unwrap_or_default().to_owned());
        blockers.push(blocker);
    }
    for outcome in &operation_outcomes {
        let contacts = outcome.retained_contacts();
        if !outcome.holds_collision() {
            continue;
        }
        let mut text = format!(
            "{}: {}. Change the toolpath or the setup before posting.",
            outcome["name"].as_str().unwrap_or("Toolpath"),
            outcome.clearance_summary()
        );
        if let Some(omission) = outcome["stockOmission"].as_str() {
            text.push(' ');
            text.push_str(omission);
        }
        if let Some(advice) = outcome["collision_advice"].as_str() {
            text.push(' ');
            text.push_str(advice);
        }
        blocking_reasons.push(text.clone());
        // One blocker for the operation, naming each contact it keeps. What
        // was cut out or left out of the path is no contact on it.
        let mut target = json!({"op":outcome["id"], "setup":outcome["setup"]});
        if !contacts.is_empty() {
            let findings: Vec<_> = contacts.iter().map(chipwise_finding::Finding::id).collect();
            target["findings"] = json!(findings);
        }
        blockers.push(json!({
            "kind":"collision", "severity":"error", "text":text, "target":target,
        }));
    }
    let export = ExportEligibility {
        eligible: blocking_reasons.is_empty(),
        blocking_reasons,
    };
    // The stock a large blank was planned on, when it is coarser than asked:
    // a diagnostic, since nothing in the job changes it.
    if let Some(coarse) = job_stock.coarse().filter(|_| crate::timing::enabled()) {
        eprintln!("chipwise-cam stock: {}", coarse.text());
    }
    let mut notes: Vec<_> = warnings
        .iter()
        .map(|warning| json!(warning.to_string()))
        .collect();
    notes.extend(adequacy_notes);
    notes.extend(fixtures::detached_keep_out_notes(
        &geometry,
        &job.fixtures,
        &job.stock,
        bar_blank,
    ));
    notes.extend(engagement_notes);
    notes.extend(operation_outcomes.iter().filter_map(|outcome| {
        let limit = outcome.planning_finding.as_ref()?;
        if outcome["status"] != "planned" || limit.code != chipwise_finding::code::BALL_OBSTRUCTION
        {
            return None;
        }
        let at = geometry["setups"]
            .as_array()?
            .iter()
            .find(|setup| setup["id"] == outcome["setup"])
            .and_then(|setup| plan::setup_transform(setup).ok())
            .zip(limit.at)
            .map(|(work, point)| chipwise_finding::At {
                frame: chipwise_finding::Frame::Setup,
                xyz: work(point.xyz),
            });
        Some(json!({
            "kind":"finish_coverage", "severity":limit.severity, "text":limit.text(),
            "target":{"op":limit.op, "setup":limit.setup},
            "diagnostic":{"at":at,"findingEvidence":chipwise_finding::FindingEvidence::from(limit)},
        }))
    }));
    let air_blast = matches!(job.coolant, Coolant::Air | Coolant::Auto)
        && dialect.coolant_code(CoolantMode::Air, &tcp_options) == Some("M7");
    notes.extend(job.operations.iter().filter_map(|op| {
        let data = &op.readouts["chipEvacuation"];
        let ratio = data["depthToDiameter"].as_f64()?;
        let [x, y, z] = serde_json::from_value::<[f64; 3]>(data["location"].clone()).ok()?;
        let retracts = data["retracts"].as_u64()?;
        let mut text = format!(
            "Chip evacuation for the closed roughing cavity at X{x:.2} Y{y:.2} Z{z:.2} mm. Depth is {ratio:.2}× tool diameter."
        );
        if data["enabled"] == false {
            text.push_str(" No periodic chip-clearance retracts; clear chips with air blast or coolant.");
        } else if retracts == 0 {
            text.push_str(" No periodic chip-clearance retract was scheduled.");
        } else {
            text.push_str(&format!(" {retracts} full chip-clearance retracts with fed returns."));
        }
        if air_blast {
            if op.params["coolant"]["value"] == "air" && !coolant_blocked.contains(op.id.as_str()) {
                text.push_str(" Air blast uses M7.");
            } else {
                text.push_str(" The post declares M7 air blast.");
            }
        }
        Some(json!({
            "kind":"chip_evacuation", "severity":"note", "text":text,
            "target":{"op":op.id, "setup":op.setup, "location":[x,y,z]},
            "diagnostic":data,
        }))
    }));
    if coolant.value != coolant.recommended
        && let Some(reason) = &coolant.reason
        && let Some(cause) = &coolant.fallback
    {
        notes.push(
            json!({"kind":"coolant_fallback", "severity":"note", "text":reason,
            "target":{"field":"coolant"}, "coolantCause":cause}),
        );
    }
    notes.extend(
        job.operations
            .iter()
            .filter(|op| op.enabled && !op.tool_ids.is_empty())
            .flat_map(|op| {
                operation_metadata::thin_chips(op)
                    .into_iter()
                    .map(move |cause| {
                        json!({
                            "kind":"rubbing", "severity":"warning", "text":cause.text,
                            "target":{"op":op.id, "setup":op.setup}, "cause":cause,
                        })
                    })
            }),
    );
    // Where a toolpath stopped short of what its settings asked for.
    notes.extend(
        job.operations
            .iter()
            .filter(|op| op.enabled)
            .flat_map(|op| {
                op.readouts[engine::contour::bands::LIMIT_NOTES]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(move |text| {
                        json!({
                            "kind":"limit", "severity":"warning", "text":text,
                            "target":{"op":op.id, "setup":op.setup},
                        })
                    })
            }),
    );
    notes.extend(operation_outcomes.iter().flat_map(|outcome| {
        outcome.fixture_leftovers().map(|fixture| {
            json!({
                "kind":"left", "severity":"warning",
                "text":verification::fixture_leftover_message(fixture),
                "target":{"op":outcome["id"], "setup":outcome["setup"], "fixture":fixture},
            })
        }).chain(outcome.avoidance_leftovers().map(|entry| {
            json!({
                "kind":"left", "severity":"note", "text":entry["text"],
                "target":{"op":outcome["id"], "setup":outcome["setup"], "avoidance":entry["at"]},
            })
        })).chain(outcome.wall_leftovers().map(|leftover| {
            json!({
                "kind":"left", "severity":leftover["severity"].as_str().unwrap_or("note"),
                "text":leftover["text"], "radiusMm":leftover["radiusMm"],
                "target":{"op":outcome["id"], "setup":outcome["setup"], "wallLeftover":leftover["name"]},
            })
        }))
    }));
    let mut readiness = json!({
        "state": if empty { "empty" } else if export.eligible { "ready" } else { "blocked" },
        "message": empty.then_some(NO_TOOLPATHS),
        "blockers": blockers,
        "notes": notes,
    });
    let leftovers = verification::leftover_count(&notes);
    if leftovers > 0 {
        readiness["leftoverCount"] = json!(leftovers);
    }
    for op in &mut job.operations {
        // A suggested operation has no pins yet (#118).
        op.overrides = pins.get(&op.id).cloned().unwrap_or_default();
    }
    Ok(Planned {
        motion: Default::default(),
        route_choices,
        job,
        plan: geometry,
        setup_geometry,
        programs,
        operation_outcomes,
        workholding_findings,
        readiness,
        warnings,
        export,
        effective_post_options,
        committed_stock: if final_stock {
            job_stock.finish(&mut cache.operations.commits)
        } else {
            None
        },
    })
}

fn publish_operation(operation: &mut Operation, outcome: &Value) {
    operation.status = outcome["status"].as_str().map(String::from);
    operation.reason = outcome["reason"].as_str().map(String::from);
    for region in &mut operation.regions {
        region.status = operation.status.clone().unwrap_or_default();
        region.reason = operation.reason.clone();
    }
}

fn remove_internal_mesh(target: &mut Value) {
    if let Some(target) = target.as_object_mut() {
        operation_targets::surface::clear_support(target);
        for field in ["positions", "indices", "face_ranges"] {
            target.remove(field);
        }
    }
}

type BoundaryQuery<'a> = (&'a str, &'a BoundaryCapture);

fn normalize_geometry(
    plan: &mut Value,
    job: &mut Job,
    part: &Part,
    tools: Option<&job::Library<'_>>,
    boundary: Option<BoundaryQuery<'_>>,
) -> Result<(HashMap<String, Value>, HashSet<String>), String> {
    let mut authored = HashMap::new();
    let mut positions = HashMap::new();
    let mut sequence = HashMap::<String, u32>::new();
    for mut operation in std::mem::take(&mut job.operations) {
        // A UUID names a cut, never its priority. Resolve missing order
        // before traversing any maps of geometry or operation identities.
        let position = sequence.entry(operation.setup.clone()).or_default();
        if !job
            .setups
            .iter()
            .any(|s| s.id == operation.setup && s.builds_fixture())
        {
            operation.order.get_or_insert(*position);
        }
        *position += 1;
        if operation.kind != OpKind::Bore
            && (operation.targets.is_some()
                || operation.geometry.is_some()
                    && operation_targets::canonical_kind(operation.kind.as_str())
                        .is_some_and(|kind| operation_targets::rest_kind(kind.as_str())))
        {
            if let Some(kind) = operation_targets::canonical_kind(operation.kind.as_str()) {
                operation.kind = kind;
            }
        }
        if operation.geometry.is_some() || operation.targets.is_some() {
            if operation.id.is_empty() {
                operation.id = Uuid::new_v4().to_string();
            }
            let generated = operation
                .id
                .strip_prefix(&format!("{}-", operation.setup))
                .and_then(|suffix| suffix.rsplit_once('-'))
                .is_some_and(|(kind, hash)| {
                    !kind.is_empty()
                        && hash.len() == 16
                        && hash.bytes().all(|b| b.is_ascii_hexdigit())
                });
            if !generated && Uuid::parse_str(&operation.id).is_err() {
                return Err(format!("user operation {} needs a UUID", operation.id));
            }
        }
        if operation.overrides.keys().any(|key| key.starts_with("__"))
            || operation
                .geometry
                .as_ref()
                .is_some_and(|g| g.get("template").is_some())
        {
            return Err(format!(
                "Operation {} uses an obsolete geometry selection. Select its geometry again.",
                operation.id
            ));
        }
        let key = operation.id.clone();
        positions.insert(key.clone(), positions.len());
        if key.is_empty() || authored.insert(key, operation).is_some() {
            return Err("operation IDs must be nonempty and unique".into());
        }
    }
    let mut outcomes = HashMap::new();
    let mut suggestions = HashSet::new();
    let rigid_tap = job.rigid_tapping();
    let setups = plan["setups"].as_array_mut().ok_or("plan has no setups")?;
    let mut used_offsets = settings::effective_setups(job)
        .into_iter()
        .map(|setup| setup.work_offset)
        .filter(|offset| !offset.is_empty())
        .collect::<HashSet<_>>();
    let standalone_bottom = setups.len() == 1 && setups[0]["rotation"][2] == json!([0, 0, -1]);
    // Turned operations resolve their targets in their own index frame.
    let rotary_model = (rotary_plan::carries_bar(job, part)?
        || job
            .operations
            .iter()
            .chain(authored.values())
            .any(|operation| operation.orientation.is_some()))
    .then(|| catalogs::job_rotary_model(job))
    .and_then(Result::ok)
    .filter(|model| !model.rotaries().is_empty());
    let mut normalized_setups = Vec::new();
    for (setup_index, document) in setups.iter_mut().enumerate() {
        let id = document["id"]
            .as_str()
            .ok_or("missing setup ID")?
            .to_owned();
        let mut setup = job
            .setups
            .iter()
            .find(|setup| setup.id == id)
            .ok_or("invalid setup ID")?
            .clone();
        let (workholding, source) = job.workholding_setting(Some(&setup));
        let offset_override = settings::setup_offset_override(job, setup_index == 0);
        let offset_source = if offset_override.is_some() || !setup.work_offset.is_empty() {
            "job"
        } else {
            "auto"
        };
        if setup.work_offset.is_empty() {
            let offset = offset_override
                .map(|offset| offset.code())
                .or_else(|| {
                    chipwise_post::WorkOffset::CODES
                        .iter()
                        .copied()
                        .find(|offset| !used_offsets.contains(*offset))
                })
                .ok_or("no work offset is available for the setup")?;
            setup.work_offset = offset.into();
            used_offsets.insert(setup.work_offset.clone());
        }
        normalized_setups.push(setup.clone());
        settings::configure_setup(job, setup_index == 0, &mut setup);
        document["work_offset"] = json!(setup.work_offset);
        document["work_offset_number"] = json!(setup.offset_number()?);
        document["work_offset_source"] = json!(offset_source);
        document["workholding"] = json!({"value":workholding,"source":source});
        // The margin every tool keeps from this setup's fixtures (#154).
        document["fixture_clearance_mm"] = json!(setup.fixture_clearance.unwrap_or(0.0));
        // Heights of cuts that turn the part are radii from this line.
        if let Some(line) = rotary_plan::height_line(job, part, &setup)? {
            document["rotary_line"] = line;
        }
        // The chuck and tailstock that hold a setup turning on the rotary.
        if let Some(chuck) = &setup.chuck {
            document["chuck"] = json!(chuck);
        }
        // Until paths are planned every setup is shown held on the blank.
        document["incoming_stock"] = document["stock"].clone();
        document["incoming_stock_source"] = json!(engine::stock::EntrySource::Blank);
        document["gripped_stock"] = document["stock"].clone();
        fixtures::resolve(
            document,
            &job.fixtures.for_setup(setup.vise.as_ref()),
            Some(workholding.into()),
            part,
        )?;
        let frame = GeometryFrame {
            rotation: setup.axes.rows()?,
            origin_model: serde_json::from_value(document["origin_model"].clone())
                .map_err(|error| format!("setup origin: {error}"))?,
        };
        let transform = plan::setup_transform(document)?;

        let templates = document
            .as_object_mut()
            .and_then(|setup| setup.remove("operations"))
            .and_then(|operations| match operations {
                Value::Array(templates) => Some(templates),
                _ => None,
            })
            .ok_or("setup has no operations")?;
        // Round bar on a rotary: floors that are coaxial cylinders are cut
        // as wrapped pockets, after the stock is roughed.
        let mut templates = templates;
        let rotary_bar = setup_index == 0 && rotary_plan::carries_bar(job, part)?;
        if rotary_bar {
            // Turning the bar reaches its surfaces; a three-axis surface
            // pass from above would run into its grooves and pockets.
            templates.retain(|op| {
                op["kind"] != strategy_targets::PARALLEL_FINISH
                    && op["kind"] != strategy_targets::WATERLINE_FINISH
                    && op["kind"] != strategy_targets::FACING
            });
            // From above, the bar is roughed down to its axis; toolpaths at
            // other angles reach what lies below.
            if let Some(level) = rotary_plan::axis_level(document) {
                for op in &mut templates {
                    if op["kind"] == strategy_targets::ROUGHING && op["orientation"].is_null() {
                        let floor = op["floor_z"].as_f64().map_or(level, |z| z.max(level));
                        op["floor_z"] = json!(floor);
                        op["rotary_floor_z"] = json!(floor);
                    }
                }
            }
            // Finish surfaces off the centreline after the wrapped floors.
            let mut turned = rotary_plan::wrapped_floors(job, part)?;
            turned.extend(rotary_plan::turned_finish(job, part)?);
            // A prismatic outside is finished turning.
            turned.extend(rotary_plan::outer_finish(job, part)?);
            let at = templates
                .iter()
                .position(|op| op["kind"] == strategy_targets::ROUGHING)
                .map_or(0, |index| index + 1);
            templates.splice(at..at, turned);
        }
        let surface = operation_targets::SurfaceTargets::new(part, document)
            .finishing(job.finish_tolerance_mm);
        operation_targets::bound_slot_rims(&mut templates, &surface);
        let templates = templates;
        let index_templates = |operation: &Operation| -> Option<Result<IndexTemplates, String>> {
            let model = rotary_model.as_ref()?;
            operation.orientation?;
            Some(index_frame_templates(
                model, part, document, operation, &templates,
            ))
        };
        let roughing = templates
            .iter()
            .find(|op| op["kind"] == strategy_targets::ROUGHING);
        let facing = templates
            .iter()
            .find(|op| op["kind"] == strategy_targets::FACING);
        let mut entries = Vec::new();
        let mut auto_deburr = job
            .prefs
            .auto_chamfer
            .then(|| {
                templates
                    .iter()
                    .filter(|template| {
                        template["kind"] == strategy_targets::EDGE_CHAMFER
                            && template["auto_deburr"] == true
                            && template["target_filter"] != "edgeSelection"
                    })
                    .cloned()
                    .map(|mut template| {
                        template["from_job_preference"] = json!(true);
                        template
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|regions| !regions.is_empty());
        // A single stable preference-driven operation can cover several Z levels.
        let old_deburr_id = operation_id(
            &id,
            strategy_targets::EDGE_CHAMFER.as_str(),
            &json!({"target_key":"job-deburr"}),
        );
        if auto_deburr.is_none() {
            authored.remove(&old_deburr_id);
        }
        // Roughing suggested beside hole operations leaves the holes to
        // them, as a setting of its own the programmer can change. A
        // suggestion is returned without pins (#118), so this is its
        // default each time it is normalized, under any value pinned on it.
        let hole_operations = templates.iter().any(|template| {
            template["optional_thread"] != true
                && template["kind"]
                    .as_str()
                    .and_then(|kind| kind.parse::<spec::OpKind>().ok())
                    .is_some_and(|kind| kind.spec().ui_kinds[0].group == spec::Group::Holes)
        });
        let suggested_roughing = |operation: &mut Operation| {
            if hole_operations {
                operation
                    .overrides
                    .entry(spec::adaptive::RESERVE_HOLES)
                    .or_insert(json!(true));
            }
        };
        for (index, mut geometry) in templates.iter().cloned().enumerate() {
            if geometry["target_filter"] == "edgeSelection" {
                continue;
            }
            if geometry["auto_deburr"] == true {
                let Some(regions) = auto_deburr.take() else {
                    continue;
                };
                geometry = json!({"kind":strategy_targets::EDGE_CHAMFER,"target_key":"job-deburr","regions":regions});
            }
            let kind: spec::OpKind = geometry["kind"]
                .as_str()
                .ok_or("missing operation kind")?
                .parse()
                .map_err(|error: spec::UnknownOpKind| error.to_string())?;
            let template_id = operation_id(&id, kind.as_str(), &geometry);
            if geometry["optional_thread"] == true && !authored.contains_key(&template_id) {
                continue;
            }
            // An existing pocket floor keeps its saved identity and
            // settings. New jobs mill the same geometry as a slot.
            if geometry.get("replaces_slot_floor").is_some_and(|floor| {
                authored.contains_key(&operation_id(
                    &id,
                    strategy_targets::FLAT_FINISH.as_str(),
                    floor,
                ))
            }) || geometry["slot_floor_fallback"] == true && !authored.contains_key(&template_id)
            {
                continue;
            }
            // Editing a generated operation retains its identity but replaces its
            // template. Resolve it once in the same pass as any authored operation.
            if authored
                .get(&template_id)
                .is_some_and(|op| op.targets.is_some() || op.geometry.is_some())
            {
                continue;
            }
            let mut saved = authored.remove(&template_id);
            if setup.builds_fixture()
                && saved.is_none()
                && kind == strategy_targets::THREAD
                && !rigid_tap
            {
                let tap_id = operation_id(&id, strategy_targets::TAP_KIND.as_str(), &geometry);
                if authored.get(&tap_id).is_some_and(|op| {
                    op.geometry.is_none()
                        && op.targets.is_none()
                        && op.orientation.is_none()
                        && op.overrides.is_empty()
                }) {
                    saved = authored.remove(&tap_id);
                    if let Some(op) = &mut saved {
                        op.name.clear();
                    }
                    suggestions.insert(template_id.clone());
                }
            }
            if saved.is_none() {
                // A setup offers its recognized operations only once asked.
                if !setup.builds_fixture() {
                    continue;
                }
                suggestions.insert(template_id.clone());
            }
            let mut operation = saved.unwrap_or_else(|| Operation {
                // A standalone bottom setup faces to size by default. Offer
                // a separate finish of that plane as an opt-in operation.
                enabled: !(standalone_bottom
                    && kind == strategy_targets::FLAT_FINISH
                    && facing.is_some_and(|target| job::facing_covers_finish(target, &geometry))),
                // A generated setup retains the planned skin for its other side.
                roughing_depth: spec::heights::RoughingDepth::FeatureFloor,
                ..Operation::new(kind)
            });
            operation.id = template_id;
            operation.setup = id.clone();
            operation.kind = kind;
            if setup.builds_fixture() && strategy_targets::is_roughing(kind) {
                suggested_roughing(&mut operation);
            }
            operation.order.get_or_insert(index as u32);
            if let Some(Err(refusal)) = index_templates(&operation) {
                geometry = json!({"refusal":refusal});
            }
            rotary_plan::fit_wrapped_tool(operation.kind, &mut geometry, part);
            operation_metadata::name_operation(&mut operation, &geometry);
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        let mut user_ids = authored
            .values()
            // Old suggestions may no longer have a template. Keep a withdrawn
            // operation visible so the user can remove or replace it explicitly.
            .filter(|op| {
                op.setup == id
                    && (op.geometry.is_some()
                        || op.targets.is_some()
                        || spec::picker::withdrawn_kind(op.kind))
            })
            .map(|op| op.id.clone())
            .collect::<Vec<_>>();
        user_ids.sort_by_key(|id| positions[id]);
        for operation_id in user_ids {
            let mut operation = authored
                .remove(&operation_id)
                .expect("known user operation");
            operation.order.get_or_insert(entries.len() as u32);
            let selected = operation.targets.is_some();
            let turned = index_templates(&operation);
            let (resolve_in, index_surface) = match &turned {
                Some(Ok(turned)) => (
                    turned.templates.as_slice(),
                    Some(
                        operation_targets::SurfaceTargets::new(part, &turned.setup)
                            .finishing(job.finish_tolerance_mm),
                    ),
                ),
                _ => (templates.as_slice(), None),
            };
            // A facing can be authored without a roughing suggestion. An
            // index changes the tool axis even when the setup has a facing.
            // Preserve the separate turning policy for round bar.
            let requested;
            let resolve_in = if selected && operation.kind == spec::OpKind::Facing && !rotary_bar {
                match &turned {
                    Some(Ok(index)) => {
                        requested = plan::authored_facing(part, &index.setup)?;
                        requested.as_slice()
                    }
                    None if facing.is_none() => {
                        requested = plan::authored_facing(part, document)?;
                        requested.as_slice()
                    }
                    _ => resolve_in,
                }
            } else {
                resolve_in
            };
            let surface = index_surface.as_ref().unwrap_or(&surface);
            let mut geometry = match if !selected
                && operation.geometry.is_none()
                && spec::picker::withdrawn_kind(operation.kind)
            {
                Err(spec::picker::WITHDRAWN_REASON.to_owned())
            } else if let Some(Err(refusal)) = &turned {
                Err(refusal.clone())
            } else if selected {
                if let Some((_, out)) = boundary.filter(|(id, _)| *id == operation.id) {
                    surface.query_area(&operation, resolve_in, out)
                } else {
                    operation_targets::geometry(&operation, resolve_in, surface)
                }
            } else if operation.kind == strategy_targets::SWARF_FINISH {
                operation
                    .geometry
                    .as_ref()
                    .ok_or_else(|| "Missing swarf guides".into())
                    .and_then(|source| user_geometry(operation.kind.as_str(), source, roughing))
            } else if operation.orientation.is_some() {
                user_geometry(
                    operation.kind.as_str(),
                    operation
                        .geometry
                        .as_ref()
                        .ok_or("missing operation geometry")?,
                    roughing,
                )
            } else {
                settings::reframe_geometry(&operation, &frame, &transform)
                    .and_then(|source| user_geometry(operation.kind.as_str(), &source, roughing))
            } {
                Ok(mut geometry) => {
                    if selected
                        && index_surface.is_some()
                        && operation.kind == spec::OpKind::OutsideProfile
                    {
                        // Both STEP picks and any supporting sections were
                        // resolved in this index. Never mark inherited geometry.
                        geometry["index_chart"] = json!(true);
                    }
                    if !selected
                        && operation.orientation.is_none()
                        && operation.kind != strategy_targets::SWARF_FINISH
                    {
                        operation
                            .geometry_frame
                            .get_or_insert_with(|| frame.clone());
                    }
                    geometry
                }
                Err(error) => json!({"refusal": error}),
            };
            rotary_plan::fit_wrapped_tool(operation.kind, &mut geometry, part);
            operation_metadata::name_operation(&mut operation, &geometry);
            bind_operation(&mut geometry, &operation);
            entries.push((operation, geometry));
        }
        if setup.builds_fixture() && !job.prefs.keep_operation_order {
            order_finish_preparation(&mut entries, part);
        }
        let rest_prefix = format!("{id}-roughing-rest-");
        if (setup.builds_fixture() || authored.keys().any(|key| key.starts_with(&rest_prefix)))
            && let Some(tools) = tools
        {
            let targets = automatic_floor_rest(
                &entries,
                document,
                part,
                tools,
                &job.prefs,
                job.finish_tolerance_mm,
            );
            for (order, mut geometry) in targets {
                let target_id = operation_id(&id, "roughing-rest", &geometry);
                if entries.iter().any(|(op, _)| op.id == target_id) {
                    continue;
                }
                let saved = authored.remove(&target_id);
                if saved.is_none() {
                    // A rest cut is a suggestion too. Replan a saved one, but
                    // do not recreate a deleted cut in a manual setup.
                    if !setup.builds_fixture() {
                        continue;
                    }
                    suggestions.insert(target_id.clone());
                }
                let mut operation = saved.unwrap_or_else(|| Operation::new(spec::OpKind::Roughing));
                if setup.builds_fixture() {
                    suggested_roughing(&mut operation);
                }
                operation.id = target_id;
                operation.setup.clone_from(&id);
                operation.kind = spec::OpKind::Roughing;
                operation.order = operation.order.or(order);
                rotary_plan::fit_wrapped_tool(operation.kind, &mut geometry, part);
                operation_metadata::name_operation(&mut operation, &geometry);
                bind_operation(&mut geometry, &operation);
                entries.push((operation, geometry));
            }
        }
        let is_generated_rest =
            |op: &Operation| setup.builds_fixture() && op.id.starts_with(&rest_prefix);
        entries.sort_by(|(a, _), (b, _)| {
            a.order
                .cmp(&b.order)
                .then_with(|| is_generated_rest(b).cmp(&is_generated_rest(a)))
                .then_with(|| positions.get(&a.id).cmp(&positions.get(&b.id)))
                .then_with(|| a.id.cmp(&b.id))
        });
        if setup.builds_fixture() && entries.iter().any(|(op, _)| is_generated_rest(op)) {
            // Generated rest starts at its finish's position. Persist their
            // resolved order so a workbench insertion preserves the prefix.
            for (index, (op, _)) in entries.iter_mut().enumerate() {
                op.order = Some(index as u32);
            }
        }
        if entries
            .iter()
            .any(|(operation, _)| operation.kind == spec::OpKind::FlatFinish)
            && let Ok(incidence) = part.edge_faces()
        {
            for (operation, geometry) in entries.iter_mut().filter(|(operation, geometry)| {
                operation.kind == spec::OpKind::FlatFinish && geometry.get("refusal").is_none()
            }) {
                if let Err(message) = feature_groups::bind_floor_patches(geometry, &incidence)
                    && !operation.group_overrides.is_empty()
                {
                    geometry["refusal"] = json!(message);
                }
            }
        }
        finish_selection::assign_flat_faces(&mut entries, &templates, job.finish_tolerance_mm);
        let mut ops = Vec::with_capacity(entries.len());
        for (operation, mut geometry) in entries {
            geometry["params"]["rigidTap"] = settings::rigid_tap_param(job.rigid_tapping());
            let status = if operation.enabled {
                "requested"
            } else {
                "disabled"
            };
            let mut outcome = json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "name":operation.name, "status":status});
            if !operation.enabled
                && let Some(reason) = &operation.reason
            {
                outcome["reason"] = json!(reason);
            }
            if outcomes.insert(operation.id.clone(), outcome).is_some() {
                return Err("generated operation identities are ambiguous".into());
            }
            ops.push(geometry);
            job.operations.push(operation);
        }
        document["operations"] = Value::Array(ops);
    }
    let mut stale: Vec<_> = authored.into_values().collect();
    stale.sort_by_key(|op| positions[&op.id]);
    for mut operation in stale {
        if operation.targets.is_none()
            && operation.geometry.is_none()
            && operation
                .id
                .starts_with(&format!("{}-roughing-rest-", operation.setup))
        {
            continue;
        }
        if matches!(
            operation.kind,
            strategy_targets::FACING | strategy_targets::OUTSIDE_PROFILE
        ) && operation.geometry.is_none()
            && operation.targets.is_none()
            && operation.enabled
            && operation.overrides.is_empty()
            && setups.iter().any(|setup| setup["id"] == operation.setup)
        {
            continue;
        }
        operation_metadata::name_operation(&mut operation, &Value::Null);
        let status = if operation.enabled {
            "refused"
        } else {
            "disabled"
        };
        outcomes.insert(operation.id.clone(), json!({"id":operation.id, "setup":operation.setup, "kind":operation.kind, "name":operation.name, "status":status,
            "reason":"saved operation no longer matches the STEP geometry or a configured setup"}));
        job.operations.push(operation);
    }
    job.setups = normalized_setups;
    Ok((outcomes, suggestions))
}

/// Whether the last plan switched this suggested operation off because it
/// could not plan it. Its saved status and reason say so.
pub fn switched_off(operation: &Operation) -> bool {
    !operation.enabled
        && operation.reason.is_some()
        && operation.status.as_deref() == Some("disabled")
}

/// Whether target generation treats this finish as requested. A finish the
/// last plan switched off still shapes the floor rest and order it shaped in
/// that plan, so planning a saved job reproduces it. Rest cuts still need an
/// enabled rougher before them.
fn requested(operation: &Operation) -> bool {
    operation.enabled || switched_off(operation)
}

fn adjoining_walls<'a>(
    entries: &'a [(Operation, Value)],
    part: &Part,
    target: &Value,
    floor: f64,
) -> impl Iterator<Item = (&'a Operation, &'a Value, &'a Value)> {
    let neighbors: HashSet<_> = target["target_faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .flat_map(|face| {
            part.mesh["face_adjacency"][face as usize]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|neighbor| {
                    neighbor["face"]
                        .as_str()?
                        .strip_prefix("face-")?
                        .parse::<u64>()
                        .ok()
                })
        })
        .collect();
    entries
        .iter()
        .filter(|(wall, _)| requested(wall) && wall.kind == strategy_targets::OUTSIDE_PROFILE)
        .flat_map(|(wall, geometry)| {
            feature_groups::regions(geometry)
                .iter()
                .flat_map(move |region| {
                    region["wall_bands"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(move |band| (wall, region, band))
                })
        })
        .filter(move |(_, _, band)| {
            band["floor_z"].as_f64() == Some(floor)
                && band["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .any(|face| neighbors.contains(&face))
        })
}

fn order_finish_preparation(entries: &mut [(Operation, Value)], part: &Part) {
    // Keep the stock dependencies discovered by recognition when restoring
    // saved automatic order, which may predate those dependencies.
    let first_recessed_finish = entries
        .iter()
        .filter(|(op, target)| {
            requested(op)
                && (op.kind == strategy_targets::OUTSIDE_PROFILE
                    && engine::contour::has_walls(target)
                    || strategy_targets::owns_flat_faces(op.kind) && target["top_face"] != true)
        })
        .filter_map(|(op, _)| op.order)
        .min();
    let preparation: HashMap<_, _> = entries
        .iter()
        .filter(|(op, _)| requested(op))
        .filter_map(|(op, target)| {
            let before = if target["prepares_recessed_finish"] == true {
                first_recessed_finish
            } else if op.kind == strategy_targets::SLOT {
                let floor = target["floor_z"].as_f64()?;
                adjoining_walls(entries, part, target, floor)
                    .filter_map(|(wall, _, _)| wall.order)
                    .min()
            } else {
                None
            }?;
            (before <= op.order?).then(|| (op.id.clone(), before))
        })
        .collect();
    if !preparation.is_empty() {
        entries.sort_by_cached_key(|(op, _)| {
            let before = preparation.get(&op.id).copied();
            (
                before.or(op.order),
                before.is_none(),
                op.order,
                op.id.clone(),
            )
        });
        for (index, (op, _)) in entries.iter_mut().enumerate() {
            op.order = Some(index as u32);
        }
    }
}

/// Below this diameter a floor patch is not worth a rest tool of its own.
const SMALLEST_REST_TOOL_MM: f64 = 2.0;

fn automatic_floor_rest(
    entries: &[(Operation, Value)],
    setup: &Value,
    part: &Part,
    tools: &job::Library<'_>,
    prefs: &JobPreferences,
    tolerance: f64,
) -> Vec<(Option<u32>, Value)> {
    let Some((rougher, _)) = entries.iter().find(|(operation, target)| {
        operation.enabled
            && operation.orientation.is_none()
            && strategy_targets::is_roughing(operation.kind)
            && target["roughing_region"].is_null()
            && target["refusal"].is_null()
    }) else {
        return Vec::new();
    };
    let Some(bulk_diameter) = tools.bulk_rougher_diameter(rougher) else {
        return Vec::new();
    };
    let allowance = rougher
        .overrides
        .get("radial_allowance_mm")
        .and_then(Value::as_f64)
        .unwrap_or_else(|| prefs.finish_allowance.values().0);
    let engagement = prefs
        .max_engagement_pct
        .unwrap_or(operation_settings::DEFAULT_ROUGHING_ENGAGEMENT_PCT)
        / 100.0;
    entries
        .iter()
        .filter(|(op, target)| {
            requested(op)
                && op.targets.is_none()
                && op.geometry.is_none()
                && op.orientation.is_none()
                && strategy_targets::owns_flat_faces(op.kind)
                && op.order > rougher.order
                && target["top_face"] != true
                && target["refusal"].is_null()
        })
        .filter_map(|(operation, target)| {
            let floor = target["flat_levels"][0]["z"].as_f64()?;
            let floor_faces = target["target_faces"]
                .as_array()
                .filter(|faces| !faces.is_empty());
            let picked_rougher = entries
                .iter()
                .filter(|(op, geometry)| {
                    op.enabled
                        && strategy_targets::is_roughing(op.kind)
                        && op.order < operation.order
                        && op.orientation.is_none()
                        && !geometry["roughing_region"].is_null()
                        && geometry["selected_floor_z"].as_f64() == Some(floor)
                        && geometry["roughing_bores"].is_null()
                        && floor_faces
                            .zip(geometry["target_faces"].as_array())
                            .is_some_and(|(floor, picked)| {
                                floor.iter().all(|face| picked.contains(face))
                            })
                })
                .max_by_key(|(op, _)| op.order)
                .map(|(op, _)| op);
            let mut tight_wall_stock = false;
            let mut wall_limit: Option<f64> = None;
            let mut wall_top: Option<f64> = None;
            let mut adjoining_wall = false;
            for (_, wall_target, band) in adjoining_walls(entries, part, target, floor) {
                adjoining_wall = true;
                wall_top = wall_top
                    .into_iter()
                    .chain(band["top_z"].as_f64())
                    .reduce(f64::max);
                if band["closed"] == true {
                    tight_wall_stock = true;
                }
                if band["closed"] == true || band["concave_corner_radius"].is_number() {
                    wall_limit = wall_limit
                        .into_iter()
                        .chain(wall_target["max_tool_diameter"].as_f64())
                        .reduce(f64::min);
                }
            }
            // Side clearing needs room for the cutter and its lateral bite.
            // Preserve that room along narrow floors even if a cutter can
            // physically enter at the nominal radial allowance.
            // Adaptive Roughing leaves a pocket its tool has too little
            // room in. Where the bulk tool will leave a patch of this floor
            // that a smaller tool can enter, the rest tool is preferably
            // sized to the narrowest such patch.
            let patch_limit = operation_targets::roughing::floor_patch_spans(target)
                .into_iter()
                .map(|span| spec::adaptive::largest_tool_for(span, allowance))
                .filter(|limit| *limit >= SMALLEST_REST_TOOL_MM && *limit < bulk_diameter)
                .reduce(f64::min);
            let diameter = job::flat_tool_limit(target)
                .map(|width| (width - 2.0 * allowance) / (1.0 + engagement))
                .into_iter()
                .chain(wall_limit)
                .reduce(f64::min)?;
            if diameter <= 0.0 {
                return None;
            }
            let mouths: Vec<_> = entries
                .iter()
                .filter(|(hole, geometry)| {
                    hole.enabled
                        && hole.order < operation.order
                        && strategy_targets::is_holes(hole.kind)
                        && geometry["bore_top_z"].as_f64() == Some(floor)
                })
                .filter_map(|(_, geometry)| {
                    Some((
                        geometry["centers"].as_array()?,
                        geometry["diameter"].as_f64()? / 2.0,
                    ))
                })
                .flat_map(|(centers, radius)| {
                    centers.iter().filter_map(move |center| {
                        Some((
                            chipwise_geom::Point2::new(center[0].as_f64()?, center[1].as_f64()?),
                            radius,
                        ))
                    })
                })
                .collect();
            let finish_diameter = tools.floor_finisher_diameter(operation, target);
            let preferred = if target["sharp_pocket"].is_object() {
                // At a right-angle corner, two stock allowances displace the
                // rougher centre diagonally from the reference finish sweep.
                // A larger radius gap keeps that sweep inside the cleared area.
                // Keep a gap for the planning reserve when the pick left no wall stock.
                let corner_stock = picked_rougher
                    .and_then(|op| op.overrides.get("radial_allowance_mm"))
                    .and_then(Value::as_f64)
                    .filter(|&picked| picked >= 0.0 && picked < allowance)
                    .map_or(allowance, |picked| (picked + tolerance).min(allowance));
                let radius_gap = corner_stock / (1.0 - std::f64::consts::FRAC_1_SQRT_2);
                finish_diameter.map(|finish| finish - 2.0 * radius_gap)
            } else {
                wall_limit.zip(finish_diameter).and_then(|(limit, finish)| {
                    if finish <= limit + 2.0 * allowance {
                        // A smaller floor finisher can run closer to the
                        // wall through a corner. Reserve that sweep as well
                        // as fitting the modeled wall radius.
                        Some(limit.min(finish) - 2.0 * allowance)
                    } else {
                        // Reserve a centre orbit of at least half the rest
                        // cutter radius when the floor tool closely follows
                        // the wall corner. A substantially wider floor tool
                        // already has margin across the prepared corner.
                        let orbit_limit = limit * (2.0 / 3.0);
                        (finish <= limit + (limit - orbit_limit)).then_some(orbit_limit)
                    }
                })
            };
            let rest = operation_targets::roughing::floor_rest(
                target,
                setup,
                diameter.min(bulk_diameter),
                &mouths,
                adjoining_wall && !tight_wall_stock,
            );
            // The same holds for a neck of a wider floor, which stands in
            // the floor tool's way if the rest tool leaves it.
            let neck_limit = rest.as_ref().and_then(|rest| {
                operation_targets::roughing::neck_tool_limit(
                    rest,
                    allowance,
                    finish_diameter.unwrap_or(bulk_diameter),
                    SMALLEST_REST_TOOL_MM,
                    diameter.min(bulk_diameter),
                )
            });
            // The patch and neck limits are preferences: with no tool that
            // small the rest cut still takes what the limit above allows.
            let preferred = preferred
                .into_iter()
                .chain(patch_limit)
                .chain(neck_limit)
                .reduce(f64::min)
                .filter(|size| *size > 0.0)
                .map(|size| size.min(diameter));
            let smaller_cutter = preferred.unwrap_or(diameter) < bulk_diameter;
            let may_clear_mouths =
                adjoining_wall && !mouths.is_empty() && rougher.overrides.contains_key("tool");
            if !smaller_cutter && !may_clear_mouths {
                return None;
            }
            let mut rest = rest?;
            let clears_mouths = adjoining_wall && rest["bore_mouths_included"] == true;
            // Cutter fit alone does not prepare a tight wall. Near an open
            // bore mouth, a local cut with the same cutter can also remove
            // the skin that bulk roughing deliberately reserved.
            if !smaller_cutter && !clears_mouths {
                return None;
            }
            rest["preferred_rest_tool_diameter"] = json!(preferred);
            rest["tight_wall_stock"] = json!(tight_wall_stock || clears_mouths);
            rest["wall_top_z"] = json!(wall_top);
            // A rest cut must be able to reach the smaller remnants left by
            // the preceding bulk and picked roughers at their allowances.
            for field in ["radial_allowance_mm", "bottom_allowance_mm"] {
                if let Some(allowance) = [Some(rougher), picked_rougher]
                    .into_iter()
                    .flatten()
                    .filter_map(|op| op.overrides.get(field)?.as_f64())
                    .min_by(f64::total_cmp)
                {
                    rest["preceding_roughing_allowance"][field] = json!(allowance);
                }
            }
            Some((operation.order, rest))
        })
        .collect()
}

fn operation_id(setup: &str, kind: &str, geometry: &Value) -> String {
    let mut features: Vec<_> = geometry["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    features.sort_unstable();
    let target = geometry
        .get("edge_ids")
        .or_else(|| geometry.get("identity_faces"))
        .or_else(|| geometry.get("faces"))
        .or_else(|| {
            if kind == strategy_targets::SPOT.as_str() {
                None
            } else {
                geometry.get("target_key")
            }
        });
    let fingerprint = if let Some(target) = target {
        json!([
            features,
            geometry["diameter"],
            geometry["spec"],
            target,
            geometry["boundaries"]
        ])
    } else {
        json!([features, geometry["diameter"], geometry["spec"]])
    };
    // A qualified wall and a stock profile can share an entire face set
    // and the same outer boundary. Bind a generated wall to its own level.
    let fingerprint = if kind == strategy_targets::OUTSIDE_PROFILE.as_str()
        && (geometry["wall_bands"].is_array() || geometry.get("refusal").is_some())
    {
        json!(["wall", geometry["floor_z"], fingerprint])
    } else {
        fingerprint
    };
    let hash = format!("{:x}", Sha256::digest(fingerprint.to_string()));
    format!("{setup}-{kind}-{}", &hash[..16])
}

fn bind_operation(geometry: &mut Value, operation: &Operation) {
    // Picks a method change set aside are lost, not absent: planning the
    // remainder could widen to every candidate (#117).
    if let Some(parked) = operation.unresolved_targets.as_ref() {
        let chains = !parked.chains.is_empty()
            || !parked.stock_chains.is_empty()
            || parked.face_contours.is_some()
            || parked.chain_source.is_some();
        if !parked.is_empty() {
            let what = if chains {
                "chain selection"
            } else {
                "selection"
            };
            *geometry = json!({"refusal": format!("This method cannot use the previous {what}. Replace or clear the operation targets.")});
        }
    }
    geometry["id"] = json!(operation.id);
    geometry["kind"] = json!(operation.kind);
    finish_selection::bind_scoped_surface_contact(operation.kind, geometry);
    geometry["name"] = json!(operation.name);
    geometry["enabled"] = json!(operation.enabled);
    if operation.geometry.is_some() || operation.targets.is_some() {
        geometry["user_authored"] = json!(true);
    }
}

fn user_geometry(kind: &str, source: &Value, roughing: Option<&Value>) -> Result<Value, String> {
    let object = source
        .as_object()
        .ok_or("user operation geometry must be an object")?;
    if let Some(refusal) = object.get("refusal").and_then(Value::as_str) {
        return Err(refusal.to_owned());
    }
    let template = spec::native_spec(kind)
        .and_then(|strategy| strategy.template)
        .ok_or("this operation kind cannot be authored directly")?;
    let mut geometry = if template.seed_from_roughing {
        roughing
            .filter(|target| target.get("refusal").is_none())
            .ok_or("no qualified setup surface is available")?
            .clone()
    } else {
        json!({})
    };
    for (key, value) in object {
        if !template.authored_fields.contains(&key.as_str()) {
            return Err(format!("unknown geometry field {key}"));
        }
        geometry[key] = value.clone();
    }
    if kind == strategy_targets::HOLES.as_str() && geometry["bore_top_z"].is_null() {
        geometry["bore_top_z"] = geometry["top_z"].clone();
    }
    Ok(geometry)
}

/// The setup's recognition templates with their surface triangles expressed
/// in an oriented operation's index frame, so face targets are judged as
/// the tool sees them there. Levels and contours recognized for the
/// physical setup are dropped: they belong to that frame. Flat floors are
/// recognized again in the index frame and follow the setup's templates,
/// whose positions keep their indices.
fn index_frame_templates(
    model: &chipwise_kinematics::MachineModel,
    part: &Part,
    document: &Value,
    operation: &Operation,
    templates: &[Value],
) -> Result<IndexTemplates, String> {
    let mount = engine::environment::setup_mount(document)?;
    let index = engine::indexed::resolve(model, &mount, operation, [0.; 6])
        .map_err(|error| error.to_string())?;
    let rows: [[f64; 3]; 3] = serde_json::from_value(document["rotation"].clone())
        .map_err(|error| format!("setup rotation: {error}"))?;
    let origin: [f64; 3] = serde_json::from_value(document["origin_model"].clone())
        .map_err(|error| format!("setup origin: {error}"))?;
    let to_chart = index.frame.inverse();
    let chart = |work: [f64; 3]| -> [f64; 3] {
        let part = std::array::from_fn(|axis| {
            origin[axis] + (0..3).map(|i| rows[i][axis] * work[i]).sum::<f64>()
        });
        to_chart
            .apply_point(chipwise_geom::PointIn::new(
                chipwise_geom::Point3::from_array(part),
            ))
            .into_inner()
            .to_array()
    };
    let stock: Bounds = serde_json::from_value(document["stock"].clone())
        .map_err(|error| format!("setup stock: {error}"))?;
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|corner| {
            chart(std::array::from_fn(|axis| {
                if corner >> axis & 1 == 0 {
                    stock.min[axis]
                } else {
                    stock.max[axis]
                }
            }))
        })
        .collect();
    let min: [f64; 3] = std::array::from_fn(|axis| {
        corners
            .iter()
            .map(|p| p[axis])
            .fold(f64::INFINITY, f64::min)
    });
    let max: [f64; 3] = std::array::from_fn(|axis| {
        corners
            .iter()
            .map(|p| p[axis])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    // The index frame as a setup document: rows take part points into the
    // chart, and the model point at its origin solves rows·o + t = 0.
    let matrix = to_chart.to_matrix().to_cols_array_2d();
    let index_rows: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| matrix[j][i]));
    let origin_model: [f64; 3] =
        std::array::from_fn(|j| -(0..3).map(|i| index_rows[i][j] * matrix[3][i]).sum::<f64>());
    let mut setup = document.clone();
    setup["rotation"] = json!(index_rows);
    setup["origin_model"] = json!(origin_model);
    setup["stock"] = json!({"min":min, "max":max});
    let mut sections = plan::indexed_sections(part, &setup, operation.kind)?;
    if operation.kind == spec::OpKind::Slot {
        let surface = operation_targets::SurfaceTargets::new(part, &setup);
        operation_targets::bound_slot_rims(&mut sections, &surface);
    }
    if matches!(
        operation.kind,
        spec::OpKind::OutsideProfile | spec::OpKind::Slot
    ) {
        // Slots and wall bands both carry coordinates, levels and sides
        // that can change or disappear when the cutting plane changes.
        return Ok(IndexTemplates {
            templates: sections,
            setup,
        });
    }
    // Holes down the index axis are found in its chart. The setup's own
    // hole templates are placed in the setup's frame and are left out, so a
    // pick of a hole the setup also drills selects it in the chart.
    let holes = plan::holes_along_axis(part, &setup)?;
    let edges = plan::indexed_edges(part, &setup)?;
    // A bevel and its projected wall both belong to the orientation that
    // qualified them. Never mix paths from the flat setup into this index.
    if operation.kind == spec::OpKind::EdgeChamfer {
        return Ok(IndexTemplates {
            templates: edges,
            setup,
        });
    }
    let templates = templates
        .iter()
        .filter(|template| template.get("centers").is_none() && template.get("hole").is_none())
        .map(|template| {
            let mut turned = template.clone();
            if let Some(positions) = template["positions"].as_array() {
                let values: Vec<f64> = positions.iter().filter_map(Value::as_f64).collect();
                let moved: Vec<f64> = values
                    .chunks_exact(3)
                    .flat_map(|p| chart([p[0], p[1], p[2]]))
                    .collect();
                turned["positions"] = json!(moved);
            }
            for key in ["flat_levels", "regions"] {
                if let Some(fields) = turned.as_object_mut() {
                    fields.shift_remove(key);
                }
            }
            turned
        })
        .chain(sections)
        .chain(holes)
        .chain(edges)
        .collect();
    Ok(IndexTemplates { templates, setup })
}

/// Recognition templates and the setup document of an operation's index frame.
struct IndexTemplates {
    templates: Vec<Value>,
    setup: Value,
}

/// Avoidance stretches for an outcome, in the setup frame, with the sentence
/// the readiness notes show for material a trim or lift left behind.
fn avoidance_json(
    entries: &[chipwise_camcore::pipeline::Avoidance],
    setup: &Value,
    to_setup: &dyn Fn([f64; 3]) -> [f64; 3],
) -> Value {
    use chipwise_camcore::{axis::ObstacleKind, pipeline::AvoidanceAction};
    Value::Array(
        entries
            .iter()
            .map(|entry| {
                let [x, y, z] = to_setup(entry.start.to_array()).map(plan::r);
                let obstacle = match entry.obstacle {
                    Some(ObstacleKind::Machine) => match entry.obstacle_name.as_str() {
                        "target" => "the part".to_owned(),
                        "in-process stock" => "the stock".to_owned(),
                        name => format!("the {name}"),
                    },
                    Some(ObstacleKind::Fixture) => fixtures::description(setup, &entry.obstacle_name),
                    Some(ObstacleKind::Stock) => "uncut stock".into(),
                    Some(ObstacleKind::Avoid) => "an avoid zone".into(),
                    Some(ObstacleKind::Part) => "the part".into(),
                    _ => "an obstacle".into(),
                };
                let subject = if entry.obstacle == Some(ObstacleKind::Machine) {
                    format!("the {}", entry.machine_body)
                } else {
                    use chipwise_cutter::ComponentKind;
                    match entry.component {
                        Some(ComponentKind::Holder) => "the tool holder",
                        Some(ComponentKind::Shank) => "the tool shank",
                        Some(ComponentKind::Neck) => "the tool neck",
                        Some(ComponentKind::SpindleNose) => "the spindle nose",
                        Some(ComponentKind::Cutter) => "the cutter",
                        None => "the tool",
                    }
                    .to_owned()
                };
                let what = if entry.obstacle.is_some() {
                    format!("{subject} would hit {obstacle}")
                } else {
                    "tool clearance could not be verified".to_owned()
                };
                let text = match entry.action {
                    AvoidanceAction::Trimmed => format!(
                        "{:.1} mm of cut left near setup X{x}, Y{y}, Z{z}: {what}.",
                        entry.length_mm
                    ),
                    AvoidanceAction::Lifted => format!(
                        "Tool lifted {:.2} mm over {:.1} mm of cut near setup X{x}, Y{y}, Z{z}, where {what}.",
                        entry.max_lift_mm, entry.length_mm
                    ),
                    _ => format!(
                        "Tool tilted up to {:.1}° near setup X{x}, Y{y}, Z{z}, where {what}.",
                        entry.max_tilt_rad.to_degrees()
                    ),
                };
                let mut value = json!(entry);
                value["at"] = json!({"frame":"setup", "xyz":[x, y, z]});
                value["text"] = json!(text);
                value
            })
            .collect(),
    )
}

/// Join each pair of a rotary setup's published toolpaths that need it
/// with the boundary [chipwise_ops_rotary::indexed::boundary] builds,
/// after the later path's leading events. Paths already left out are gone,
/// so each boundary joins the paths that run one after the other. Each
/// joined path is checked again under its own limits, and every finding
/// that names one of its spans moves to where that span now is.
fn connect_indexes(
    paths: &mut ValidatedPaths,
    outcomes: &mut [OperationOutcome],
    operations: &mut [Operation],
    machine: &chipwise_kinematics::MachineModel,
    mount: &chipwise_kinematics::Setup,
    bounds: chipwise_geom::Aabb3,
) -> Result<(), String> {
    for i in 1..paths.len() {
        let id = paths[i].op.0.clone();
        let boundary = chipwise_ops_rotary::indexed::boundary(
            &paths[i - 1],
            &paths[i],
            machine,
            mount,
            bounds,
        )
        .map_err(|error| error.to_string())?;
        let insertion = boundary
            .map(|span| paths.insert_boundary(i, span))
            .transpose()
            .map_err(|error| format!("{id}: {error}"))?;
        if let Some(insertion) = insertion
            && let Some(outcome) = outcomes.iter_mut().find(|outcome| outcome["id"] == id)
        {
            for contact in &mut outcome.retained_contacts {
                let Some(source) = &mut contact.source else {
                    continue;
                };
                let span = source.span;
                source.span = usize::try_from(span)
                    .ok()
                    .and_then(|span| insertion.published_span(span))
                    .and_then(|span| u32::try_from(span).ok())
                    .ok_or_else(|| {
                        format!(
                            "{id}: a finding names span {span}, which the toolpath does not have"
                        )
                    })?;
            }
        }
        // An operation can already start with its own reposition.
        if let Some(Span::Reposition { via, .. }) = paths[i]
            .spans
            .iter()
            .find(|span| !matches!(span, Span::Event(_)))
            && let Some(between) = engine::heights::between_orientations(via)
            && let Some(operation) = operations.iter_mut().find(|operation| operation.id == id)
            && operation.readouts[spec::heights::KEY]["used"].is_object()
        {
            operation.readouts[spec::heights::KEY]["used"]["between"] = between;
        }
    }
    Ok(())
}

/// Collisions the planner cut out of a path it kept, as the workbench's
/// errors: where in the setup, and how far through the path by feed time,
/// which the presentation turns into seconds on the toolpath's clock.
fn collision_errors(
    entries: &[chipwise_camcore::pipeline::Avoidance],
    omitted: &[OmittedCut],
    path: &chipwise_toolpath::Toolpath,
    setup: &Value,
    to_setup: &dyn Fn([f64; 3]) -> [f64; 3],
) -> Value {
    let published = avoidance_json(entries, setup, to_setup);
    let mut errors: Vec<Value> = entries
        .iter()
        .zip(published.as_array().into_iter().flatten())
        .map(|(entry, value)| {
            let mut error = json!({
                "code":"collision",
                "text":value["text"],
                "at":value["at"],
                "fraction":path_fraction(path, entry.start),
            });
            if entry.obstacle == Some(chipwise_camcore::axis::ObstacleKind::Fixture) {
                error["fixture"] = json!(entry.obstacle_name);
            }
            error
        })
        .collect();
    // Cut pieces the linker could not reach once the collisions were cut out.
    for cut in omitted {
        match cut.scope {
            Omission::Band { .. } => {
                if let Some(warning) = coverage_warning(std::slice::from_ref(cut)) {
                    errors.push(json!({"code":"no_entry", "text":warning}));
                }
            }
            Omission::Piece => {
                let mut error = json!({
                    "code":"left_out",
                    "text":format!("A {} was left out: {}", omissions::omitted_piece_name(cut), omission_reason(cut)),
                });
                if let Some(at) = cut.at() {
                    let [x, y, z] = to_setup(at.to_array()).map(plan::r);
                    error["at"] = json!({"frame":"setup", "xyz":[x, y, z]});
                    error["fraction"] = json!(path_fraction(path, at));
                }
                errors.push(error);
            }
        }
    }
    Value::Array(errors)
}

/// The refusal's own words for a cut left out.
fn omission_reason(cut: &OmittedCut) -> &str {
    cut.finding.detail.as_deref().unwrap_or_default()
}

/// A pencil or rest finish whose every piece was left out, as a skipped
/// outcome: it cuts nothing, so it warns with each piece where it stands
/// instead of blocking the job's other toolpaths.
fn skipped_left_out(error: &engine::NextPlanError, setup: &Value) -> Value {
    let pieces: Vec<_> = match error {
        engine::NextPlanError::Pipeline { source, .. } => {
            source.left_out.iter().map(OmittedCut::piece).collect()
        }
        _ => Vec::new(),
    };
    let to_setup = plan::setup_transform(setup).ok();
    let reach = match pieces.len() {
        1 => "its one piece".to_owned(),
        count => format!("any of its {count} pieces"),
    };
    json!({
        "status": "skipped",
        "reason": format!("No cuts: the tool cannot reach {reach}, so it is left uncut."),
        "diagnostic": error.diagnostic(setup),
        "cutOmissions": omissions::readout(&pieces),
        "wall_leftovers": named_left_out(
            &pieces,
            to_setup.as_ref().map(|to_setup| to_setup as &dyn Fn([f64; 3]) -> [f64; 3]),
        ),
    })
}

/// The pieces left out among `omitted`, by part-frame start and reason, as
/// named leftovers: the rest of the path is safe, so they inform without
/// blocking. A piece whose refusal had no place, or seen without the setup
/// frame `to_setup`, is named without one.
fn named_left_out(
    omitted: &[OmittedCut],
    to_setup: Option<&dyn Fn([f64; 3]) -> [f64; 3]>,
) -> Vec<Value> {
    omitted
        .iter()
        .filter(|cut| cut.scope == Omission::Piece)
        .enumerate()
        .map(|(index, cut)| {
            let name = format!(
                "Left-out {} {}",
                omissions::omitted_piece_name(cut),
                index + 1
            );
            let mut leftover = json!({"code":"left_out", "name":name});
            let place = cut
                .at()
                .zip(to_setup)
                .map_or_else(String::new, |(at, to_setup)| {
                    let xyz = to_setup(at.to_array()).map(plan::r);
                    leftover["xyz"] = json!(xyz);
                    let [x, y, z] = xyz;
                    format!(" at setup X{x:.3}, Y{y:.3}, Z{z:.3} mm")
                });
            let reason = omission_reason(cut);
            leftover["text"] = json!(format!("{name}{place} was left uncut: {reason}"));
            leftover
        })
        .collect()
}

/// The share of a path's feed time spent before the point nearest `at`.
/// Rapids count at a nominal 5 m/min; only the order of stops matters here.
fn path_fraction(path: &chipwise_toolpath::Toolpath, at: chipwise_geom::Point3) -> f64 {
    use chipwise_toolpath::{Feed, Span};
    let seconds = |length: f64, feed: Feed| {
        let speed = match feed {
            Feed::PerMinute(speed) if speed > 0.0 => speed,
            _ => 5000.0,
        };
        60.0 * length / speed
    };
    let mut elapsed = 0.0;
    let mut nearest = (f64::INFINITY, 0.0);
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for motion in moves {
            let length = motion.curve.length();
            let duration = seconds(length, motion.feed);
            for k in 0..=8 {
                let f = f64::from(k) / 8.0;
                let distance = motion.curve.point_at(length * f).distance(at);
                if distance < nearest.0 {
                    nearest = (distance, elapsed + duration * f);
                }
            }
            elapsed += duration;
        }
    }
    if elapsed > 0.0 {
        (nearest.1 / elapsed).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod avoidance_tests {
    use chipwise_camcore::{
        axis::ObstacleKind,
        pipeline::{Avoidance, AvoidanceAction},
    };
    use chipwise_geom::Point3;
    use serde_json::{Value, json};

    use super::{OperationOutcome, avoidance_json};
    use crate::problems::tests::{band, left_out, no_entry};

    fn entry(action: AvoidanceAction, obstacle: Option<ObstacleKind>) -> Avoidance {
        serde_json::from_value(json!({
            "pass": 3, "action": action, "obstacle": obstacle, "obstacle_name": "clamp",
            "machine_body": if obstacle == Some(ObstacleKind::Machine) { "Spindle housing" } else { "" },
            "start": Point3::new(1.0, 2.0, 3.0), "end": Point3::new(4.0, 2.0, 3.0),
            "samples": 4, "length_mm": 3.0, "max_lift_mm": 0.25, "max_tilt_rad": 0.1,
        }))
        .unwrap()
    }

    #[test]
    fn unresolved_chords_do_not_claim_a_part_collision() {
        let rows = avoidance_json(
            &[entry(AvoidanceAction::Trimmed, None)],
            &Value::Null,
            &|xyz| xyz,
        );
        assert!(
            rows[0]["text"]
                .as_str()
                .unwrap()
                .contains("clearance could not be verified")
        );
    }

    #[test]
    fn avoidance_names_follow_the_setup_and_preserve_obstacle_identity() {
        let mut clamp = entry(AvoidanceAction::Lifted, Some(ObstacleKind::Fixture));
        clamp.obstacle_name = "fixture-1".into();
        let mut machine = entry(AvoidanceAction::Trimmed, Some(ObstacleKind::Machine));
        machine.obstacle_name = clamp.obstacle_name.clone();
        let entries = [clamp, machine];
        for label in ["V block", "Backing plate"] {
            let setup = json!({"fixtures":[{"id":"fixture-1","label":label}]});
            let rows = avoidance_json(&entries, &setup, &|xyz| xyz);
            assert_eq!(rows[0]["obstacle_name"], "fixture-1");
            assert!(rows[0]["text"].as_str().unwrap().contains(label));
            assert!(!rows[1]["text"].as_str().unwrap().contains(label));
        }
        let unknown = avoidance_json(&entries, &Value::Null, &|xyz| xyz);
        assert!(
            unknown[0]["text"]
                .as_str()
                .unwrap()
                .ends_with("hit fixture-1.")
        );
    }

    #[test]
    fn trims_and_lifts_are_reported_as_material_left_in_the_setup_frame() {
        let shift = |[x, y, z]: [f64; 3]| [x + 10.0, y, z - 26.0];
        let entries = [
            entry(AvoidanceAction::Trimmed, Some(ObstacleKind::Fixture)),
            entry(AvoidanceAction::Lifted, Some(ObstacleKind::Machine)),
            entry(AvoidanceAction::Tilted, Some(ObstacleKind::Part)),
        ];
        let published = avoidance_json(&entries, &Value::Null, &shift);
        assert_eq!(
            published[0]["at"],
            json!({"frame":"setup","xyz":[11.0, 2.0, -23.0]})
        );
        assert_eq!(
            published[0]["text"],
            "3.0 mm of cut left near setup X11, Y2, Z-23: the tool would hit fixture clamp."
        );
        assert!(
            published[1]["text"]
                .as_str()
                .unwrap()
                .contains("where the Spindle housing would hit the clamp")
        );
        let outcome: OperationOutcome = serde_json::from_value(json!({
            "id":"op", "setup":"top", "status":"planned", "avoidance": published,
        }))
        .unwrap();
        // Tilting cuts everything; only trims and lifts leave material.
        let left: Vec<&Value> = outcome.avoidance_leftovers().collect();
        assert_eq!(left.len(), 2);
    }

    #[test]
    fn kept_collisions_become_errors_placed_by_feed_time() {
        use chipwise_geom::{Curve3, Unit3};
        use chipwise_toolpath::{Feed, MachineEvent, Move, MoveKind, OpId, Span, ToolId, Toolpath};
        let line = |from: Point3, to: Point3, feed: f64| Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(feed),
            tag: Default::default(),
        };
        // The second line takes three times as long as the first. A comment
        // worded as a left-out note is no error.
        let path = Toolpath {
            op: OpId("op".into()),
            tool: ToolId("t".into()),
            spans: vec![
                Span::Event(MachineEvent::Comment(
                    "Cut left out at 5 0 0: No admissible entry reaches this piece.".into(),
                )),
                Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves: vec![
                        line(
                            Point3::new(0.0, 0.0, 0.0),
                            Point3::new(10.0, 0.0, 0.0),
                            600.0,
                        ),
                        line(
                            Point3::new(10.0, 0.0, 0.0),
                            Point3::new(20.0, 0.0, 0.0),
                            200.0,
                        ),
                    ],
                },
            ],
            tolerance: Default::default(),
        };
        let mut trimmed = entry(AvoidanceAction::Trimmed, Some(ObstacleKind::Machine));
        trimmed.start = Point3::new(10.0, 0.0, 0.0);
        let why = "No admissible entry reaches this piece.";
        let at = Some([20.0, 0.0, 0.0]);
        let omitted = [
            band(no_entry(at, None, None, why), 2, 10),
            no_entry(at, None, None, why),
            no_entry(None, None, None, why),
        ];
        let fixture = entry(AvoidanceAction::Trimmed, Some(ObstacleKind::Fixture));
        let setup = json!({"fixtures":[{"id":"clamp","label":"Side clamp"}]});
        let kept = super::collision_errors(&[fixture], &[], &path, &setup, &|xyz| xyz);
        assert_eq!(kept[0]["fixture"], "clamp");
        assert!(kept[0]["text"].as_str().unwrap().contains("Side clamp"));
        let errors = super::collision_errors(&[trimmed], &omitted, &path, &setup, &|xyz| xyz);
        assert!(errors[0].get("fixture").is_none());
        assert_eq!(errors[0]["code"], "collision");
        assert!(
            (errors[0]["fraction"].as_f64().unwrap() - 0.25).abs() < 1e-9,
            "{errors}"
        );
        assert_eq!(
            errors[0]["at"],
            json!({"frame":"setup","xyz":[10.0, 0.0, 0.0]})
        );
        assert_eq!(errors[1]["code"], "no_entry");
        assert_eq!(
            errors[1]["text"],
            "Skipped 2 of 10 cut sections because no clear entry was found."
        );
        let outcome: OperationOutcome = serde_json::from_value(json!({
            "id":"op", "setup":"top", "status":"planned", "errors": errors,
        }))
        .unwrap();
        assert_eq!(errors[2]["code"], "left_out");
        assert_eq!(
            errors[2]["text"],
            "A cut was left out: No admissible entry reaches this piece."
        );
        assert_eq!(
            errors[2]["at"],
            json!({"frame":"setup","xyz":[20.0, 0.0, 0.0]})
        );
        assert!((errors[2]["fraction"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        // A refusal with no place has neither a place nor a time.
        assert_eq!(errors[3]["code"], "left_out");
        assert!(errors[3].get("at").is_none(), "{}", errors[3]);
        assert!(errors[3].get("fraction").is_none(), "{}", errors[3]);
        assert_eq!(errors.as_array().unwrap().len(), 4, "{errors}");
        assert_eq!(outcome.collision_errors().count(), 4);
    }

    /// A finish linked in bands warns once, counting every band, and says
    /// what blocks the cuts from the refusal's finding, never its words.
    #[test]
    fn partial_coverage_warns_once_with_what_blocks_the_cuts() {
        use chipwise_camcore::pipeline::{EntryBlock, LinkRefusal, PlanErrorKind};
        let at = Some([1.0, 2.0, 3.0]);
        let entry = "No admissible entry, lead-in or link reaches this piece.";
        let stock = no_entry(at, None, Some(2.0), entry);
        let holder = |height| no_entry(at, Some(EntryBlock::Holder), height, entry);
        let warning = |bands: &[_]| super::coverage_warning(bands).unwrap();
        assert_eq!(
            warning(&[band(stock.clone(), 6, 8), band(holder(None), 1, 2)]),
            "Skipped 7 of 10 cut sections (6 because no clear entry was found, 1 because shank or holder clearance at entry was not verified)."
        );
        let holder_advice = "Skipped 2 of 10 cut sections because shank or holder clearance at entry was not verified.";
        assert_eq!(warning(&[band(holder(None), 2, 10)]), holder_advice);
        assert_eq!(warning(&[band(holder(Some(2.0)), 2, 10)]), holder_advice);
        let mut reworded = holder(Some(2.0));
        reworded.finding.detail = Some("Incoming stock stands 9 mm above the tip.".into());
        assert_eq!(warning(&[band(reworded, 2, 10)]), holder_advice);
        // Neither a stock height nor a message proves the stock was excessive.
        for cut in [
            stock.clone(),
            no_entry(
                None,
                None,
                None,
                "Incoming stock stands near an avoid zone.",
            ),
        ] {
            assert_eq!(
                warning(&[band(cut, 1, 4)]),
                "Skipped 1 of 4 cut sections because no clear entry was found."
            );
        }
        let refused = |refusal| {
            let cut = left_out(
                at,
                PlanErrorKind::CollisionUnresolved,
                Some(refusal),
                "Blocked.",
            );
            warning(&[band(cut, 1, 4)])
        };
        assert!(refused(LinkRefusal::AvoidZone).contains("protected zone"));
        assert!(refused(LinkRefusal::FinalRetract).contains("no clear final retract"));
        let withdrawal = no_entry(
            at,
            Some(EntryBlock::Withdrawal { clearance_mm: 0.2 }),
            None,
            entry,
        );
        assert!(warning(&[band(withdrawal, 1, 4)]).contains("withdrawal from the previous cut"));
        // Pieces alone make no coverage warning.
        assert!(super::coverage_warning(&[stock]).is_none());
        assert!(super::coverage_warning(&[]).is_none());
    }

    /// A pencil or rest finish that keeps no collision names the pieces it
    /// left out as leftovers, which inform without blocking the post.
    #[test]
    fn pieces_left_out_of_a_clear_path_become_named_leftovers() {
        let why = "No admissible entry, lead-in or link reaches this piece.";
        let omitted = [
            band(no_entry(Some([9.0; 3]), None, None, why), 3, 9),
            no_entry(Some([41.5, -17.25, 25.0]), None, None, why),
            no_entry(None, None, None, why),
        ];
        let lower = |[x, y, z]: [f64; 3]| [x, y, z - 26.0];
        let leftovers = super::named_left_out(&omitted, Some(&lower));
        assert_eq!(leftovers.len(), 2, "{leftovers:?}");
        assert_eq!(leftovers[0]["code"], "left_out");
        assert_eq!(leftovers[0]["name"], "Left-out cut 1");
        assert_eq!(leftovers[0]["xyz"], json!([41.5, -17.25, -1.0]));
        assert_eq!(
            leftovers[0]["text"],
            "Left-out cut 1 at setup X41.500, Y-17.250, Z-1.000 mm was left uncut: \
             No admissible entry, lead-in or link reaches this piece."
        );
        assert_eq!(leftovers[1]["name"], "Left-out cut 2");
        assert!(leftovers[1].get("xyz").is_none(), "{}", leftovers[1]);
        assert_eq!(
            leftovers[1]["text"],
            format!("Left-out cut 2 was left uncut: {why}")
        );
        let outcome: OperationOutcome = serde_json::from_value(json!({
            "id":"op", "setup":"top", "status":"planned", "wall_leftovers": leftovers,
        }))
        .unwrap();
        assert_eq!(outcome.collision_errors().count(), 0);
        assert_eq!(outcome.wall_leftovers().count(), 2);
        assert!(outcome.declares_cuts_left_out());
    }

    /// A pencil or rest finish that left out every piece is skipped, not
    /// refused, and names each piece where it stands.
    #[test]
    fn a_finish_that_left_out_every_piece_is_skipped_with_each_named() {
        use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage};
        use chipwise_toolpath::OpId;
        let op = OpId("op".into());
        let piece = |at: Point3| {
            PlanError::new(
                &op,
                Stage::Linking,
                Some(at),
                PlanErrorKind::NoAdmissibleEntry,
                "No admissible entry, lead-in or link reaches this piece.",
            )
        };
        let pipeline = |source: PlanError| crate::engine::NextPlanError::Pipeline {
            linear_lead_proven: false,
            source: Box::new(source),
            stage: "Linking".into(),
            message: "No admissible entry".into(),
        };
        // An ordinary refusal is still refused.
        let mut first = piece(Point3::new(41.5, -17.25, 25.0));
        assert!(!pipeline(first.clone()).left_out_every_piece());

        first.left_out = vec![first.clone(), piece(Point3::new(1.0, 2.0, 3.0))].into();
        let error = pipeline(first);
        assert!(error.left_out_every_piece());
        let setup = json!({
            "origin_model":[0.0, 0.0, 26.0],
            "rotation":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],
        });
        let mut outcome = super::skipped_left_out(&error, &setup);
        assert_eq!(outcome["status"], "skipped", "{outcome}");
        assert_eq!(
            outcome["reason"],
            "No cuts: the tool cannot reach any of its 2 pieces, so it is left uncut."
        );
        let leftovers = outcome["wall_leftovers"].as_array().unwrap();
        assert_eq!(leftovers.len(), 2, "{outcome}");
        assert_eq!(leftovers[0]["code"], "left_out");
        assert_eq!(
            leftovers[0]["text"],
            "Left-out cut 1 at setup X41.500, Y-17.250, Z-1.000 mm was left uncut: \
             No admissible entry, lead-in or link reaches this piece."
        );
        assert_eq!(leftovers[1]["name"], "Left-out cut 2");
        outcome["id"] = json!("op");
        outcome["setup"] = json!("top");
        let outcome: OperationOutcome = serde_json::from_value(outcome).unwrap();
        assert_eq!(outcome.collision_errors().count(), 0);
        assert_eq!(outcome.wall_leftovers().count(), 2);
    }
}

#[cfg(test)]
mod suggest_setups_tests {
    use super::*;

    #[test]
    fn switched_off_suggestions_keep_their_cause_and_location() {
        use chipwise_finding::{At, Class, Code, Finding, Frame, Severity};
        let witness = At {
            frame: Frame::Part,
            xyz: [1., -2., 3.],
        };
        let mut source = Finding::new(Code::new("plan.index"), Class::Unreachable, Severity::Error);
        source.at = Some(witness);
        let outcome = |status: &str| json!({"status":status,"id":"cut","setup":"back","reason":"same wording"});
        let mut refused = outcome("refused");
        let finding = finish_planning(&mut refused, Some(source), true).unwrap();
        assert_eq!(refused["status"], "disabled");
        assert_eq!(finding.at, Some(witness));
        assert_eq!(finding.code.as_str(), "plan.index");
        assert_eq!(finding.setup.as_deref(), Some("back"));
        assert_eq!(finding.op.as_deref(), Some("cut"));
        assert_eq!(finding.severity, Severity::Warning);
        let mut unsupported = outcome("unavailable");
        let other = finish_planning(&mut unsupported, None, true).unwrap();
        assert_eq!(other.code.as_str(), "plan.no_strategy");
        assert_ne!(finding.id(), other.id());
        assert_eq!(refused, unsupported);
        assert!(finish_planning(&mut outcome("disabled"), None, false).is_none());
        assert!(finish_planning(&mut outcome("skipped"), None, false).is_none());
    }

    /// An outcome keeps each contact once, under its setup and operation,
    /// and nothing of it anywhere else. The same contact in another setup
    /// is another finding at the same part-frame witness, and the record
    /// survives the plan's own bytes.
    #[test]
    fn an_outcome_keeps_each_contact_once_at_its_own_station() {
        use chipwise_camcore::pipeline::{PathCollision, PlanError, PlanErrorKind, Stage};
        use chipwise_finding::{Body, Frame, ToolPart};
        use chipwise_geom::Point3;
        use chipwise_stockview::Component;
        let at = Point3::new(1.5, -2.25, 3.125);
        let holder = |span, item, fraction, text: &str| {
            PathCollision::new(
                span,
                item,
                fraction,
                at,
                text,
                PathCollision::stock_contact(Component::Holder),
            )
        };
        let keep = |setup: &str, hits: &[PathCollision]| {
            let mut outcome: OperationOutcome = serde_json::from_value(json!({
                "id":"cut", "setup":setup, "name":"Pocket", "status":"planned",
            }))
            .unwrap();
            retain_contacts(
                &mut outcome.retained_contacts,
                hits.iter().map(|hit| hit.finding()),
                setup,
                "cut",
            );
            outcome
        };
        // Out and back through one point, the second worded two ways, and
        // a refusal's own cause at the first station.
        let refusal = PlanError::new(
            &chipwise_toolpath::OpId("cut".into()),
            Stage::Clearance,
            Some(at),
            PlanErrorKind::CollisionUnresolved,
            "Cutting clearance could not be certified.",
        );
        let hits = [
            holder(2, 0, 0.25, "Holder collides with remaining stock."),
            holder(2, 1, 0.75, "Holder collides with remaining stock."),
            holder(2, 1, 0.75, "The holder meets the stock."),
            PathCollision::refused(2, 0, 0.25, at, &refusal),
        ];
        let top = keep("top", &hits);
        assert_eq!(
            top.clearance_summary(),
            "2 collisions, 1 unverified clearance check"
        );
        let unresolved = keep("top", &hits[3..]);
        assert_eq!(
            unresolved.clearance_summary(),
            "1 unverified clearance check"
        );
        assert!(unresolved.holds_collision());
        assert_eq!(keep("top", &hits[..2]).clearance_summary(), "2 collisions");
        let contacts = top.retained_contacts();
        assert_eq!(contacts.len(), 3, "{contacts:?}");
        assert!(top.holds_collision());
        assert!(top.get("errors").is_none());
        let ids: HashSet<_> = contacts.iter().map(chipwise_finding::Finding::id).collect();
        assert_eq!(ids.len(), 3);
        for contact in contacts {
            assert_eq!(contact.setup.as_deref(), Some("top"));
            assert_eq!(contact.op.as_deref(), Some("cut"));
            let witness = contact.at.unwrap();
            assert_eq!((witness.frame, witness.xyz), (Frame::Part, at.to_array()));
            assert_eq!(contact.source.unwrap().span, 2);
            assert!(contact.blocks_post());
        }
        assert_eq!(contacts[0].tool_part, Some(ToolPart::Holder));
        assert_eq!(contacts[0].body, Some(Body::Stock));
        assert_eq!(contacts[2].code.as_str(), "plan.clearance");
        assert_eq!(contacts[2].class, chipwise_finding::Class::Inconclusive);

        // The same contacts in another setup: the same part-frame witness
        // and station, and an identity of their own.
        let bottom = keep("bottom", &hits);
        for (above, below) in contacts.iter().zip(bottom.retained_contacts()) {
            assert_ne!(above.id(), below.id());
            assert_eq!(above.at, below.at);
            assert_eq!(above.source, below.source);
            assert_eq!(above.move_fraction, below.move_fraction);
        }

        // The plan's bytes carry the typed record and read it back whole.
        let bytes = serde_json::to_vec(&top).unwrap();
        let read: OperationOutcome = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(read, top);
        assert_eq!(read.retained_contacts(), contacts);
    }

    /// The flip coupon has a pocket on each side, so it calls for a top
    /// and a bottom setup for their suggested operations (#190).
    #[test]
    fn a_part_calls_for_the_setups_its_features_need() {
        let flip = analyse_step(include_bytes!("../../../cam/fixtures/coupons/flip.step")).unwrap();
        let registry = engine::NextRegistry::default();
        let mut planner = Planner::default();
        let setups = planner
            .suggest_setups(&flip, &Job::default(), &registry)
            .unwrap();
        let ids: Vec<_> = setups.iter().map(|setup| setup.id.as_str()).collect();
        assert_eq!(ids, ["top", "bottom"]);
        assert_eq!(setups[1].axes.face(), Some("bottom"));
        let given = planner
            .outline(
                &flip,
                Job {
                    setups,
                    ..Job::default()
                },
                &registry,
            )
            .unwrap();
        for side in ["top", "bottom"] {
            assert!(
                given
                    .job
                    .operations
                    .iter()
                    .any(|op| { op.setup == side && op.kind == OpKind::Roughing })
            );
        }
        let hole = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let setups = planner
            .suggest_setups(&hole, &Job::default(), &registry)
            .unwrap();
        assert_eq!(setups.len(), 1);
        // A job with no setups of its own plans nothing.
        let empty = planner.outline(&hole, Job::default(), &registry).unwrap();
        assert!(empty.job.setups.is_empty() && empty.job.operations.is_empty());
    }
}

#[cfg(test)]
mod step_reading_tests {
    use specify_core::{api, part};

    /// A 0.25 mm corner blend of SLM_V2_Z_joint (a Fusion export): a B-spline
    /// face with a collapsed side, bounded by one loop. The kernel misread the
    /// loop's direction and refused the face's area as negative, so the whole
    /// file would not load. Its area is now positive and agrees with its mesh.
    #[test]
    fn a_collapsed_corner_blend_has_its_area() {
        const FACE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/blend-corner-face.step");
        let loaded = part::load_bytes("blend-corner-face.step", FACE.to_vec()).unwrap();
        let area = loaded.part.face_moments(0).expect("face moments").area;
        let mesh = api::mesh(&loaded);
        let p = |i: &serde_json::Value| {
            let i = 3 * i.as_u64().unwrap() as usize;
            [0, 1, 2].map(|k| mesh["positions"][i + k].as_f64().unwrap())
        };
        let triangles = mesh["indices"].as_array().unwrap();
        let meshed: f64 = triangles
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [p(&t[0]), p(&t[1]), p(&t[2])];
                let (u, v) = (
                    [0, 1, 2].map(|k| b[k] - a[k]),
                    [0, 1, 2].map(|k| c[k] - a[k]),
                );
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
            })
            .sum();
        assert!(
            (area - meshed).abs() < 0.02 * meshed,
            "{area} vs mesh {meshed}"
        );
    }
}
