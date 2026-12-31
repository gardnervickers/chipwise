//! Strategy registration and dispatch for canonical part-frame toolpaths.

#![forbid(unsafe_code)]

use crate::spec::OpKind;
use std::{
    cell::OnceCell,
    collections::BTreeMap,
    fmt,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use chipwise_camcore::{
    link::LinkOptions,
    pipeline::{AvoidanceAction, CollisionResponse, OpInput, PlanErrorKind, Stage},
};
use chipwise_feeds::MachineProfile;
use chipwise_ops_rotary::indexed::Index;
use chipwise_stockview::StockView;
use chipwise_toolpath::Toolpath;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Bounds, Job, Operation, Part, Planned, Setup, Stock, chain, operation_settings::PlanarPattern,
};

mod adaptive_gap;
pub(crate) mod chamfer;
pub(crate) mod contour;
pub mod environment;
mod facing;
mod finish_excess;
mod frame;
pub(crate) mod heights;
pub(crate) mod stock_reads;
pub use finish_excess::WARNING_READOUT as FINISH_STOCK_WARNING;
pub use frame::OperationFrame;
mod holes;
pub mod leads;
mod modeled_wall;
pub(crate) use holes::{breakthroughs, drilling_depth, hole_notes};
mod groove;
pub(crate) mod indexed;
mod intent;
mod next_floor;
mod next_slot;
mod next_surface;
mod next_swarf;

pub(crate) mod operation_cache;
pub(crate) mod resolved_setup;
pub(crate) mod setting_reads;
pub use setting_reads::{PlanOperation, SettingMap};

pub mod ramp_feed;
pub(crate) mod refusal;
mod rest;
pub mod roughing_picks;
// The declarations share access to the engine's private planner adapters.
mod rotary_finish;
pub use rotary_finish::{ESTIMATE_ONLY as ROTARY_ESTIMATE_ONLY, ROTARY_ESTIMATE};
mod rotary_rough;
pub mod spec;
mod spindle;
pub(crate) mod stock;
mod trace;
pub(crate) mod wrapped_pocket;
mod wrapped_trace;

pub use adaptive_gap::{AdaptiveGap, AdaptiveGapReason, GapPlace, places};
use spec::Chain;

pub(crate) use adaptive_gap::stock_left_warning;

use environment::{ProgramGeometry, assembly_for_machine, import_library, setup_mount};
use stock::{JobStock, Sweep};

fn planar_pattern(
    operation: PlanOperation<'_>,
    allow_offsets: bool,
    default: PlanarPattern,
) -> Result<PlanarPattern, NextPlanError> {
    use spec::params::{LINKING, PATTERN};

    let authored = PlanarPattern::resolve(
        PATTERN.get(operation.overrides()),
        LINKING.get(operation.overrides()),
        allow_offsets,
    )
    .map_err(|message| input_error(operation, message))?;
    if let Some(pattern) = authored {
        return Ok(pattern);
    }
    PlanarPattern::resolve(
        PATTERN
            .get_resolved(&operation.params())
            .or_else(|| PATTERN.get(operation.calculated())),
        None,
        allow_offsets,
    )
    .map(|pattern| pattern.unwrap_or(default))
    .map_err(|message| input_error(operation, message))
}

/// Heights set on an operation, in its chart. Unset ones are the planner's.
#[derive(Clone, Copy, Debug, Default)]
pub struct AuthoredHeights {
    /// Initial approach and full withdrawals reach at least this level.
    pub clearance: Option<f64>,
    /// Transfers between passes run at or above this.
    pub retract: Option<f64>,
    /// No rapid descends below this.
    pub feed: Option<f64>,
    /// How transfers between passes are chosen. Unset, each one takes
    /// whichever proven way is quickest.
    pub retraction: Option<spec::heights::Retraction>,
}

/// Resolved job inputs for one operation's canonical toolpath.
pub struct NextPlanInput<'a> {
    resolution: intent::Resolution<'a>,
    /// Shared job settings, read through [Self::job]. Planning must use the
    /// resolved operation and setup below for local inputs, and the chain
    /// for incoming stock.
    job: &'a Job,
    /// The operation, whose settings are read through a record of the
    /// keys read.
    pub operation: PlanOperation<'a>,
    /// Resolved operation targets and setup-local feature geometry.
    pub geometry: &'a Value,
    pub setup: &'a Setup,
    /// Resolved setup geometry, including the part-to-work mounting and fixtures.
    pub resolved_setup: &'a Value,
    /// Operation-local stock bounds and rotation. Fixtures use resolved_setup.
    pub operation_setup: &'a Value,
    /// Planning chart and fixed tool axis, resolved once for this operation.
    /// A failure carries the message the strategy reports in its own terms.
    pub frame: Result<OperationFrame, String>,
    pub part: &'a Part,
    chain_geometry: &'a ChainGeometry,
    pub stock: &'a Stock,
    /// Stock bounds in the part frame before any operation executes.
    pub stock_bounds: Bounds,
    /// Effective catalog rows after applying job-level restrictions.
    pub tools: &'a [Value],
    /// The resolved tool, if selected during cutting resolution.
    pub tool: Option<&'a Value>,
    /// The feeds-and-speeds profile with applicable job overrides.
    pub machine: &'a MachineProfile,
    /// The catalog machine, including its travel and rotary configuration.
    pub machine_definition: &'a chipwise_tools::Machine,
    chain: &'a OperationChain<'a>,
    /// Backend selected by the planning caller.
    pub contact_backend: chipwise_contact::ContactBackend,
}

/// The job settings a planner reads: its tolerance, preferences, material
/// and machine. They are keyed with every plan. The job's operations,
/// which hold this operation's settings, are reached only through
/// [Self::raw], which keys the plan by every setting.
#[derive(Clone, Copy)]
pub struct JobSettings<'a> {
    job: &'a Job,
    operation: PlanOperation<'a>,
}

impl Job {
    /// Explicit path modes make the post use exact travel between cuts.
    /// Otherwise the controller's blend setting governs these corners.
    fn exact_link_corners(&self) -> bool {
        self.post_options.path_mode != chipwise_post::PathMode::Off
    }
}

impl<'a> JobSettings<'a> {
    pub fn finish_tolerance_mm(self) -> f64 {
        self.job.finish_tolerance_mm
    }

    pub fn prefs(self) -> &'a crate::JobPreferences {
        &self.job.prefs
    }

    pub fn material(self) -> &'a str {
        &self.job.material
    }

    pub fn rigid_tapping(self) -> bool {
        self.job.rigid_tapping()
    }

    /// The job's machine model.
    pub fn machine_model(self) -> Result<chipwise_kinematics::MachineModel, String> {
        crate::catalogs::job_machine_model(self.job)
    }

    /// Whether the post explicitly requests exact corners on transfers.
    pub fn exact_link_corners(self) -> bool {
        self.job.exact_link_corners()
    }

    /// The whole job. The plan is then keyed by every setting of its
    /// operation; a planner must still ignore the other operations.
    pub fn raw(self) -> &'a Job {
        self.operation.raw();
        self.job
    }
}

impl<'a> NextPlanInput<'a> {
    pub fn job(&self) -> JobSettings<'a> {
        JobSettings {
            job: self.job,
            operation: self.operation,
        }
    }

    /// Strategies ask for a tool only once they have work to cut.
    pub fn require_tool(&self, advice: &str) -> Result<&'a Value, NextPlanError> {
        self.tool.ok_or_else(|| {
            if let Some(note) = self.operation.calculated()["notes"][0].as_str() {
                return input_error(self.operation, note);
            }
            NextPlanError::NoTool {
                operation: self.operation.id().to_owned(),
                message: advice.into(),
            }
        })
    }

    /// A malformed catalog row is a different failure from an absent choice.
    pub fn require_tool_id(&self, advice: &str) -> Result<&'a str, NextPlanError> {
        self.require_tool(advice)?["id"]
            .as_str()
            .ok_or_else(|| input_error(self.operation, "Selected tool has no ID"))
    }

    /// Validated, immutable part mesh shared with the planning chain.
    pub fn part_mesh(&self) -> Result<&chipwise_geom::TriMesh, String> {
        self.chain_geometry.mesh(self.part)
    }

    /// Geometry and tolerances of this job's actual planning scene. Some
    /// jobs require a surface-aware mesh in addition to the import mesh.
    pub(super) fn planning_geometry(&self) -> Result<&ProgramGeometry, String> {
        self.chain_geometry
            .environment(self.part, self.job, self.chain.inputs.library)
            .map(|(geometry, _)| geometry)
    }

    /// Cooperative cancellation for resolution work done before generation.
    pub fn cancellation(&self) -> &chipwise_camcore::pipeline::CancellationToken {
        self.chain.inputs.cancellation
    }

    /// Whether earlier operations in the chain have already removed stock.
    pub fn has_prior_cuts(&self) -> bool {
        self.chain.stock.is_some()
    }

    /// The recorded incoming stock's largest cell pitch, if it is sampled.
    pub fn stock_sampling_pitch(&self) -> Option<f64> {
        self.chain.stock.and_then(StockView::sampling_pitch)
    }

    /// The heights authored on this operation, as levels along its own
    /// axis, for a planner that links its own motion.
    pub fn authored_heights(&self) -> Result<AuthoredHeights, String> {
        use spec::heights::{HeightSurface, Slot};
        let resolved = self.resolved_heights()?;
        if resolved.is_some_and(|resolved| resolved.surface == HeightSurface::Cylinder) {
            return Ok(AuthoredHeights::default());
        }
        let key = spec::settings::CLEARANCE.native;
        Ok(AuthoredHeights {
            clearance: self.operation.params()[key]["value"]
                .as_f64()
                .or_else(|| self.operation.overrides().get(key)?.as_f64()),
            retract: resolved.and_then(|resolved| resolved.at(Slot::Retract)),
            feed: resolved.and_then(|resolved| resolved.at(Slot::Feed)),
            retraction: resolved.and_then(|resolved| resolved.retraction),
        })
    }

    /// Minimum uncertified lateral rapid height in the operation chart.
    /// Project the original setup stock and obstacles as the post does at
    /// this locked tool axis. Earlier cuts never lower the setup plane.
    pub fn roughing_clearance(&self) -> Result<f64, String> {
        use chipwise_geom::{Point3, PointIn};
        let frame = self.frame.clone()?;
        let origin = frame
            .frame
            .apply_point(PointIn::new(Point3::ZERO))
            .into_inner();
        let env = self.planning_geometry()?;
        let fixtures = environment::collect_fixture_meshes(self.resolved_setup, |_| true)?;
        let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
        let scene = chain::clearance_scene(&env.part, &fixtures, 0.0).map_err(|e| e.to_string())?;
        let envelope = chipwise_chain::setup_envelope(&env.stock, &scene)?;
        let automatic = envelope.top(frame.axis) - frame.axis.get().dot(origin)
            + chipwise_kinematics::LowerOptions::default().rewind_distance_mm;
        let requested = self.authored_heights()?.clearance;
        Ok(requested.map_or(automatic, |z| z.max(automatic)))
    }

    /// The mounted assembly the planning chain checks for this tool.
    pub(crate) fn assembly(&self, tool: &str) -> Result<chipwise_cutter::Assembly, String> {
        let (env, library) =
            self.chain_geometry
                .environment(self.part, self.job, self.chain.inputs.library)?;
        let definition =
            environment::tool_with_stickout(library, self.operation.calculated(), tool)?;
        assembly_for_machine(library, &definition, &env.machine)
    }
}

#[derive(Clone, Debug)]
pub enum NextPlanError {
    OperationNotFound {
        operation: String,
    },
    UnsupportedKind {
        kind: String,
    },
    Input {
        operation: String,
        message: String,
    },
    NoTool {
        operation: String,
        message: String,
    },
    ToolAssembly {
        operation: String,
        setup: String,
        tool: String,
        requested: f64,
        mounted: f64,
    },
    NoRest {
        operation: String,
        readouts: Value,
    },
    NoAdaptiveCuts {
        operation: String,
        gaps: Vec<AdaptiveGap>,
    },
    Index {
        operation: String,
        source: std::sync::Arc<chipwise_ops_rotary::indexed::IndexError>,
    },
    Pipeline {
        linear_lead_proven: bool,
        source: Box<chipwise_camcore::pipeline::PlanError>,
        stage: String,
        message: String,
    },
    BreakthroughFixture {
        operation: String,
        location: [f64; 3],
        fixture: String,
        raise_mm: Option<f64>,
        depth_limit_z_mm: Option<f64>,
    },
    HoldingTabs {
        operation: String,
        message: String,
    },
    Strategy {
        operation: String,
        stage: String,
        location: Option<[f64; 3]>,
        message: String,
    },
    /// The stock model could not build or cut the stock this operation
    /// plans on, as the model reported it.
    Stock {
        operation: String,
        refusal: Box<chipwise_finding::Finding>,
    },
}

impl From<chipwise_camcore::pipeline::PlanError> for NextPlanError {
    fn from(source: chipwise_camcore::pipeline::PlanError) -> Self {
        Self::Pipeline {
            linear_lead_proven: false,
            stage: format!("{:?}", source.stage),
            message: source.message.clone(),
            source: Box::new(source),
        }
    }
}

impl fmt::Display for NextPlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OperationNotFound { operation } => write!(f, "Unknown operation {operation}"),
            Self::UnsupportedKind { kind } => {
                write!(f, "no strategy available yet for {kind}")
            }
            Self::Input { operation, message } | Self::NoTool { operation, message } => {
                write!(f, "{operation}: {message}")
            }
            Self::ToolAssembly {
                operation,
                setup,
                tool,
                requested,
                mounted,
            } => write!(
                f,
                "{operation}: Tool {tool} uses {mounted:.3} mm stickout in setup {setup}; this operation requests {requested:.3} mm. Use the setup's stickout or clear the override."
            ),
            Self::NoRest { operation, .. } => {
                write!(f, "{operation}: No rest cuts in the selected region.")
            }
            Self::NoAdaptiveCuts { operation, gaps } => {
                write!(f, "{operation}: No adaptive cuts generated")?;
                if let Some(gap) = adaptive_gap::largest(gaps) {
                    write!(f, ". Largest {}", gap.note())?;
                    if let Some(width) = gap.width_mm() {
                        write!(f, ", about {} mm wide", adaptive_gap::width_text(width))?;
                    }
                    if gaps.len() > 1 {
                        write!(f, "; {} more stock regions", gaps.len() - 1)?;
                    }
                }
                Ok(())
            }
            Self::Index { operation, source } => write!(f, "{operation} (Orientation): {source}"),
            Self::Pipeline {
                source,
                stage,
                message,
                ..
            } => write!(f, "{} ({stage}): {message}", source.op.0),
            Self::BreakthroughFixture {
                operation, fixture, ..
            } => write!(
                f,
                "{operation} (Linking): The drill breakthrough contacts fixture {fixture}."
            ),
            Self::HoldingTabs { operation, message } => {
                write!(f, "{operation} (Holding tabs): {message}")
            }
            Self::Strategy {
                operation,
                stage,
                location,
                message,
            } => {
                write!(f, "{operation} ({stage}): {message}")?;
                if let Some(location) = location {
                    write!(
                        f,
                        " at {} mm",
                        chipwise_camcore::pipeline::point_text(*location)
                    )?;
                }
                Ok(())
            }
            Self::Stock { operation, refusal } => write!(
                f,
                "{operation}: Could not model stock for this operation. {}. Later operations use the last good stock.",
                refusal.text().trim_end_matches('.')
            ),
        }
    }
}

impl std::error::Error for NextPlanError {}

/// A validated operation produced by the app chain.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct PlannedOperation {
    /// A bounded route search has alternatives to try on a machine refusal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) route_choices: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) intent: Option<std::sync::Arc<crate::intent::MachiningIntent>>,
    pub(crate) path: Option<Toolpath>,
    pub(crate) allowance: f64,
    #[serde(skip)]
    pub(crate) chamfer_notes: Vec<chipwise_ops_prismatic::chamfer::SkipNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) fixture_leftovers: Vec<String>,
    /// Stretches where a collision tilted, lifted or trimmed the path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) avoidance: Vec<chipwise_camcore::pipeline::Avoidance>,
    /// Cuts the linker left out of the path, with why and where.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) omitted: Vec<chipwise_camcore::pipeline::OmittedCut>,
    /// A geometric limit on the requested contact, independent of how the
    /// retained cuts were linked. Publish only with their accepted path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) coverage_limit: Option<Box<chipwise_finding::Finding>>,
    /// Keep a corrective action available when the path can be inspected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preview_diagnostic: Option<Value>,
    /// Contacts and unresolved sweeps on the complete preview path, before lowering.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) collisions: Vec<chipwise_camcore::pipeline::PathCollision>,
    /// Proven overlap on the fully published motion. This witness is inside
    /// both bodies, not necessarily at a tip station on the commanded path.
    /// Publication must establish it again, including for restored paths.
    #[serde(skip)]
    pub(crate) publication_contact: Option<Box<chipwise_finding::Finding>>,
    /// The path was kept around collisions the operation would otherwise
    /// refuse. Each trimmed stretch is an error that blocks posting.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) collisions_kept: bool,
    /// The refusal the kept path replaced, for responses such as a longer
    /// stickout that could remove the collision instead.
    #[serde(skip)]
    pub(crate) collision_refusal: Option<Box<chipwise_camcore::pipeline::PlanError>>,
    #[serde(
        default,
        skip_serializing_if = "chipwise_geom::removal::RemovalVolumes::is_empty"
    )]
    pub(crate) authorized_removal: chipwise_geom::removal::RemovalVolumes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) execution: Option<OperationExecution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) adaptive_gaps: Vec<AdaptiveGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) hole_notes: Vec<chipwise_ops_prismatic::holes::HoleNote>,
    /// Spindle speed the strategy chose. Publishing emits the start events,
    /// so a stored plan keeps the speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) spindle_rpm: Option<f64>,
    /// Where planning did something other than what the settings asked for.
    #[serde(default, skip_serializing_if = "PlanningRecord::is_empty")]
    pub(crate) record: PlanningRecord,
    /// The coolant it asked for that is posted off and what does not
    /// declare it, written as it is published. A plan as kept or stored
    /// has none.
    #[serde(skip)]
    pub(crate) coolant_off: Option<spindle::Missing>,
    /// The stock the plan's audit cut, for the commit of its own path on
    /// the stock it was planned on. Taken out before the plan is kept.
    #[serde(skip)]
    pub(crate) audited: Option<chipwise_stockview::StockHandoff>,
}

/// What planning decided that differs from what a toolpath's settings asked
/// for. It is typed, so whoever presents it chooses the words. Lead outcomes
/// are its first member; avoidance responses and limit notes are to join it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct PlanningRecord {
    /// Leads that were shortened, replaced or left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leads: Vec<leads::LeadOutcome>,
}

impl PlanningRecord {
    /// Readout key the record travels under.
    pub(crate) const READOUT: &'static str = "planningRecord";

    pub fn is_empty(&self) -> bool {
        self.leads.is_empty()
    }

    /// The record as plain lines, one for each thing it has to say, with
    /// places given in the setup frame `to_setup` gives.
    pub(crate) fn notes(&self, to_setup: Option<&dyn Fn([f64; 3]) -> [f64; 3]>) -> Vec<String> {
        leads::outcome_notes(&self.leads, to_setup)
    }
}

/// Readouts and notes that depend on the generated path and incoming stock.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct OperationExecution {
    pub(crate) readouts: Value,
    pub(crate) notes: Vec<String>,
}

impl PlannedOperation {
    /// Record the native spindle speed for a registered adapter's path.
    pub fn with_spindle_rpm(mut self, rpm: f64) -> Self {
        self.spindle_rpm = Some(rpm);
        self
    }

    fn execution_mut(&mut self) -> &mut OperationExecution {
        self.execution.get_or_insert_with(|| OperationExecution {
            readouts: Value::Null,
            notes: Vec::new(),
        })
    }

    /// Record proposed cuts omitted after trying the available routes.
    /// Their evidence belongs to the rejected motion, not a retained span.
    pub fn with_omissions(mut self, omitted: Vec<chipwise_camcore::pipeline::OmittedCut>) -> Self {
        self.omitted.extend(omitted);
        self
    }

    /// Present a strategy decision on this generated operation.
    pub fn with_execution_note(mut self, note: String) -> Self {
        self.execution_mut().notes.push(note);
        self
    }

    /// The rougher's exterior depth was limited by the jaws. Interior
    /// levels can still reach their own stops below that plane.
    pub fn with_roughing_vise_limit(mut self) -> Self {
        let readouts = &mut self.execution_mut().readouts;
        readouts["viseLimited"] = Value::Bool(true);
        readouts["fixtureNote"] = Value::from("Exterior depth limited by vise.");
        self
    }

    /// Publish only the branch retained by the prepared motion judge.
    pub fn with_roughing_start(mut self, used: spec::adaptive::StartUse) -> Self {
        self.execution_mut().readouts["roughingStart"] = serde_json::json!(used);
        self
    }

    /// Report the orders used by this path without replacing the requested order.
    pub fn with_roughing_order(mut self, used: spec::adaptive::TraversalUse) -> Self {
        self.execution_mut().readouts["roughingOrder"] = serde_json::json!(used);
        self
    }

    /// Count emitted spacing-driven step-ups in the accepted roughing order.
    pub fn with_roughing_step_ups(mut self, levels: usize) -> Self {
        self.execution_mut().readouts["roughingFineStepUpLevels"] = serde_json::json!(levels);
        self
    }

    /// Record the stock a prepared adaptive path deliberately leaves behind.
    /// Verification reports it once as located stock-left issues, so it is
    /// not repeated level by level among the operation's notes.
    pub fn with_adaptive_gaps(mut self, gaps: Vec<AdaptiveGap>) -> Self {
        self.adaptive_gaps = gaps;
        self
    }

    pub(crate) fn with_path(path: Toolpath, allowance: f64) -> Self {
        Self {
            path: Some(path),
            allowance,
            ..Self::default()
        }
    }

    /// A linked path with the cuts the linker left out of it.
    pub(crate) fn linked(
        linked: chipwise_camcore::pipeline::Linked<Toolpath>,
        allowance: f64,
    ) -> Self {
        Self {
            omitted: linked.omitted,
            ..Self::with_path(linked.path, allowance)
        }
    }
}

pub type PlanChain<'a> =
    dyn Fn(&OpInput<'_>, LinkOptions) -> Result<PlannedOperation, NextPlanError> + 'a;

/// A strategy deterministically builds the pipeline input and submits it to
/// the app's chain. Ordering and other operations' output fields are managed
/// by the app. A cache hit can skip invoking the strategy.
pub trait NextPlanner: Send + Sync {
    /// Request continuous rotary motion for a normally indexed kind.
    /// This declaration is constant for a registration. The host rejects an
    /// explicit fixed orientation or a machine without active rotary axes.
    /// Actual reachability and clearance are still checked during lowering.
    fn requires_simultaneous_axes(&self) -> bool {
        false
    }

    /// Inspect the checked passes used by a successful finishing chain call.
    /// This is diagnostic only. A strategy may try more than one path and a
    /// cached plan skips the call entirely. Poses are in the part frame.
    fn observe_finishing_passes(
        &self,
        _operation: &str,
        _passes: &[chipwise_camcore::pipeline::ResolvedPass],
    ) {
    }

    /// The gate observations this provider declares for itself, read once
    /// each time it is registered. Claims attached with
    /// [NextRegistry::declare_evidence] replace them for that registration.
    fn evidence(&self) -> Option<ProviderClaims> {
        None
    }

    /// What the planner is known as when it declares no claims. Only this
    /// crate's placeholder overrides it, as no other crate can make one.
    #[doc(hidden)]
    fn unclaimed(&self) -> Unclaimed {
        Unclaimed(ProviderEvidence::Unobserved)
    }

    /// Whether this provider resolves and applies feature-group settings.
    fn supports_group_overrides(&self) -> bool {
        false
    }

    /// The implementing type, for tests that match planners.
    #[cfg(test)]
    fn planner_type(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError>;
}

pub use chipwise_chain::capabilities::{Cell, Claim, Expect};

/// Gate observations a registered provider declares: what it did on each
/// chart, axis mode and machine cell of the gate it was run through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderClaims {
    /// The provider and configuration the claims were observed with.
    pub provider: &'static str,
    pub claims: &'static [Claim],
}

/// What is known of the planner registered for a kind: its observed
/// outcome on each gate cell, not the cells the application offers
/// ([spec::StrategySpec::app_supported]). Evidence belongs to one
/// registration. Every registration of a kind replaces it, whatever the
/// planner or its reuse identity, so no planner inherits another's claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderEvidence {
    /// No planner is registered for the kind.
    Missing,
    /// The built-in stand-in for a planner the host supplies. It refuses
    /// every operation, so there is nothing to observe.
    Placeholder,
    /// A working planner no gate has observed: a built-in with no library
    /// strategy, or a registered provider that declared nothing.
    Unobserved,
    /// The built-in planner, observed as this library strategy.
    Library(spec::Strategy),
    /// Observations a registered provider declared.
    Declared(ProviderClaims),
}

impl ProviderEvidence {
    /// Every observed claim. Empty unless the evidence is observed.
    pub fn claims(self) -> &'static [Claim] {
        match self {
            Self::Library(strategy) => strategy.claims(),
            Self::Declared(declared) => declared.claims,
            Self::Missing | Self::Placeholder | Self::Unobserved => &[],
        }
    }

    /// The observed outcome on a cell, or `None` when it has no claim.
    pub fn lookup(self, (chart, axis, machine): Cell) -> Option<Expect> {
        self.claims()
            .iter()
            .find(|claim| (claim.0, claim.1, claim.2) == (chart, axis, machine))
            .map(|claim| claim.3)
    }

    /// The passing cells, in the order the claims list them.
    pub fn supported(self) -> impl Iterator<Item = Cell> {
        self.claims()
            .iter()
            .filter(|claim| claim.3 == Expect::Pass)
            .map(|&(chart, axis, machine, _)| (chart, axis, machine))
    }
}

/// [ProviderEvidence::Unobserved], or [ProviderEvidence::Placeholder] for
/// the stand-in this crate registers. Its field is private, so a planner of
/// another crate can only be unobserved.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Unclaimed(ProviderEvidence);

impl Unclaimed {
    pub(crate) const PLACEHOLDER: Self = Self(ProviderEvidence::Placeholder);
}

/// The evidence a planner is registered with: its own claims, unless it is
/// the placeholder, which has nothing to observe.
fn registered_evidence(planner: &dyn NextPlanner) -> ProviderEvidence {
    match (planner.unclaimed().0, planner.evidence()) {
        (ProviderEvidence::Unobserved, Some(claims)) => ProviderEvidence::Declared(claims),
        (unclaimed, _) => unclaimed,
    }
}

/// The evidence a built-in planner is registered with: the claims of the
/// library strategy its spec names, if any.
fn builtin_evidence(strategy: &spec::StrategySpec, planner: &dyn NextPlanner) -> ProviderEvidence {
    match strategy.capabilities.library {
        Some(name) => ProviderEvidence::Library(
            *spec::Strategy::ALL
                .iter()
                .find(|library| library.name() == name)
                .expect("a spec names a library strategy"),
        ),
        None => registered_evidence(planner),
    }
}

#[derive(Default)]
pub struct NextRegistry {
    planners: BTreeMap<String, RegisteredPlanner>,
    production: bool,
    pub(crate) revision: u64,
}

pub(crate) struct RegisteredPlanner {
    planner: Box<dyn NextPlanner>,
    reuse: ProviderReuse,
    evidence: ProviderEvidence,
}

#[derive(Clone, Copy)]
enum ProviderReuse {
    Untracked,
    Builtin,
    FullJob([u8; 32]),
    Operation([u8; 32]),
    /// An operation strategy that reads its settings only through
    /// [PlanOperation], so its plans are keyed by the settings it read.
    Recorded([u8; 32]),
}

impl ProviderReuse {
    /// Whether a plan is keyed by the settings it read rather than by all.
    fn records_settings(self) -> bool {
        matches!(self, Self::Builtin | Self::Recorded(_))
    }
}

/// Optional backing store for canonical operation paths and execution details.
/// A store must namespace its entries by the production planner build.
pub trait OperationPathStore: Send + Sync {
    fn load(&self, key: [u8; 32]) -> Option<PlannedOperation>;
    fn store(&self, key: [u8; 32], operation: &PlannedOperation);
}

impl NextRegistry {
    pub fn production() -> &'static Self {
        static REGISTRY: OnceLock<NextRegistry> = OnceLock::new();
        REGISTRY.get_or_init(Self::with_builtin_strategies)
    }

    /// Start with the same built-in strategies and aliases as production.
    pub fn with_builtin_strategies() -> Self {
        Self {
            planners: spec::specs()
                .iter()
                .map(|strategy| {
                    let planner = (strategy.planner)();
                    let evidence = builtin_evidence(strategy, planner.as_ref());
                    (
                        strategy.native_kind.into(),
                        RegisteredPlanner {
                            planner,
                            reuse: ProviderReuse::Builtin,
                            evidence,
                        },
                    )
                })
                .collect(),
            production: true,
            // The built-in registry is versioned by the server build.
            revision: 0,
        }
    }

    pub(crate) fn uses_builtin_strategies(&self) -> bool {
        self.production
    }

    /// A replacement for this specific kind supplies its own implementation.
    /// Registering a different kind must never re-enable a withdrawn built-in.
    pub(crate) fn has_replacement(&self, kind: spec::OpKind) -> bool {
        self.registration(kind.as_str())
            .is_some_and(|entry| !matches!(entry.reuse, ProviderReuse::Builtin))
    }

    /// Register a planner for the native operation kind. Its path is recomputed
    /// each time, so it may read external state or any authored job field.
    pub fn register(&mut self, kind: impl Into<String>, planner: impl NextPlanner + 'static) {
        self.install(kind.into(), Box::new(planner), ProviderReuse::Untracked);
    }

    /// Opt a deterministic provider into reuse. Its complete authored job
    /// and operation are inputs. The identity must distinguish its code and
    /// configuration across processes sharing a persistent path store.
    /// Providers reading mutable external state should use [Self::register].
    pub fn register_cacheable(
        &mut self,
        kind: impl Into<String>,
        planner: impl NextPlanner + 'static,
        identity: &str,
    ) {
        self.install(
            kind.into(),
            Box::new(planner),
            ProviderReuse::FullJob(
                operation_cache::digest(("registered job planner", identity))
                    .expect("string identity"),
            ),
        );
    }

    /// Install an operation-local adapter under the native planning contract.
    /// Such an adapter may read resolved geometry, orientation, machining
    /// parameters, tooling, machine settings and stock queries. It must
    /// ignore sibling operations, authored names, ordering, UI fields, post
    /// options and mutable external state. Its stable identity includes its
    /// private settings. General plugins can use [Self::register_cacheable].
    pub fn register_operation_strategy(
        &mut self,
        kind: impl Into<String>,
        planner: impl NextPlanner + 'static,
        identity: &str,
    ) {
        self.install(
            kind.into(),
            Box::new(planner),
            ProviderReuse::Operation(
                operation_cache::digest(("registered operation planner", identity))
                    .expect("string identity"),
            ),
        );
    }

    /// Install an operation-local adapter as for
    /// [Self::register_operation_strategy], which also reads its
    /// operation's settings only through [NextPlanInput::operation] and
    /// never through the job's operation list. Its plans are keyed by the
    /// settings it read, so an edit to any other setting reuses them.
    pub fn register_recorded_strategy(
        &mut self,
        kind: impl Into<String>,
        planner: impl NextPlanner + 'static,
        identity: &str,
    ) {
        self.install(
            kind.into(),
            Box::new(planner),
            ProviderReuse::Recorded(
                operation_cache::digest(("registered operation planner", identity))
                    .expect("string identity"),
            ),
        );
    }

    /// Attach gate observations to the planner registered for `kind`, in
    /// place of any it carries. They hold until the kind is registered
    /// again. Plans and their reuse do not depend on them. A kind with no
    /// planner, or only the placeholder, has nothing to attach them to.
    pub fn declare_evidence(
        &mut self,
        kind: &str,
        claims: ProviderClaims,
    ) -> Result<(), NextPlanError> {
        // Declarations reach exactly the planners lookups resolve.
        let key = self.lookup_key(kind);
        match key.and_then(|key| self.planners.get_mut(key)) {
            Some(registered) if registered.evidence != ProviderEvidence::Placeholder => {
                registered.evidence = ProviderEvidence::Declared(claims);
                Ok(())
            }
            _ => Err(NextPlanError::UnsupportedKind { kind: kind.into() }),
        }
    }

    /// The evidence of the planner registered for a kind or its alias.
    pub fn evidence(&self, kind: &str) -> ProviderEvidence {
        self.registration(kind)
            .map_or(ProviderEvidence::Missing, |registered| registered.evidence)
    }

    fn install(&mut self, kind: String, planner: Box<dyn NextPlanner>, reuse: ProviderReuse) {
        // An alias replaces its operation's planner, as lookups resolve it.
        let kind = self.key(&kind);
        let evidence = registered_evidence(planner.as_ref());
        self.planners.insert(
            kind,
            RegisteredPlanner {
                planner,
                reuse,
                evidence,
            },
        );
        self.bump_revision();
    }

    /// The key a kind is registered under: its operation's native kind in
    /// a registry with the built-in kinds, else the name as given.
    fn key(&self, kind: &str) -> String {
        match spec::spec(kind) {
            Some(strategy) if self.production => strategy.native_kind.as_str().to_owned(),
            _ => kind.to_owned(),
        }
    }

    fn bump_revision(&mut self) {
        static REVISION: AtomicU64 = AtomicU64::new(1);
        self.revision = REVISION.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn planner_for(&self, op: &Operation) -> Result<&RegisteredPlanner, NextPlanError> {
        let registered =
            self.registration(op.kind.as_str())
                .ok_or_else(|| NextPlanError::UnsupportedKind {
                    kind: op.kind.to_string(),
                })?;
        if let Some(reason) = crate::authoring::roughing_method_problem(op) {
            return Err(input_error(op, reason));
        }
        Ok(registered)
    }

    pub(crate) fn requires_simultaneous_axes(&self, kind: OpKind) -> bool {
        self.find_planner(kind.as_str())
            .is_some_and(|planner| planner.requires_simultaneous_axes())
    }

    pub fn kinds(&self) -> impl Iterator<Item = &str> {
        let mut kinds: Vec<_> = self.planners.keys().map(String::as_str).collect();
        if self.production {
            kinds.extend(
                spec::specs()
                    .iter()
                    .flat_map(|strategy| strategy.ui_kinds[1..].iter().map(|ui| ui.kind)),
            );
            // The server exposes this order in its registry response.
            kinds.sort_unstable();
        }
        kinds.into_iter()
    }

    pub fn supports(&self, kind: &str) -> bool {
        self.find_planner(kind).is_some()
    }

    /// Retrieve one operation's canonical path from the published job plan.
    pub fn plan_operation<'a>(
        &self,
        planned: &'a Planned,
        id: &str,
    ) -> Result<&'a Toolpath, NextPlanError> {
        let operation = planned
            .job
            .operations
            .iter()
            .find(|operation| operation.id == id)
            .ok_or_else(|| NextPlanError::OperationNotFound {
                operation: id.into(),
            })?;
        self.planner(operation.kind.as_str())?;
        planned
            .programs
            .iter()
            .filter(|setup| setup.setup == operation.setup)
            .flat_map(|setup| &setup.toolpaths)
            .find(|path| path.op.0 == id)
            .ok_or_else(|| {
                input_error(
                    operation,
                    operation
                        .reason
                        .as_deref()
                        .unwrap_or("The operation has no published toolpath"),
                )
            })
    }

    /// Borrow the installed implementation to delegate part of an operation.
    pub fn planner(&self, kind: &str) -> Result<&dyn NextPlanner, NextPlanError> {
        self.find_planner(kind)
            .ok_or_else(|| NextPlanError::UnsupportedKind { kind: kind.into() })
    }

    fn find_planner(&self, kind: &str) -> Option<&dyn NextPlanner> {
        self.registration(kind).map(|r| r.planner.as_ref())
    }

    fn registration(&self, kind: &str) -> Option<&RegisteredPlanner> {
        self.planners.get(self.lookup_key(kind)?)
    }

    /// The key lookups resolve a kind to. A registry with the built-in
    /// kinds resolves only those.
    fn lookup_key<'k>(&self, kind: &'k str) -> Option<&'k str> {
        if self.production {
            Some(spec::spec(kind)?.native_kind.as_str())
        } else {
            Some(kind)
        }
    }
}

fn input_error(operation: impl setting_reads::Named, message: impl Into<String>) -> NextPlanError {
    NextPlanError::Input {
        operation: operation.operation_id().to_owned(),
        message: message.into(),
    }
}

fn uses_swarf(job: &Job) -> bool {
    job.operations
        .iter()
        .any(|operation| operation.enabled && operation.kind == OpKind::SwarfFinish)
}

#[derive(Default)]
pub(crate) struct ChainGeometry {
    mesh: OnceCell<Result<chipwise_geom::TriMesh, String>>,
    env: OnceCell<Result<(ProgramGeometry, chipwise_tools::Library), String>>,
}

impl ChainGeometry {
    fn mesh(&self, part: &Part) -> Result<&chipwise_geom::TriMesh, String> {
        self.mesh
            .get_or_init(|| environment::part_mesh(part))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn environment(
        &self,
        part: &Part,
        job: &Job,
        library: &Value,
    ) -> Result<&(ProgramGeometry, chipwise_tools::Library), String> {
        self.env
            .get_or_init(|| {
                Ok((
                    ProgramGeometry::with_mesh(part, job, |_| {
                        // Surface planners use freeform faces. Swarf jobs need
                        // their ruled surface hints in the planning environment.
                        if uses_swarf(job) {
                            environment::mesh_from_step(part, true)
                        } else {
                            self.mesh(part).cloned()
                        }
                    })?,
                    import_library(library)?,
                ))
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// The stock an operation is about to be planned on, for the record a host
/// asked for with [crate::Planner::set_stock_record].
pub(crate) fn stock_record(
    inputs: &JobInputs<'_>,
    stock: &JobStock,
    cache: &mut operation_cache::CommitCache,
) -> Option<std::sync::Arc<dyn chipwise_stockview::StockSnapshot>> {
    stock.record(cache, || {
        let (env, _) = inputs
            .chain_geometry
            .environment(inputs.part, inputs.job, inputs.library)
            .ok()?;
        Some((env.stock.blank(), env.tolerance.total()))
    })
}

#[derive(Clone, Copy)]
pub(crate) struct JobInputs<'a> {
    pub part: &'a Part,
    pub job: &'a Job,
    pub stock_bounds: Bounds,
    pub library: &'a Value,
    pub machine: &'a MachineProfile,
    pub setup: &'a Value,
    pub operation_setup: Option<&'a Value>,
    pub index: Option<Index>,
    pub chain_geometry: &'a ChainGeometry,
    pub cache_scope: Option<operation_cache::Key>,
    pub production: bool,
    pub contact_backend: chipwise_contact::ContactBackend,
    pub cancellation: &'a chipwise_camcore::pipeline::CancellationToken,
}

pub(crate) fn run(
    planner: &dyn NextPlanner,
    operation: PlanOperation<'_>,
    geometry: &Value,
    inputs: JobInputs<'_>,
    stock: &JobStock,
    reads: &stock_reads::Reads,
) -> Result<PlannedOperation, NextPlanError> {
    run_observed(
        planner,
        operation,
        geometry,
        inputs,
        stock,
        reads,
        Observers::default(),
    )
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Observers<'a> {
    pub route_rank: usize,
    pub draft: Option<&'a chipwise_camcore::link::DraftObserver<'a>>,
    pub intent: Option<&'a crate::intent::IntentObserver>,
}

fn run_observed(
    planner: &dyn NextPlanner,
    operation: PlanOperation<'_>,
    geometry: &Value,
    inputs: JobInputs<'_>,
    stock: &JobStock,
    reads: &stock_reads::Reads,
    observers: Observers<'_>,
) -> Result<PlannedOperation, NextPlanError> {
    let invalid = |message| input_error(operation, message);
    if !operation.group_overrides().is_empty() {
        if !planner.supports_group_overrides() {
            return Err(invalid(
                "This planner does not support finish group settings.".to_owned(),
            ));
        }
        let referenced_product = inputs.job.step.product.or_else(|| {
            inputs.part.analysis["default_product"]
                .as_u64()
                .map(|product| product as usize)
        });
        if inputs.job.step.sha256 != inputs.part.sha256
            || referenced_product
                .is_some_and(|product| product != crate::bodies::product(inputs.part))
        {
            return Err(invalid(
                "Finish group settings require the job's referenced STEP part.".to_owned(),
            ));
        }
    }
    let mut floor = f64::INFINITY;
    loop {
        let planned = run_in_scene(
            planner,
            operation,
            geometry,
            inputs,
            (stock, reads),
            observers,
            floor,
        )?;
        let Some(path) = &planned.path else {
            return Ok(planned);
        };
        let Some(top) =
            environment::relieved_support(inputs.setup, operation.id(), floor).map_err(invalid)?
        else {
            return Ok(planned);
        };
        let reached = environment::swept_floor(inputs.setup, path).map_err(invalid)?;
        if reached >= top - 1e-9 {
            return Ok(planned);
        }
        // Use the emitted path instead of a strategy's default level,
        // which can even be stock top for a drill. Discard this entire
        // attempt. Every retry restores at least one physical surface.
        floor = reached;
    }
}

fn run_in_scene(
    planner: &dyn NextPlanner,
    operation: PlanOperation<'_>,
    geometry: &Value,
    inputs: JobInputs<'_>,
    (stock, reads): (&JobStock, &stock_reads::Reads),
    observers: Observers<'_>,
    support_floor: f64,
) -> Result<PlannedOperation, NextPlanError> {
    let JobInputs {
        part,
        job,
        stock_bounds,
        library,
        machine,
        setup: resolved_setup,
        ..
    } = inputs;
    let setup = job
        .setups
        .iter()
        .find(|setup| setup.id == operation.setup())
        .ok_or_else(|| input_error(operation, "The operation has no configured setup"))?;
    let tools = library["tools"].as_array().map_or(&[][..], Vec::as_slice);
    let tool = operation
        .overrides()
        .get("tool")
        .or_else(|| operation.calculated().get("tool"))
        .and_then(Value::as_str)
        .map(|id| -> Result<Value, NextPlanError> {
            let mut tool = tools
                .iter()
                .find(|tool| tool["id"] == id)
                .cloned()
                .ok_or_else(|| NextPlanError::NoTool {
                    operation: operation.id().to_owned(),
                    message: format!("Tool {id} is outside the effective catalog"),
                })?;
            let cut = operation.calculated();
            if let Some(stickout) = cut
                .get("tool")
                .filter(|tool| *tool == id)
                .and_then(|_| cut.get("stickout_mm"))
            {
                tool["stickout"] = stickout.clone();
            }
            Ok(tool)
        })
        .transpose()?;
    let machine_definition = job
        .machine_definition()
        .map_err(|message| input_error(operation, message))?;
    let stock_view = stock.query_view();
    // The planner reads incoming stock through this recorder only.
    let recorder = stock_view
        .as_ref()
        .map(|stock| stock_reads::Recorder::new(stock.as_ref(), reads));
    if recorder.is_none() {
        reads.opaque();
    }
    // A replacement planner for a built-in kind uses that kind's chain.
    let strategy = spec::spec(operation.kind().as_str());
    // Wall-constrained contours can leave unreachable runs after a local
    // clearance check. Blank removal must carry omissions to lower cuts.
    let bounded = operation.kind() == spec::OpKind::OutsideProfile && contour::has_walls(geometry);
    let dispatch = if bounded {
        Chain::Authorized
    } else {
        strategy.map_or(Chain::Standard, |strategy| strategy.chain)
    };
    let trims_locally = bounded || strategy.is_some_and(|strategy| strategy.trims_locally);
    let carries_trims = strategy.is_some_and(|strategy| strategy.carries_trims);
    // Only surface finishing can relocate contact after a lift. Check-only
    // cuts keep their blocked-path policy; level-dependent cuts carry a trim
    // to the cuts relying on it, below.
    let when_blocked = if strategy.is_some_and(|s| {
        s.settings
            .iter()
            .any(|setting| setting.native == spec::params::WHEN_BLOCKED.key())
    }) {
        use spec::params::WHEN_BLOCKED;
        match WHEN_BLOCKED.decode(operation.overrides().get(WHEN_BLOCKED.key())) {
            None | Some("auto") => Blocked::Auto,
            Some("refuse") => Blocked::Refuse,
            Some("trim") => Blocked::Trim,
            Some("pullAway") => Blocked::PullAway,
            Some(_) => return Err(input_error(operation, "Unknown collision response")),
        }
    } else {
        Blocked::Auto
    };
    let crest =
        next_surface::CrestPlanning::read(operation, tool.as_ref(), job.finish_tolerance_mm)
            .map_err(|message| input_error(operation, message))?;
    let operation_chain = OperationChain {
        support_floor,
        crest,
        inputs,
        operation,
        job_stock: stock,
        reads,
        seeds_rolling_stock: strategy.is_some_and(|strategy| strategy.seeds_rolling_stock),
        stock: recorder.as_ref().map(|stock| stock as &dyn StockView),
    };
    let operation_setup = inputs.operation_setup.unwrap_or(resolved_setup);
    let frame = frame::resolve(&frame::FrameSources {
        basis: strategy.map(|spec| spec.frame_basis).unwrap_or_default(),
        operation_setup,
        resolved_setup,
        setup,
        part: part.bbox,
        stock: &job.stock,
    });
    let resolved_targets = operation
        .targets()
        .filter(|targets| targets.has_geometry_references())
        .map(|targets| {
            targets
                .resolve_geometry_references(part)
                .map_err(|message| input_error(operation, message))
        })
        .transpose()?;
    let operation = operation.with_resolved_targets(resolved_targets.as_ref());
    let input = NextPlanInput {
        resolution: intent::Resolution::observed(observers.intent),
        job,
        operation,
        geometry,
        setup,
        resolved_setup,
        operation_setup,
        frame,
        part,
        chain_geometry: inputs.chain_geometry,
        stock: &job.stock,
        stock_bounds,
        tools,
        tool: tool.as_ref(),
        machine,
        machine_definition,
        chain: &operation_chain,
        contact_backend: inputs.contact_backend,
    };
    let milling_heights = input
        .resolved_heights()
        .map_err(|message| input_error(operation, message))?
        .cloned()
        .filter(|_| {
            strategy.is_some_and(|strategy| !spec::heights::HeightSupport::for_spec(strategy).holes)
        })
        .map(|resolved| {
            if resolved.surface == spec::heights::HeightSurface::Cylinder {
                return Ok(heights::MillingHeights::turning(resolved));
            }
            input
                .frame
                .as_ref()
                .map(|frame| heights::MillingHeights::new(resolved, *frame))
                .map_err(|message| input_error(operation, message.clone()))
        })
        .transpose()?;
    let planned = planner.plan(input, &|op, mut link_options| {
        link_options.runtime.route_rank = observers.route_rank;
        // A set "Stay down within" replaces the planner's own distance; unset,
        // the links are what they were.
        if let Some(distance) = spec::params::STAY_DOWN.decode(
            operation
                .overrides()
                .get(spec::params::STAY_DOWN.key())
                .filter(|value| !value.is_null()),
        ) {
            link_options.transfers.max_stay_down_distance = Some(distance.max(0.0));
        }
        if let Some(heights) = &milling_heights {
            heights
                .link(&mut link_options)
                .map_err(|message| input_error(operation, message))?;
        }
        if when_blocked == Blocked::Refuse {
            link_options.schedule.skip_unlinkable = false;
        }
        // Planning and its collision preview see the same part.
        let on_part = |op: &OpInput<'_>,
                       link_options,
                       plan: &dyn Fn(
            chain::PlanInput<'_, '_>,
        ) -> Result<PlannedOperation, NextPlanError>| {
            operation_chain.with_input(op, link_options, |input| {
                if operation.kind() == spec::targets::EDGE_CHAMFER && part.step_source().is_some() {
                    let mesh = chamfer::clearance_mesh(part, input.tolerance)
                        .map_err(|error| input_error(operation, error))?;
                    plan(chain::PlanInput {
                        part: &mesh,
                        ..input
                    })
                } else {
                    plan(input)
                }
            })
        };
        let attempt = |op: &OpInput<'_>, link_options, draft| {
            on_part(op, link_options, &|input| {
                if op.pattern.prepared_posted_step().is_some() {
                    return chain::preview_prepared(op, input, inputs.contact_backend);
                }
                #[cfg(test)]
                if tests::stock_timing::measure_rest(operation.kind()) {
                    return tests::stock_timing::plan_measured(op, input, inputs.contact_backend);
                }
                match dispatch {
                    Chain::Authorized => {
                        chain::plan_authorized(op, input, inputs.contact_backend, draft)
                    }
                    Chain::Custom(plan) => plan(op, input, inputs.contact_backend),
                    Chain::Roughing => chain::plan_roughing(op, input, inputs.contact_backend),
                    Chain::Finishing => {
                        let (path, resolved) = chain::plan_finishing(
                            op,
                            input,
                            inputs.contact_backend,
                            when_blocked == Blocked::Auto,
                        )?;
                        planner.observe_finishing_passes(operation.id(), &resolved.passes);
                        let trimmed = resolved.trimmed;
                        let mut planned = PlannedOperation::linked(path, op.allowance);
                        planned.fixture_leftovers = resolved.fixture_leftovers;
                        planned.avoidance = resolved.avoidance;
                        planned.execution = Some(OperationExecution {
                            readouts: serde_json::json!({ "trimmed": trimmed }),
                            notes: Vec::new(),
                        });
                        Ok(planned)
                    }
                    Chain::Standard if op.collision_response == CollisionResponse::Trim => {
                        let (path, resolved) =
                            chain::plan_resolved(op, input, inputs.contact_backend)?;
                        Ok(PlannedOperation {
                            fixture_leftovers: resolved.fixture_leftovers,
                            avoidance: resolved.avoidance,
                            ..PlannedOperation::linked(path, op.allowance)
                        })
                    }
                    Chain::Standard => {
                        let draft = chain::draft_and_link_with_backend(
                            op,
                            input,
                            inputs.contact_backend,
                            draft,
                        )?;
                        Ok(PlannedOperation {
                            fixture_leftovers: draft.fixture_leftovers,
                            avoidance: draft.avoidance,
                            omitted: draft.omitted,
                            ..PlannedOperation::with_path(draft.path, op.allowance)
                        })
                    }
                }
            })
        };
        // Only the direct submission. Trimming, carrying and collision
        // previews can explore alternatives that will never be selected.
        let receipt = chipwise_camcore::link::RouteReceipt::default();
        let mut submitted = link_options.clone();
        submitted.runtime.route_receipt = Some(receipt.clone());
        let first = attempt(op, submitted, observers.draft).map(|mut planned| {
            planned.route_choices = receipt.offered();
            planned
        });
        let refusal = match &first {
            Err(NextPlanError::Pipeline { source, .. })
                if source.kind == PlanErrorKind::CollisionUnresolved
                    && matches!(source.stage, Stage::Clearance | Stage::Linking)
                    && op.pattern.prepared_posted_step().is_none()
                    && op.collision_response == CollisionResponse::Fail =>
            {
                Some(source.clone())
            }
            _ => None,
        };
        // A finish cuts what clears and leaves the stretches a collision
        // blocks, with no pieces it cannot reach. It refuses only when
        // nothing is left to cut.
        let trimmed = refusal
            .as_ref()
            .filter(|_| trims_locally && when_blocked != Blocked::Refuse)
            .and_then(|refusal| {
                let diameter = tool
                    .as_ref()
                    .and_then(|tool| tool["diameter"].as_f64())
                    .unwrap_or_default();
                let responses = when_blocked.responses(diameter);
                let trimming = OpInput {
                    collision_response: match responses.as_slice() {
                        [response] => *response,
                        ordered => CollisionResponse::Sequence(ordered),
                    },
                    ..op.clone()
                };
                let mut link_options = link_options.clone();
                link_options.schedule.skip_unlinkable = true;
                match attempt(&trimming, link_options, None) {
                    Ok(mut kept) if kept.path.is_some() => {
                        kept.collision_refusal = Some(refusal.clone());
                        Some(Ok(kept))
                    }
                    Err(error) if inputs.cancellation.is_cancelled() => Some(Err(error)),
                    // Too much stock on what is left is the finish's own answer,
                    // which a finishing planner may plan again within limits.
                    Err(error)
                        if matches!(&error, NextPlanError::Pipeline { source, .. }
                        if source.kind.is_finish_stock_refusal()) =>
                    {
                        Some(Err(error))
                    }
                    _ => None,
                }
            });
        // A cut that removes material level by level keeps what an obstacle
        // leaves it, by a collision trim or a setup fixture's clip, only as
        // far as nothing kept relies on a stretch left out, linked in an
        // order the kept cuts rely on (#370). Otherwise the preview below
        // shows where the obstacles are, and posting waits.
        let level_by_level = carries_trims
            && when_blocked != Blocked::Refuse
            && matches!(dispatch, Chain::Standard | Chain::Roughing)
            && op.pattern.prepared_posted_step().is_none();
        let clipped = matches!(&first, Ok(planned) if !planned.fixture_leftovers.is_empty());
        let collided = refusal
            .as_ref()
            .is_some_and(|refusal| refusal.stage == Stage::Clearance);
        let carried = (level_by_level && (collided || clipped)).then(|| {
            let carrying = OpInput {
                collision_response: if collided {
                    CollisionResponse::Trim
                } else {
                    op.collision_response
                },
                ..op.clone()
            };
            let mut link_options = link_options.clone();
            link_options.schedule.skip_unlinkable = false;
            on_part(&carrying, link_options, &|input| {
                chain::plan_carried(&carrying, input, inputs.contact_backend)
            })
        });
        let mut refusal = refusal;
        // A clip that cannot be proved is not released.
        let mut unproved = None;
        let carried = match carried {
            Some(Err(error)) if inputs.cancellation.is_cancelled() => return Err(error),
            Some(Ok(mut kept)) if kept.path.is_some() => {
                kept.collision_refusal = refusal.clone();
                Some(Ok(kept))
            }
            Some(result) if clipped => {
                let source = match result {
                    Err(NextPlanError::Pipeline { source, .. }) => source,
                    _ => Box::new(chipwise_camcore::pipeline::PlanError::new(
                        &op.op,
                        Stage::Clearance,
                        None,
                        PlanErrorKind::CollisionUnresolved,
                        "The fixtures leave out stretches every cut of this toolpath relies on.",
                    )),
                };
                unproved = Some(NextPlanError::Pipeline {
                    linear_lead_proven: false,
                    source: source.clone(),
                    stage: format!("{:?}", Stage::Clearance),
                    message: source.message.clone(),
                });
                refusal = Some(source);
                None
            }
            _ => None,
        };
        let first = match unproved {
            Some(error) => Err(error),
            None => first,
        };
        let planned = if let Some(trimmed) = trimmed {
            trimmed
        } else if let Some(carried) = carried {
            carried
        } else if let Some(refusal) = refusal {
            // Preserve the authored cuts if the standard linker can supply
            // every connection. A bespoke chain is previewed only by its own
            // preview, which keeps its removal rules.
            let previewed = match dispatch {
                Chain::Authorized => Some(chain::preview_authorized_cuts as spec::CustomChain),
                Chain::Standard | Chain::Finishing | Chain::Roughing => {
                    Some(chain::preview_linked_cuts as spec::CustomChain)
                }
                Chain::Custom(_) => strategy.and_then(|strategy| strategy.preview),
            };
            let preview = if let Some(previewed) = previewed {
                match on_part(op, link_options.clone(), &|input| {
                    previewed(op, input, inputs.contact_backend)
                }) {
                    Err(error) if inputs.cancellation.is_cancelled() => return Err(error),
                    result => result.ok(),
                }
            } else {
                None
            };
            if let Some(mut preview) = preview {
                preview.collision_refusal = Some(refusal);
                Ok(preview)
            } else if refusal.stage == Stage::Linking || trims_locally {
                first
            } else {
                let trimming = OpInput {
                    collision_response: CollisionResponse::Trim,
                    ..op.clone()
                };
                // A piece the trims leave with no safe entry, link or holder
                // clearance is left out and reported, not the whole toolpath.
                let mut link_options = link_options.clone();
                link_options.schedule.skip_unlinkable = true;
                let retried = attempt(&trimming, link_options, None);
                match retried {
                    Ok(mut kept)
                        if kept.path.is_some()
                            && kept
                                .avoidance
                                .iter()
                                .any(|entry| entry.action == AvoidanceAction::Trimmed) =>
                    {
                        kept.collisions_kept = true;
                        kept.collision_refusal = Some(refusal);
                        Ok(kept)
                    }
                    _ => first,
                }
            }
        } else {
            first
        };
        match (planned, &milling_heights) {
            (Ok(mut planned), Some(heights)) if op.pattern.prepared_posted_step().is_none() => {
                if let Some(path) = &mut planned.path {
                    heights.feed(path, op.feeds.plunge, &mut planned.collisions);
                }
                Ok(planned)
            }
            (planned, _) => planned,
        }
    })?;
    // A cutting path must start the spindle; an adapter that chose no speed
    // is refused here rather than posted with the spindle off.
    if spindle::unstarted(&planned) {
        return Err(input_error(operation, spindle::NO_SPEED));
    }
    Ok(planned)
}

struct OperationChain<'a> {
    crest: Option<next_surface::CrestPlanning>,
    support_floor: f64,
    inputs: JobInputs<'a>,
    operation: PlanOperation<'a>,
    job_stock: &'a JobStock,
    reads: &'a stock_reads::Reads,
    seeds_rolling_stock: bool,
    stock: Option<&'a dyn StockView>,
}

impl OperationChain<'_> {
    /// The job's stock outside the recorded view. Reading it makes the
    /// operation's stock reads unreplayable.
    fn job_stock(&self) -> &JobStock {
        self.reads.opaque();
        self.job_stock
    }

    fn with_input<T>(
        &self,
        op: &OpInput<'_>,
        link_options: LinkOptions,
        plan: impl FnOnce(chain::PlanInput<'_, '_>) -> Result<T, NextPlanError>,
    ) -> Result<T, NextPlanError> {
        let operation = self.operation;
        let invalid = |message| input_error(operation, message);
        if op.op.0 != operation.id() {
            return Err(invalid(format!(
                "Pipeline input belongs to operation {}",
                op.op.0
            )));
        }
        let JobInputs {
            chain_geometry,
            part,
            job,
            library,
            setup: resolved_setup,
            ..
        } = self.inputs;
        let (env, library) = chain_geometry
            .environment(part, job, library)
            .map_err(invalid)?;
        let tool = environment::tool_with_stickout(library, operation.calculated(), &op.tool.0)
            .map_err(invalid)?;
        let assembly = assembly_for_machine(library, &tool, &env.machine).map_err(invalid)?;
        let mut setup = setup_mount(resolved_setup).map_err(invalid)?;
        if let Some(gauge) = tool.assembly_gauge_length(library.holder_for(&tool)) {
            setup.gauge_lengths.insert(tool.id, gauge);
        }
        // Lowering holds an indexed operation at its physical index. Use the
        // same inverse branch for the machine during planning.
        if let Some(index) = &self.inputs.index {
            setup.start_joints.get_or_insert(index.joints);
        }
        // Seat the work on the table bodies as program lowering does, so
        // planning and lowering place the machine identically. A setup that
        // does not fit is reported separately and plans without bodies.
        let unseated =
            match environment::table_fit(&env.machine, resolved_setup).map_err(invalid)? {
                Some(Ok(seat)) => {
                    setup.table_from_work = Some(seat.table_from_work);
                    None
                }
                Some(Err(_)) => Some(env.machine.without_bodies()),
                None => None,
            };
        let machine = unseated.as_ref().unwrap_or(&env.machine);
        let fixtures =
            environment::fixtures_for_reach(resolved_setup, &[operation.id()], self.support_floor)
                .map_err(invalid)?;
        let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
        let mut link_options = link_options;
        // Clearance permits a route. Only an explicit air feed can raise its speed.
        link_options.transfers.exact_link_corners = job.exact_link_corners();
        // When the last facing row puts the shank below the blank top,
        // the linker needs to replay earlier levels. The analytic blank
        // used for ordinary shallow facing cannot accept those cuts.
        let deep_face = operation.kind() == spec::targets::FACING
            && self.inputs.operation_setup.unwrap_or(resolved_setup)["stock"]["max"][2]
                .as_f64()
                .is_some_and(|top| top - op.depth >= assembly.cutter().flute_length());
        let rolling_blank;
        let stock: &dyn StockView = match self.stock {
            Some(stock) => stock,
            None if op.pattern.prepared_posted_step().is_some()
                || ((self.seeds_rolling_stock || deep_face)
                    && link_options.stock.linking
                        == chipwise_camcore::link::StockLinking::Rolling) =>
            {
                rolling_blank = self
                    .job_stock()
                    .initial_query_view(env.stock.blank(), env.tolerance.total())
                    .map_err(|refusal| NextPlanError::Stock {
                        operation: operation.id().to_owned(),
                        refusal: Box::new(refusal),
                    })?;
                rolling_blank.as_ref()
            }
            None => &env.stock,
        };
        plan(chain::PlanInput {
            part: &env.part,
            fixtures: &fixtures,
            assembly: &assembly,
            machine,
            setup: &setup,
            tolerance: self.crest.map_or(env.tolerance, |crest| crest.tolerance),
            stock,
            link_options,
            cancellation: self.inputs.cancellation.clone(),
        })
    }
}

fn prepare_sweep(
    inputs: &JobInputs<'_>,
    operation: PlanOperation<'_>,
    path: &Toolpath,
) -> Result<Sweep, NextPlanError> {
    let invalid = |error| stock_error(operation.id(), error);
    if path.op.0 != operation.id() {
        return Err(invalid(format!(
            "Toolpath belongs to operation {}",
            path.op.0
        )));
    }
    let (env, library) = inputs
        .chain_geometry
        .environment(inputs.part, inputs.job, inputs.library)
        .map_err(invalid)?;
    let tool = environment::tool_with_stickout(library, operation.calculated(), &path.tool.0)
        .map_err(invalid)?;
    let assembly = assembly_for_machine(library, &tool, &env.machine).map_err(invalid)?;
    Ok(Sweep::new(env.stock.blank(), assembly, env.tolerance))
}

fn stock_error(operation: &str, error: String) -> NextPlanError {
    NextPlanError::Input {
        operation: operation.into(),
        message: format!(
            "Could not commit stock for this operation. {error}. Later operations use the last good stock."
        ),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod provider_evidence {
    use super::{
        Expect, NextPlanError, NextPlanInput, NextPlanner, NextRegistry, PlanChain,
        PlannedOperation, ProviderClaims, ProviderEvidence, spec,
    };
    use spec::{
        AxisMode::Fixed,
        ChartKind::{Plane, Tilted},
        Machine::{Xyz, XyzaTable},
        Strategy,
    };

    const OWN: ProviderClaims = ProviderClaims {
        provider: "own",
        claims: &[
            (Plane, Fixed, Xyz, Expect::Pass),
            (Tilted, Fixed, Xyz, Expect::RefuseCode("plan.index")),
        ],
    };
    const ATTACHED: ProviderClaims = ProviderClaims {
        provider: "attached",
        claims: &[(Tilted, Fixed, XyzaTable, Expect::Pass)],
    };

    /// A provider that declares nothing.
    struct Bare;

    impl NextPlanner for Bare {
        fn plan(
            &self,
            _: NextPlanInput<'_>,
            _: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            Err(NextPlanError::UnsupportedKind {
                kind: "bare".into(),
            })
        }
    }

    /// A provider that carries its own claims.
    struct Carries;

    impl NextPlanner for Carries {
        fn evidence(&self) -> Option<ProviderClaims> {
            Some(OWN)
        }

        fn plan(
            &self,
            _: NextPlanInput<'_>,
            _: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            Err(NextPlanError::UnsupportedKind {
                kind: "carries".into(),
            })
        }
    }

    /// A stand-in that also declares claims. Being the placeholder wins.
    struct StandIn;

    impl NextPlanner for StandIn {
        fn unclaimed(&self) -> super::Unclaimed {
            super::Unclaimed::PLACEHOLDER
        }

        fn evidence(&self) -> Option<ProviderClaims> {
            Some(OWN)
        }

        fn plan(
            &self,
            _: NextPlanInput<'_>,
            _: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            Err(NextPlanError::UnsupportedKind {
                kind: "stand-in".into(),
            })
        }
    }

    /// Each public registration path, by index, under one fixed identity.
    fn register(
        registry: &mut NextRegistry,
        path: usize,
        kind: &str,
        planner: impl NextPlanner + 'static,
    ) {
        match path {
            0 => registry.register(kind, planner),
            1 => registry.register_cacheable(kind, planner, "same identity"),
            2 => registry.register_operation_strategy(kind, planner, "same identity"),
            _ => registry.register_recorded_strategy(kind, planner, "same identity"),
        }
    }
    const PATHS: usize = 4;

    #[test]
    fn provider_evidence_of_builtins_is_the_named_library_strategy() {
        let registry = NextRegistry::with_builtin_strategies();
        let mut placeholders = Vec::new();
        for strategy in spec::specs() {
            let kind = strategy.native_kind.as_str();
            let evidence = registry.evidence(kind);
            match strategy.capabilities.library {
                Some(name) => {
                    let ProviderEvidence::Library(library) = evidence else {
                        panic!("{kind}: {evidence:?}");
                    };
                    assert_eq!(library.name(), name, "{kind}");
                    assert_eq!(evidence.claims(), library.claims(), "{kind}");
                    assert!(
                        evidence
                            .supported()
                            .eq(strategy.capabilities.supported.iter().copied()),
                        "{kind}"
                    );
                    for &(chart, axis, machine, expect) in library.claims() {
                        assert_eq!(evidence.lookup((chart, axis, machine)), Some(expect));
                    }
                }
                None => match evidence {
                    ProviderEvidence::Placeholder => placeholders.push(kind),
                    ProviderEvidence::Unobserved => {}
                    other => panic!("{kind} has no library strategy but {other:?}"),
                },
            }
            for ui in strategy.ui_kinds {
                assert_eq!(registry.evidence(ui.kind), evidence, "{}", ui.kind);
            }
        }
        assert_eq!(placeholders, ["roughing"]);
        assert!(registry.evidence("roughing").claims().is_empty());
        assert_eq!(registry.evidence("no_such_kind"), ProviderEvidence::Missing);
        let empty = NextRegistry::default();
        for strategy in spec::specs() {
            assert_eq!(
                empty.evidence(strategy.native_kind.as_str()),
                ProviderEvidence::Missing
            );
        }
    }

    #[test]
    fn provider_evidence_is_replaced_by_every_registration_path() {
        let facing = Strategy::Facing;
        for path in 0..PATHS {
            let mut registry = NextRegistry::with_builtin_strategies();
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Library(facing)
            );
            // A replacement inherits nothing from the built-in.
            register(&mut registry, path, "facing", Bare);
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Unobserved,
                "{path}"
            );
            registry.declare_evidence("facing", ATTACHED).unwrap();
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Declared(ATTACHED)
            );
            // The same planner and identity again is a new registration.
            register(&mut registry, path, "facing", Bare);
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Unobserved,
                "{path}"
            );
            // A provider's own claims arrive with it, and an attached
            // declaration lasts only until the next registration.
            register(&mut registry, path, "facing", Carries);
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Declared(OWN),
                "{path}"
            );
            registry.declare_evidence("facing", ATTACHED).unwrap();
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Declared(ATTACHED)
            );
            register(&mut registry, path, "facing", Carries);
            assert_eq!(
                registry.evidence("facing"),
                ProviderEvidence::Declared(OWN),
                "{path}"
            );
            // The placeholder is replaced the same way.
            register(&mut registry, path, "roughing", Bare);
            assert_eq!(
                registry.evidence("roughing"),
                ProviderEvidence::Unobserved,
                "{path}"
            );
            // Other kinds keep their own evidence.
            assert_eq!(
                registry.evidence("parallel_finish"),
                ProviderEvidence::Library(Strategy::Parallel)
            );
        }
    }

    #[test]
    fn provider_evidence_follows_aliases_to_their_operation() {
        for path in 0..PATHS {
            let mut registry = NextRegistry::with_builtin_strategies();
            let kinds: Vec<String> = registry.kinds().map(str::to_owned).collect();
            assert_eq!(
                registry.evidence("spot_drill"),
                ProviderEvidence::Library(Strategy::Holes)
            );
            register(&mut registry, path, "spot_drill", Carries);
            for kind in ["spot", "spot_drill"] {
                assert_eq!(
                    registry.evidence(kind),
                    ProviderEvidence::Declared(OWN),
                    "{kind}"
                );
                assert_eq!(
                    registry.planner(kind).unwrap().planner_type(),
                    std::any::type_name::<Carries>()
                );
            }
            registry.declare_evidence("spot", ATTACHED).unwrap();
            assert_eq!(
                registry.evidence("spot_drill"),
                ProviderEvidence::Declared(ATTACHED)
            );
            // Kinds sharing the library strategy are separate registrations.
            assert_eq!(
                registry.evidence("drilling"),
                ProviderEvidence::Library(Strategy::Holes)
            );
            assert!(registry.kinds().eq(kinds.iter().map(String::as_str)));
        }
        // Without the built-in kinds a name is only itself.
        let mut custom = NextRegistry::default();
        custom.register("spot_drill", Carries);
        assert_eq!(
            custom.evidence("spot_drill"),
            ProviderEvidence::Declared(OWN)
        );
        assert_eq!(custom.evidence("spot"), ProviderEvidence::Missing);
    }

    #[test]
    fn provider_evidence_declarations_need_a_planner_and_key_no_plans() {
        let mut registry = NextRegistry::with_builtin_strategies();
        let revision = registry.revision;
        for kind in ["roughing", "no_such_kind"] {
            assert!(matches!(
                registry.declare_evidence(kind, OWN),
                Err(NextPlanError::UnsupportedKind { .. })
            ));
        }
        assert_eq!(registry.evidence("roughing"), ProviderEvidence::Placeholder);
        registry.declare_evidence("facing", OWN).unwrap();
        assert_eq!(registry.revision, revision, "evidence keys no plan");
        registry.register("facing", Bare);
        assert_ne!(registry.revision, revision);
        let mut empty = NextRegistry::default();
        assert!(empty.declare_evidence("facing", OWN).is_err());
        assert_eq!(empty.evidence("facing"), ProviderEvidence::Missing);
    }

    /// The placeholder is known by its type, on any kind and registration
    /// path, and never becomes missing, unobserved or declared.
    #[test]
    fn provider_evidence_keeps_missing_placeholder_and_unobserved_apart() {
        use ProviderEvidence::{Declared, Missing, Placeholder, Unobserved};
        for path in 0..PATHS {
            for mut registry in [
                NextRegistry::default(),
                NextRegistry::with_builtin_strategies(),
            ] {
                let builtin = registry.uses_builtin_strategies();
                assert_eq!(registry.evidence("no_such_kind"), Missing);
                // A built-in registry resolves only its kinds and their
                // aliases; another name stays missing even once registered.
                let kinds = if builtin {
                    register(&mut registry, path, "no_such_kind", Bare);
                    assert_eq!(registry.evidence("no_such_kind"), Missing);
                    assert!(registry.declare_evidence("no_such_kind", OWN).is_err());
                    ["facing", "spot"]
                } else {
                    ["facing", "no_such_kind"]
                };
                for kind in kinds {
                    register(&mut registry, path, kind, spec::adaptive::Unavailable);
                    assert_eq!(registry.evidence(kind), Placeholder, "{kind} {path}");
                    assert!(registry.declare_evidence(kind, OWN).is_err());
                    assert_eq!(registry.evidence(kind), Placeholder, "{kind} {path}");
                    register(&mut registry, path, kind, StandIn);
                    assert_eq!(registry.evidence(kind), Placeholder, "{kind} {path}");
                    register(&mut registry, path, kind, Bare);
                    assert_eq!(registry.evidence(kind), Unobserved, "{kind} {path}");
                    registry.declare_evidence(kind, ATTACHED).unwrap();
                    assert_eq!(registry.evidence(kind), Declared(ATTACHED), "{kind} {path}");
                    register(&mut registry, path, kind, spec::adaptive::Unavailable);
                    assert_eq!(registry.evidence(kind), Placeholder, "{kind} {path}");
                    assert!(registry.evidence(kind).claims().is_empty());
                }
                assert_eq!(
                    registry.evidence("roughing"),
                    if builtin { Placeholder } else { Missing }
                );
                assert_eq!(registry.evidence("other_kind"), Missing);
            }
        }
    }
}

/// The application surface planners use a fixed axis, including when
/// indexed. A lift follows that same axis. No automatic re-indexing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blocked {
    Auto,
    Refuse,
    Trim,
    PullAway,
}

impl Blocked {
    fn responses(self, diameter: f64) -> Vec<CollisionResponse<'static>> {
        use CollisionResponse::{Fail, Lift, Trim};
        match self {
            Self::Auto | Self::Trim => vec![Trim],
            Self::Refuse => vec![Fail],
            Self::PullAway => vec![Lift { max: diameter }, Trim],
        }
    }
}

pub(crate) const fn wall_floor_clearance_mm() -> f64 {
    contour::bands::DEFAULT_FLOOR_CLEARANCE_MM
}

/// Whether this resolved contour gets its depths from modeled wall bands.
pub fn contour_is_wall_bounded(geometry: &Value) -> bool {
    contour::has_walls(geometry)
}

/// Whether the resolved contour can use radial material preparation.
pub fn contour_supports_radial_roughing(geometry: &Value, side: &Value, tolerance: f64) -> bool {
    contour::supports_radial_roughing(geometry, side, tolerance)
}
