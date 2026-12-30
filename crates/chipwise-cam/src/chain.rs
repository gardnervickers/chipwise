//! The app's plan, lower and post chain.
//!
//! The host supplies scene identity and execution services to the same
//! kernel used by the acceptance gate.

mod blend_stock;

#[doc(hidden)]
pub mod motion;

pub use chipwise_chain::{
    ChainError, ClearanceMemo, ControllerPost as PostInput, LowerOutput, LowerTool,
    post_program as post, post_with_blocks, xyz_setup_top,
};
use chipwise_chain::{ClearancePolicy, RunMode};

use std::{collections::BTreeMap, sync::Arc};

use chipwise_camcore::pipeline::{self, Linked, OpInput};
use chipwise_contact::{ClearanceScene, ContactBackend, ObstacleKind};
use chipwise_contact::{
    ToolPose,
    clearance::{LinearMove, SweepOptions, SweepStatus, swept_clearance_batch, swept_gouge_batch},
};
use chipwise_geom::{
    Point2, Point3, TriMesh, Unit3, Vec3,
    glam::DMat4,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_kinematics::{
    Joints, MachineModel, Setup, TcpMotion, TcpMove,
    lower::{LowerControl, OperationStore},
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::{AnalyticStock, StockBlank, StockSnapshot, StockView};
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use sha2::{Digest as _, Sha256};

use crate::engine::{NextPlanError, OperationExecution, PlannedOperation};

pub use chipwise_chain::{Draft, FixtureMesh, OperationStart, PlanInput, Planned};

pub fn clearance_scene<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    allowance: f64,
) -> Result<ClearanceScene<'scene>, chipwise_contact::ContactError> {
    clearance_scene_with_backend(part, fixtures, allowance, ContactBackend::default())
}

pub(crate) fn clearance_scene_with_backend<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    allowance: f64,
    backend: ContactBackend,
) -> Result<ClearanceScene<'scene>, chipwise_contact::ContactError> {
    let mut scene = ClearanceScene::with_backend(backend);
    scene.add_part("target", part, 0.0, allowance)?;
    for fixture in fixtures {
        scene.add_mesh(
            fixture.name,
            ObstacleKind::Fixture,
            fixture.mesh,
            fixture.clearance_mm,
        )?;
    }
    Ok(scene)
}

/// What the machine's own bodies must stay clear of in a setup: the part,
/// the fixtures and the stock, all at zero clearance. The stock is what the
/// setup starts from when earlier setups have cut it (#186), else the
/// original blank; either encloses all the stock the setup leaves. Each is
/// grown by its own error. A carried stock's smaller measured extents
/// replace original faces only after proving the discarded slabs empty.
pub fn machine_scene<'scene>(
    part: &'scene TriMesh,
    fixtures: &[FixtureMesh<'scene>],
    blank: &'scene AnalyticStock,
    entry: Option<&'scene dyn StockSnapshot>,
) -> Result<ClearanceScene<'scene>, String> {
    let mut scene = clearance_scene(part, fixtures, 0.0).map_err(|error| error.to_string())?;
    let carried = entry
        .map(|stock| -> Result<_, String> {
            let outer = chipwise_stockview::motion::machine_enclosure(stock)
                .ok_or("Cannot verify the entry stock enclosure.")?;
            let source = AnalyticStock::new(outer, blank.tolerance())
                .and_then(|stock| stock.owned_distance())
                .map_err(|error| error.to_string())?;
            Ok((source, stock.sampling_error()))
        })
        .transpose()?;
    match carried {
        Some((source, margin)) => {
            scene.add_source("entry stock", ObstacleKind::Stock, source, margin, 0.0)
        }
        // Without the carried stock, the blank encloses it.
        None => {
            let source = blank.distance_source().map_err(|error| error.to_string())?;
            let margin = match blank.blank() {
                StockBlank::Box(_) => 0.0,
                StockBlank::Cylinder { .. } => blank.tolerance(),
            };
            scene.add_source("original blank", ObstacleKind::Stock, source, margin, 0.0)
        }
    }
    .map_err(|error| error.to_string())?;
    Ok(scene)
}

/// Generate passes, resolve contact and axes, then link, validate and finish
/// with `start` through the gate's chain.
pub fn plan_and_link<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    start: Option<OperationStart>,
) -> Result<Planned<'scene>, NextPlanError> {
    chipwise_chain::plan_and_link(operation, input, start)
        .map_err(|failure| plan_error(operation, failure))
}

/// Plan and link a draft through the gate's chain. The app finishes it
/// once, on publish, when its spindle and coolant are known.
pub(crate) fn draft_and_link_with_backend<'scene>(
    operation: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    backend: ContactBackend,
    draft: Option<&chipwise_camcore::link::DraftObserver<'_>>,
) -> Result<Draft<'scene>, NextPlanError> {
    chipwise_chain::draft_and_link_observed(operation, input, backend, draft)
        .map_err(|failure| plan_error(operation, failure))
}

/// Preview the entire supplied stream, including the motion at each confirmed contact.
pub(crate) fn preview_prepared(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let (preview, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, _| pipeline::preview_prepared(op, env),
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        collisions: preview.collisions,
        collision_refusal: preview.first_refusal,
        audited: preview.audited,
        ..PlannedOperation::with_path(preview.path, operation.allowance)
    })
}

/// A pass-based preview still requires a complete route through the incoming stock.
pub(crate) fn preview_linked_cuts(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: false,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    let ((path, collisions), _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::preview_linked_cuts(op, env, linker, &options),
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        collisions,
        ..PlannedOperation::linked(path, operation.allowance)
    })
}

/// [preview_linked_cuts] for a chain whose pattern authorizes the removal it
/// cuts into the part, such as an engraved groove, in the same scene.
pub(crate) fn preview_authorized_cuts(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: false,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    let ((path, collisions), removal) = chipwise_chain::with_authorized_removal_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::preview_linked_cuts(op, env, linker, &options),
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        collisions,
        authorized_removal: removal,
        ..PlannedOperation::linked(path, operation.allowance)
    })
}

pub(crate) fn plan_roughing(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let enabled = input.link_options.transfers.chip_clearance;
    let work_from_part = DMat4::from_cols_array(&input.setup.work_from_part).transpose();
    let mut options = chipwise_chain::planning_options(&input.link_options);
    options.trim_setup_fixtures = true;
    let (planned, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let (path, resolved) = pipeline::resolve_and_link(op, env, linker, &options)?;
            let mut planned = PlannedOperation::linked(path, op.allowance);
            planned.fixture_leftovers = resolved.fixture_leftovers;
            planned.avoidance = resolved.avoidance;
            let deepest = resolved
                .passes
                .iter()
                .filter_map(|pass| {
                    let depth = pass.info.closed_cavity_depth_mm?;
                    Some((depth, pass.samples.last()?.tip))
                })
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((depth, station)) = deepest {
                let diameter = 2.0 * env.assembly.cutter().profile().max_radius();
                let retracts = planned
                    .path
                    .iter()
                    .flat_map(|path| &path.spans)
                    .filter_map(|span| match span {
                        Span::ConstantAxis { moves, .. } => Some(moves),
                        _ => None,
                    })
                    .flatten()
                    .filter(|motion| motion.kind == MoveKind::Retract && motion.tag.chip_clearance)
                    .count();
                planned.execution = Some(OperationExecution {
                    readouts: serde_json::json!({
                        "chipEvacuation": {
                            "depthMm": depth,
                            "depthToDiameter": depth / diameter,
                            "location": work_from_part.transform_point3(station).to_array().map(crate::plan::r),
                            "retracts": retracts,
                            "enabled": enabled,
                        }
                    }),
                    notes: Vec::new(),
                });
            }
            Ok(planned)
        },
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(planned)
}

/// Resolve and link once, preserving selection and fixture reports for the workbench.
pub(crate) fn plan_finishing(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
    trim_setup_fixtures: bool,
) -> Result<(Linked<Toolpath>, pipeline::ResolvedOperation), NextPlanError> {
    let prefix = input.link_options.runtime.entry_probe.is_some()
        && operation
            .chart
            .lift(Point2::ZERO, 0.0)
            .is_ok_and(|point| point.normal == Unit3::Z)
        && input.stock.boundary_within_bounds();
    let mut options = pipeline::PlanOptions {
        trim_setup_fixtures,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    options.local_stock_bounds |= prefix;
    chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::resolve_and_link(op, env, linker, &options),
    )
    .map(|(planned, _)| planned)
    .map_err(|failure| plan_error(operation, failure))
}

/// Plan and link as the standard chain does, letting the tool cut into the
/// part inside the pattern's own authorized removal, such as an engraved
/// groove. Returns the path, fixture leftovers and the removal granted.
pub(crate) fn plan_with_authorized_removal(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<
    (
        Linked<Toolpath>,
        Vec<String>,
        chipwise_geom::removal::RemovalVolumes,
    ),
    NextPlanError,
> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    chipwise_chain::with_authorized_removal_with_backend(
        operation,
        input,
        backend,
        |job, env, linker| pipeline::plan_with_fixture_leftovers(job, env, linker, &options),
    )
    .map(|((path, leftovers), removal)| (path, leftovers, removal))
    .map_err(|failure| plan_error(operation, failure))
}

/// Resolve and link once with the standard environment, keeping the
/// resolved record of fixture trims and collision avoidance.
pub(crate) fn plan_resolved(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<(Linked<Toolpath>, pipeline::ResolvedOperation), NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| pipeline::resolve_and_link(op, env, linker, &options),
    )
    .map(|(planned, _)| planned)
    .map_err(|failure| plan_error(operation, failure))
}

/// Resolve and link with the same finite authorizations for direct, retry,
/// and trimmed passes. Keep that exact set for subsequent verification.
pub(crate) fn plan_authorized(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
    draft: Option<&chipwise_camcore::link::DraftObserver<'_>>,
) -> Result<PlannedOperation, NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    let ((path, resolved), authorized_removal) =
        chipwise_chain::with_authorized_removal_with_backend(
            operation,
            input,
            backend,
            |op, env, linker| {
                let observed = draft.map(|report| linker.with_draft_geometry(report));
                pipeline::resolve_and_link(op, env, observed.as_ref().unwrap_or(linker), &options)
            },
        )
        .map_err(|failure| plan_error(operation, failure))?;
    Ok(PlannedOperation {
        authorized_removal,
        fixture_leftovers: resolved.fixture_leftovers,
        avoidance: resolved.avoidance,
        ..PlannedOperation::linked(path, operation.allowance)
    })
}

/// Leave out each stretch an obstacle blocks, as `operation`'s collision
/// response and the setup's fixture clipping do, and every cut that relies
/// on one, and link what is left in an order the kept cuts rely on. The
/// link options decide whether a piece the linker cannot reach is left out.
pub(crate) fn plan_carried(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = pipeline::PlanOptions {
        trim_setup_fixtures: true,
        ..chipwise_chain::planning_options(&input.link_options)
    };
    let (planned, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let (path, resolved) = pipeline::ResolvedOperation::carried(op, env, linker, &options)?;
            Ok(PlannedOperation {
                fixture_leftovers: resolved.fixture_leftovers,
                avoidance: resolved.avoidance,
                ..PlannedOperation::linked(path, op.allowance)
            })
        },
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(planned)
}

fn plan_error(operation: &OpInput<'_>, failure: chipwise_chain::Failure) -> NextPlanError {
    if let Some(source) = failure.plan_error {
        NextPlanError::Pipeline {
            linear_lead_proven: false,
            source,
            stage: format!("{:?}", failure.stage),
            message: failure.detail,
        }
    } else {
        NextPlanError::Strategy {
            operation: operation.op.0.clone(),
            stage: format!("{:?}", failure.stage),
            location: None,
            message: failure.detail,
        }
    }
}

pub struct LowerInput<'a> {
    pub paths: &'a [Toolpath],
    pub machine: &'a MachineModel,
    pub setup: &'a Setup,
    pub tolerance: ToleranceBudget,
    pub scene: &'a ClearanceScene<'a>,
    pub stock: &'a dyn StockView,
    pub tools: &'a BTreeMap<String, LowerTool<'a>>,
    /// Earlier clearance answers, with what `scene` and `stock` were built
    /// from. With it, a reposition asked about before is not checked again;
    /// the lowering comes out the same either way.
    pub remember: Option<(&'a ClearanceMemo, &'a BlendScene<'a>)>,
}

/// Carry state across operations. Each reposition must clear all used tools.
pub fn lower(input: LowerInput<'_>, control: &LowerControl<'_>) -> Result<LowerOutput, ChainError> {
    lower_program(
        input,
        control,
        ClearancePolicy::AllTools,
        RunMode::Checked(None),
    )
}

/// Lower a rotary setup using the operation's physical index, active
/// assembly, and material present at its boundary.
pub fn lower_indexed(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
) -> Result<LowerOutput, ChainError> {
    lower_program(
        input,
        control,
        ClearancePolicy::Indexed {
            indexes,
            incoming: stock,
        },
        RunMode::Checked(None),
    )
}

/// Lower a path with diagnosed contacts for playback on its canonical clock.
pub fn lower_collision_preview(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
) -> Result<LowerOutput, ChainError> {
    let indexed = clearance_policy(indexes, stock);
    lower_program(input, control, indexed, RunMode::CollisionPreview)
}

/// [lower] or [lower_indexed], taking each operation's lowering from
/// `store` when it holds one for the same inputs. Collision preview can
/// retry the entire program without machine bodies and uses
/// [lower_collision_preview].
pub fn lower_operations(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    indexes: &BTreeMap<String, Joints>,
    stock: &BTreeMap<String, Arc<dyn StockSnapshot>>,
    store: &dyn OperationStore,
) -> Result<LowerOutput, ChainError> {
    lower_program(
        input,
        control,
        clearance_policy(indexes, stock),
        RunMode::Checked(Some(store)),
    )
}

fn clearance_policy<'a>(
    indexes: &'a BTreeMap<String, Joints>,
    incoming: &'a BTreeMap<String, Arc<dyn StockSnapshot>>,
) -> ClearancePolicy<'a> {
    if indexes.is_empty() {
        ClearancePolicy::AllTools
    } else {
        ClearancePolicy::Indexed { indexes, incoming }
    }
}

fn lower_program(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    policy: ClearancePolicy<'_>,
    mode: RunMode<'_>,
) -> Result<LowerOutput, ChainError> {
    let scene = input
        .remember
        .and_then(|(memo, scene)| Some((memo, scene.identity()?)));
    chipwise_chain::lower_program(
        chipwise_chain::LowerInput {
            paths: input.paths,
            machine: input.machine,
            setup: input.setup,
            tolerance: input.tolerance,
            scene: input.scene,
            stock: input.stock,
            tools: input.tools,
        },
        control,
        policy,
        mode,
        scene,
    )
}

/// Jerk-limited seconds for each lowered move as the controller would run
/// the post: G64 P from the certified per-operation caps on cut runs and
/// exact path elsewhere. `None` when the profile has no jerk limit.
pub fn controller_times(
    lowering: &LowerOutput,
    dialect: &dyn tcp::Dialect,
    options: &tcp::Options,
) -> Result<Option<chipwise_kinematics::jerk_time::MoveTimes>, String> {
    let request = tcp::Request {
        lowered: &lowering.lowered,
        machine: &lowering.machine,
        setup: lowering.setup(),
        tools: &BTreeMap::new(),
        operation_names: &BTreeMap::new(),
        work_offset: WorkOffset::G54,
        header_comments: &[],
        lowering_options: Some(lowering.options()),
    };
    let blends = tcp::controller_blend_mm(&request, dialect, options);
    chipwise_kinematics::jerk_time::move_times(
        &lowering.lowered,
        &lowering.machine,
        |i| blends.get(i).copied().unwrap_or(0.0),
        |_| false,
    )
    .map_err(|error| error.to_string())
}

/// Whether the post leaves corner blending to the controller's own mode.
pub fn controller_blends(options: &tcp::Options) -> bool {
    !matches!(
        options.path_mode,
        Some(chipwise_post::PathMode::Exact | chipwise_post::PathMode::Blend)
    )
}

/// Record that no operation's controller blending could be checked.
pub fn leave_blending_unchecked(paths: &[Toolpath], options: &mut tcp::Options, reason: &str) {
    options
        .unchecked_blends
        .extend(paths.iter().map(|path| tcp::UncheckedBlend {
            operation: path.op.0.clone(),
            at: None,
            reason: reason.into(),
        }));
}

/// Record every operation unchecked where the post leaves corner rounding
/// to the controller of a machine with rotaries: the controller rounds
/// turning moves too, which are not swept. Whether it did.
pub fn leave_rotary_rounding_unchecked(
    machine: &MachineModel,
    paths: &[Toolpath],
    options: &mut tcp::Options,
) -> bool {
    let unchecked = controller_blends(options) && !machine.rotaries().is_empty();
    if unchecked {
        leave_blending_unchecked(
            paths,
            options,
            "rotary moves are not swept with corner rounding",
        );
    }
    unchecked
}

/// What a setup's blending is certified against, as the values it is made
/// from: the part with the setup's allowance, the fixtures, and the authored
/// blank. [certify_blending_in] builds its scene from these and from nothing
/// else, so a hash of them names the scene.
pub struct BlendScene<'a> {
    pub part: &'a TriMesh,
    pub fixtures: &'a [FixtureMesh<'a>],
    /// Largest allowance left on the part by the setup's operations.
    pub allowance: f64,
    pub blank: StockBlank,
    /// Tolerance the blank's boundary is built to.
    pub blank_tolerance: f64,
}

type Digest = [u8; 16];

fn digest(hash: Sha256) -> Digest {
    let mut out = Digest::default();
    out.copy_from_slice(&hash.finalize()[..16]);
    out
}

fn hash_mesh(hash: &mut Sha256, mesh: &TriMesh) {
    hash.update((mesh.vertices().len() as u64).to_le_bytes());
    for vertex in mesh.vertices() {
        for value in [vertex.x, vertex.y, vertex.z] {
            hash.update(value.to_bits().to_le_bytes());
        }
    }
    hash.update((mesh.triangles().len() as u64).to_le_bytes());
    for triangle in mesh.triangles() {
        for index in triangle {
            hash.update(index.to_le_bytes());
        }
    }
}

impl BlendScene<'_> {
    /// Names everything [certify_blending_in] builds its scene from. `None`
    /// when the blank cannot be written down, and then nothing is
    /// remembered.
    fn identity(&self) -> Option<Digest> {
        let mut hash = Sha256::new();
        hash_mesh(&mut hash, self.part);
        hash.update(self.allowance.to_bits().to_le_bytes());
        hash.update((self.fixtures.len() as u64).to_le_bytes());
        for fixture in self.fixtures {
            hash.update((fixture.name.len() as u64).to_le_bytes());
            hash.update(fixture.name.as_bytes());
            hash_mesh(&mut hash, fixture.mesh);
            hash.update(fixture.clearance_mm.to_bits().to_le_bytes());
        }
        hash.update(serde_json::to_vec(&self.blank).ok()?);
        hash.update(self.blank_tolerance.to_bits().to_le_bytes());
        Some(digest(hash))
    }
}

#[derive(Clone, Copy)]
enum BlendCheck {
    Clear,
    Blocked(usize),
    Stock(usize),
}

/// Whether an operation's moves were swept clear for blending, kept by what
/// was asked of the original blank. A blocked stock interval can only
/// improve with a fresh proof against the actual clipped prefix.
///
/// That answer depends only on the scene, the tool assembly, the
/// operation's blend-candidate moves, each by its tips and the tool axis its
/// rotaries give, and the three numbers the sweeps
/// are run with. The key is a hash of exactly those, so an answer taken
/// from the memo is the answer certifying again would give. It holds no
/// reference to a job or a plan and can be shared by every setup posted in
/// a process.
#[derive(Default)]
pub struct BlendMemo {
    answers: std::sync::Mutex<std::collections::HashMap<Digest, BlendCheck>>,
    reused: std::sync::atomic::AtomicUsize,
    certified: std::sync::atomic::AtomicUsize,
}

impl BlendMemo {
    /// Past this many answers the memo starts again from empty.
    const LIMIT: usize = 1 << 16;

    /// Operations answered from the memo, and operations swept, since it
    /// was made.
    pub fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        (
            self.reused.load(Ordering::Relaxed),
            self.certified.load(Ordering::Relaxed),
        )
    }

    /// The first blocked interval, before considering earlier cuts.
    fn answer(&self, key: Digest, sweep: impl FnOnce() -> BlendCheck) -> BlendCheck {
        use std::sync::atomic::Ordering;
        if let Some(&known) = self.answers.lock().expect("blend memo").get(&key) {
            self.reused.fetch_add(1, Ordering::Relaxed);
            return known;
        }
        let clear = sweep();
        self.certified.fetch_add(1, Ordering::Relaxed);
        let mut answers = self.answers.lock().expect("blend memo");
        if answers.len() >= Self::LIMIT {
            answers.clear();
        }
        answers.insert(key, clear);
        clear
    }
}

/// [certify_blending] against a scene built here from `scene`'s values.
/// With a `memo`, an operation whose moves, tool and scene it has already
/// answered clear is not swept again. A bounded corner that needs
/// preceding cuts is rechecked in its current history on every call.
pub fn certify_blending_in(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    scene: &BlendScene<'_>,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
    memo: Option<&BlendMemo>,
) {
    // The blank outlives the scene that borrows it.
    let blank = AnalyticStock::new(scene.blank, scene.blank_tolerance);
    let clearance = clearance_scene(scene.part, scene.fixtures, scene.allowance);
    let (Ok(blank), Ok(clearance)) = (&blank, clearance) else {
        if controller_blends(options) {
            leave_blending_unchecked(paths, options, "the setup's scene cannot be built");
        } else {
            options.path_mode = Some(chipwise_post::PathMode::Exact);
        }
        return;
    };
    let memo = memo.and_then(|memo| Some((memo, scene.identity()?)));
    certify(lowering, paths, clearance, blank, tools, options, memo);
}

/// Bound per-operation blending against the setup's clearance scene.
/// The caller includes the original stock as a non-cutting assembly obstacle.
///
/// With [PathMode::Blend](chipwise_post::PathMode::Blend), each operation's
/// G64 P cap is certified on its cut runs, or zero. Only moves that hold
/// every rotary are candidates ([tcp::blend_candidate]), each swept at the
/// tool axis the machine's kinematics give for its rotaries, whatever their
/// count. When the post sets no path mode on a machine with rotaries, every
/// operation is recorded unchecked, as the controller rounds turns too.
/// Otherwise, with no path mode, the machine profile's controller blend
/// rounds every corner between an operation's lines and rapids: the chord
/// across each corner is swept, and an operation with a corner that cannot
/// be shown clear is recorded in [tcp::Options::unchecked_blends].
pub fn certify_blending<'scene>(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    scene: ClearanceScene<'scene>,
    stock: &'scene dyn StockView,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
) {
    certify(lowering, paths, scene, stock, tools, options, None);
}

fn certify<'scene>(
    lowering: &LowerOutput,
    paths: &[Toolpath],
    mut scene: ClearanceScene<'scene>,
    stock: &'scene dyn StockView,
    tools: &BTreeMap<String, LowerTool<'_>>,
    options: &mut tcp::Options,
    memo: Option<(&BlendMemo, Digest)>,
) {
    let controller = controller_blends(options);
    if leave_rotary_rounding_unchecked(&lowering.machine, paths, options) {
        return;
    }
    let scene_ready = if lowering.machine.bodies().is_empty() {
        stock
            .distance_source()
            .map_err(|_| "the stock boundary is unavailable for the corner sweep")
            .and_then(|source| {
                scene
                    .add_source("original blank", ObstacleKind::Stock, source, 0.0, 0.0)
                    .map_err(|_| "the stock cannot be added to the corner sweep scene")
            })
    } else {
        Err("corner sweeps do not include the configured machine bodies")
    };
    let kinematics = match scene_ready.and_then(|()| {
        lowering
            .machine
            .kinematics(lowering.setup())
            .map_err(|_| "the setup kinematics are unavailable for the corner sweep")
    }) {
        Ok(kinematics) => kinematics,
        Err(reason) => {
            if controller {
                leave_blending_unchecked(paths, options, reason);
            } else {
                options.path_mode = Some(chipwise_post::PathMode::Exact);
            }
            return;
        }
    };
    // The tool axis the physical rotaries give, in the part frame like the
    // tip and the scene. Candidates hold their rotaries, so a move sweeps
    // at one axis, which the memo key names along with the tips.
    let axis = |joints: Joints| {
        let mut rotaries = [0.0; 6];
        rotaries[3..].copy_from_slice(&joints[3..]);
        Unit3::new(Vec3::from_array(kinematics.forward(rotaries).axis))
    };
    // A controller rounds a corner only as wide as holding the feed needs,
    // v² / a with its acceleration, and a bare G64 no further than half of
    // either block.
    let machine = lowering.machine.machine();
    let acceleration = lowering
        .machine
        .linear()
        .iter()
        .filter_map(|joint| joint.max_acceleration)
        .fold(f64::INFINITY, f64::min);
    let speed_radius = |motion: &TcpMove| {
        let mm_min = match motion.feed {
            chipwise_toolpath::Feed::Rapid => machine.max_rapid_mm_min.unwrap_or(f64::INFINITY),
            chipwise_toolpath::Feed::PerMinute(feed) => feed.min(machine.max_feed_mm_min),
            chipwise_toolpath::Feed::PerRevolution(feed) => {
                (feed * motion.spindle_rpm.unwrap_or(0.)).min(machine.max_feed_mm_min)
            }
        };
        (mm_min / 60.).powi(2) / acceleration
    };
    let controller_mm = lowering
        .machine
        .machine()
        .controller_blend_mm()
        .unwrap_or(f64::INFINITY);
    let mut target = ClearanceScene::with_backend(scene.backend());
    for part in scene
        .obstacles()
        .filter(|body| body.kind == ObstacleKind::Part)
    {
        target
            .add_source(part.name, part.kind, part.source, 0.0, 0.0)
            .expect("zero clearance and allowance are valid for the target");
    }
    let budget = lowering.options().tolerance;
    let rounding_mm = budget.share(ToleranceStage::Post) * 0.5;
    let cap = options.blend_tolerance_mm.unwrap_or(0.01);
    let mut runs = vec![Vec::new(); lowering.lowered.ops.len()];
    let mut ordered = true;
    let mut previous_op = 0;
    for motion in lowering.lowered.moves() {
        // The grouping below must never turn a later cut into a predecessor.
        ordered &= motion.op >= previous_op;
        previous_op = motion.op;
        // Keep intervening arcs and other blocks as boundaries.
        let candidate = if controller {
            matches!(motion.motion, TcpMotion::Arc { .. }) || motion.from[..3] != motion.to[..3]
        } else {
            tcp::blend_candidate(motion)
        };
        if candidate {
            runs[motion.op].push(motion);
        }
    }
    let bounded = controller && controller_mm.is_finite() && ordered;
    let top = bounded
        .then(|| stock.continuous_stock())
        .flatten()
        .map_or(f64::INFINITY, |prefix| prefix.bounds().max[2]);
    let eligible = if bounded {
        blend_stock::eligible(&lowering.lowered, paths)
    } else {
        vec![false; paths.len()]
    };
    let assemblies: Vec<_> = paths
        .iter()
        .zip(eligible)
        .map(|(p, allow)| (tools[&p.tool.0].assembly, allow))
        .collect();
    let mut history = blend_stock::History::new(
        stock,
        &runs,
        &assemblies,
        controller_mm,
        budget.share(ToleranceStage::Post),
    );
    for (op, (path, moves)) in paths.iter().zip(&runs).enumerate() {
        // The controller rounds an operation that needs exact path too, since
        // the post no longer sets G61 for it.
        if (!controller && options.exact_operations.contains(&path.op.0)) || moves.is_empty() {
            continue;
        }
        let blend_mm = if controller {
            controller_mm
        } else {
            let extra_stage_use: f64 = ToleranceStage::ALL
                .into_iter()
                .filter(|&stage| stage != ToleranceStage::Post)
                .map(|stage| (path.tolerance.used(stage) - budget.share(stage)).max(0.0))
                .sum();
            tcp::blend_tolerance_mm(budget, cap.min(rounding_mm - extra_stage_use))
        };
        // A G64 P cap is swept along whole cut moves with the rounding as
        // margin. The controller's rounding is swept where it happens: the
        // chord across each corner, its deepest cut-in. The chord starts and
        // ends on the programmed path, which may touch a finished face, so it
        // needs no margin; the replay checks the posted coordinates.
        let (swept, corners): (Vec<[Joints; 2]>, Vec<usize>) = if controller {
            moves
                .windows(2)
                .enumerate()
                .filter_map(|(index, pair)| {
                    Some((
                        corner_chord(pair[0], pair[1], blend_mm, speed_radius)?,
                        index,
                    ))
                })
                .unzip()
        } else {
            (
                moves
                    .iter()
                    .map(|motion| [motion.from, motion.to])
                    .collect(),
                Vec::new(),
            )
        };
        let margin = if controller {
            0.0
        } else {
            blend_mm + rounding_mm
        };
        let mesh_share = budget
            .share(ToleranceStage::Tessellation)
            .max(path.tolerance.used(ToleranceStage::Tessellation));
        let mesh_tolerance = budget.total() - mesh_share;
        let assembly = tools[&path.tool.0].assembly;
        let pose = |joints: Joints| {
            Some(ToolPose {
                tip: Point3::new(joints[0], joints[1], joints[2]),
                axis: axis(joints)?,
            })
        };
        let contact_tolerance = budget.share(ToleranceStage::Contact).min(0.003);
        // Only the two cutting blocks or an entirely contained fed
        // transition can authorize new cutter contact. Never a rapid.
        let cutting = |i: usize| match corners.get(i) {
            Some(&first) => {
                let (a, b) = (moves[first], moves[first + 1]);
                let fed_cut = |m: &TcpMove| {
                    m.semantic.is_cutting()
                        && m.motion == TcpMotion::Linear
                        && m.tip_feed_mm_min()
                            .is_some_and(|feed| feed.is_finite() && feed > 0.)
                };
                (fed_cut(a) && fed_cut(b))
                    || (bounded
                        && assemblies[op].1
                        && axis(a.to).is_some_and(|axis| {
                            blend_stock::cut_transition(a, b, assembly, axis, top)
                        }))
            }
            None => moves[i].semantic.is_cutting(),
        };
        // Everything the sweeps below read, and nothing else: each pose by
        // its tip and the axis it is swept at.
        let key = memo.and_then(|(_, scene)| {
            let assembly = serde_json::to_vec(assembly).ok()?;
            let mut hash = Sha256::new();
            hash.update(scene);
            hash.update((assembly.len() as u64).to_le_bytes());
            hash.update(&assembly);
            for value in [contact_tolerance, margin, mesh_tolerance] {
                hash.update(value.to_bits().to_le_bytes());
            }
            hash.update((swept.len() as u64).to_le_bytes());
            hash.update((corners.len() as u64).to_le_bytes());
            let mut point = |joints: &Joints| {
                let axis = axis(*joints).map(|axis| axis.get().to_array());
                hash.update([u8::from(axis.is_some())]);
                for value in joints[..3].iter().chain(axis.iter().flatten()) {
                    hash.update(value.to_bits().to_le_bytes());
                }
            };
            for [from, to] in &swept {
                point(from);
                point(to);
            }
            // Equal chords can span different programmed legs. Their
            // clearance decides whether a blocked chord is due to rounding.
            for &first in &corners {
                for joints in [moves[first].from, moves[first].to, moves[first + 1].to] {
                    point(&joints);
                }
            }
            for i in 0..swept.len() {
                hash.update([cutting(i) as u8]);
            }
            Some(digest(hash))
        });
        let sweep = |segments: &[[Joints; 2]]| -> Option<Vec<bool>> {
            let curves = segments
                .iter()
                .map(|[from, to]| LinearMove::new(pose(*from)?, pose(*to)?, assembly).ok())
                .collect::<Option<Vec<_>>>()?;
            let clearance = swept_clearance_batch(
                &scene,
                assembly,
                &curves,
                SweepOptions {
                    tolerance: contact_tolerance,
                    required_margin: margin,
                    ..SweepOptions::default()
                },
            );
            let gouge = swept_gouge_batch(
                &target,
                assembly,
                &curves,
                SweepOptions {
                    tolerance: mesh_tolerance,
                    required_margin: margin,
                    ..SweepOptions::default()
                },
            );
            Some(
                clearance
                    .into_iter()
                    .zip(gouge)
                    .map(|(clearance, gouge)| {
                        clearance.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                            && gouge.is_ok_and(|report| matches!(report.status, SweepStatus::Clear))
                    })
                    .collect(),
            )
        };
        // A corner's chord is blocked only where both of its programmed legs
        // sweep clear: otherwise the doubt is the path's own, which the
        // replay checks, and not the rounding's.
        let rounding_blocks = |index: usize| {
            let Some(&first) = corners.get(index) else {
                return true;
            };
            let legs = [moves[first], moves[first + 1]].map(|motion| [motion.from, motion.to]);
            sweep(&legs).is_some_and(|clear| clear.iter().all(|&clear| clear))
        };
        // The first swept segment that could reach the part or stock.
        let first_stock = |start: usize, mut prior: Option<&mut blend_stock::History<'_>>| {
            use chipwise_stockview::{
                motion::StockMotion,
                proof::{Budget, Clearance},
            };
            let Ok(blank) = StockMotion::new(stock, assembly) else {
                return Some(start);
            };
            let mut proof = Budget::new(32_000_000, 32 * 1024 * 1024, &|| false);
            for (i, &[from, to]) in swept.iter().enumerate().skip(start) {
                let Some((a, b)) = pose(from).zip(pose(to)) else {
                    return Some(i);
                };
                if a.axis != b.axis {
                    return Some(i);
                }
                let mut clear = |stock: &StockMotion| {
                    matches!(
                        stock.fixed(a.tip, b.tip, a.axis, cutting(i), margin, &mut proof),
                        Ok(Clearance::Clear)
                    )
                };
                if !clear(&blank)
                    && !prior
                        .as_deref_mut()
                        .and_then(|history| {
                            history.before((op, *corners.get(i)?), a.axis, speed_radius)
                        })
                        .is_some_and(clear)
                {
                    // An unresolved stock sweep cannot be attributed to
                    // the programmed legs to waive the rounding check.
                    return Some(i);
                }
            }
            None
        };
        // An earlier fixture or part failure takes precedence over a
        // later stock witness. A retry starts at the first stock hit.
        let test = |start: usize, prior: Option<&mut blend_stock::History<'_>>| {
            let stock_hit = first_stock(start, prior);
            let obstacle = swept[start..stock_hit.unwrap_or(swept.len())]
                .chunks(256)
                .enumerate()
                .find_map(|(chunk_index, chunk)| {
                    let Some(clear) = sweep(chunk) else {
                        return Some(start + chunk_index * 256);
                    };
                    clear
                        .iter()
                        .enumerate()
                        .map(|(index, &clear)| (start + chunk_index * 256 + index, clear))
                        .find(|&(index, clear)| !clear && (!controller || rounding_blocks(index)))
                        .map(|(index, _)| index)
                });
            match (obstacle, stock_hit) {
                (Some(i), _) => BlendCheck::Blocked(i),
                (None, Some(i)) => BlendCheck::Stock(i),
                (None, None) => BlendCheck::Clear,
            }
        };
        let checked = blend_mm > 0.0 && mesh_tolerance > margin;
        let mut check = if checked {
            match memo.zip(key) {
                Some(((memo, _), key)) => memo.answer(key, || test(0, None)),
                None => test(0, None),
            }
        } else {
            BlendCheck::Blocked(0)
        };
        if bounded && let BlendCheck::Stock(i) = check {
            check = test(i, Some(&mut history));
        }
        let blocked = match check {
            BlendCheck::Blocked(i) | BlendCheck::Stock(i) => Some(i),
            BlendCheck::Clear => None,
        };
        if controller {
            if let Some(index) = blocked {
                // The corner, midway along its chord.
                let at = swept
                    .get(index)
                    .filter(|_| checked)
                    .map(|[from, to]| std::array::from_fn(|axis| from[axis].midpoint(to[axis])));
                let reason = if blend_mm.is_finite() {
                    format!(
                        "rounding a corner by up to {blend_mm} mm could reach the part or stock"
                    )
                } else {
                    "rounding a corner without a path tolerance could reach the part or stock"
                        .to_owned()
                };
                options.unchecked_blends.push(tcp::UncheckedBlend {
                    operation: path.op.0.clone(),
                    at,
                    reason,
                });
            }
        } else {
            options.operation_blend_caps_mm.insert(
                path.op.0.clone(),
                if blocked.is_none() { blend_mm } else { 0.0 },
            );
        }
    }
}

/// The chord a controller cuts across the corner where `before` meets
/// `after`, rounding it by at most `deviation_mm` and by no more than half of
/// either block, like the cycle-time model. `None` where the blocks do not
/// meet, run straight on or reverse, since those corners are not rounded.
/// `speed_radius` bounds the fillet as the controller's speed does: it rounds
/// no tighter than the slower block's feed needs at its acceleration, and no
/// wider either.
fn corner_chord(
    before: &TcpMove,
    after: &TcpMove,
    deviation_mm: f64,
    speed_radius: impl Fn(&TcpMove) -> f64,
) -> Option<[Joints; 2]> {
    if before.to != after.from
        || matches!(before.motion, TcpMotion::Arc { .. })
        || matches!(after.motion, TcpMotion::Arc { .. })
        || before.from[..3] == before.to[..3]
        || after.from[..3] == after.to[..3]
    {
        return None;
    }
    let point = |joints: Joints| Vec3::new(joints[0], joints[1], joints[2]);
    let corner = point(before.to);
    let incoming = corner - point(before.from);
    let outgoing = point(after.to) - corner;
    let (before_mm, after_mm) = (incoming.length(), outgoing.length());
    let cosine = incoming
        .normalize_or_zero()
        .dot(outgoing.normalize_or_zero());
    if !(-1.0 + 1e-9..1.0 - 1e-9).contains(&cosine) {
        return None;
    }
    let sin_half = ((1.0 - cosine) / 2.0).sqrt();
    let cos_half = ((1.0 + cosine) / 2.0).sqrt();
    // A tangent fillet of radius r misses the corner by r (sec(turn / 2) - 1)
    // and leaves each block r tan(turn / 2) from it.
    let radius = (deviation_mm * cos_half * (1.0 + cos_half) / sin_half.powi(2))
        .min(speed_radius(before).min(speed_radius(after)));
    let setback = (radius * sin_half / cos_half).min(0.5 * before_mm.min(after_mm));
    let at = |position: Vec3| {
        let mut joints = before.to;
        joints[..3].copy_from_slice(&position.to_array());
        joints
    };
    Some([
        at(corner - incoming / before_mm * setback),
        at(corner + outgoing / after_mm * setback),
    ])
}

/// Plan rotary roughing, merging runs of samples that lie on a line within
/// the fitting budget before linking. Contact sampling resolves each ring
/// at micron steps where a flat cutter's rim rides the part; the merged
/// chords stay within the fitting share of the tolerance, which is the
/// stage for arc fitting and smoothing, so linking, stock commits and the
/// posted program handle a fraction of the moves.
pub(crate) fn plan_rotary_rough(
    operation: &OpInput<'_>,
    input: PlanInput<'_, '_>,
    backend: ContactBackend,
) -> Result<PlannedOperation, NextPlanError> {
    let options = chipwise_chain::planning_options(&input.link_options);
    let (planned, _) = chipwise_chain::with_planning_environment_with_backend(
        operation,
        input,
        backend,
        |op, env, linker| {
            let (mut passes, mut resolved) = pipeline::CheckedPasses::resolve(op, env, &options)?;
            let fitting = env.tolerance.share(ToleranceStage::Fitting)
                - resolved.tolerance.used(ToleranceStage::Fitting);
            let gauge = env.assembly.reach().max(1.0);
            if fitting > 0.0 {
                // Only the merged chords are new; linking sweeps just them.
                for index in 0..passes.len() {
                    if let Some(keep) = merge_collinear(&passes.as_slice()[index], fitting, gauge) {
                        passes.keep_samples(index, &keep);
                    }
                }
                resolved
                    .tolerance
                    .record(
                        ToleranceStage::Fitting,
                        env.tolerance.share(ToleranceStage::Fitting),
                    )
                    .map_err(|error| {
                        chipwise_camcore::pipeline::PlanError::new(
                            &op.op,
                            chipwise_camcore::pipeline::Stage::Linking,
                            None,
                            chipwise_camcore::pipeline::PlanErrorKind::ToleranceNotAchievable,
                            error.to_string(),
                        )
                    })?;
            }
            let path = passes.link(op, env, linker, resolved.tolerance)?;
            let mut planned = PlannedOperation::linked(path, op.allowance);
            planned.fixture_leftovers = resolved.fixture_leftovers;
            planned.avoidance = resolved.avoidance;
            Ok(planned)
        },
    )
    .map_err(|failure| plan_error(operation, failure))?;
    Ok(planned)
}

/// Largest run of samples merged into one chord, which bounds the work.
const MERGE_WINDOW: usize = 256;

/// The samples left when the interior samples of runs that a single chord
/// follows within `tolerance` mm at the tip and, for the axis, at `gauge` mm
/// up the tool are dropped, or `None` when none is. A run shares one move
/// kind, feed and tag and stays on contact; a pass with explicit curves is
/// left as it is.
fn merge_collinear(
    pass: &pipeline::ResolvedPass,
    tolerance: f64,
    gauge: f64,
) -> Option<Vec<usize>> {
    let samples = &pass.samples;
    let n = samples.len();
    let parallel = |len: usize| len == 0 || len == n;
    if n < 3
        || !pass.curves.is_empty()
        || !parallel(pass.axis_decisions.len())
        || !parallel(pass.off_contact.len())
        || pass.guide_parameters.as_ref().is_some_and(|g| g.len() != n)
    {
        return None;
    }
    let lifted = |i: usize| pass.off_contact.get(i).is_some_and(Option::is_some);
    let same = |a: usize, b: usize| {
        samples[a].kind == samples[b].kind
            && samples[a].feed == samples[b].feed
            && samples[a].tag == samples[b].tag
    };
    let fits = |a: usize, j: usize| {
        let (from, to) = (&samples[a], &samples[j]);
        let chord = to.tip - from.tip;
        let length = chord.length();
        let angle = from.axis.get().angle_between(to.axis.get());
        if length <= 0.0 || angle > std::f64::consts::FRAC_PI_2 {
            return false;
        }
        (a + 1..j).all(|k| {
            let at = samples[k].tip;
            let t = ((at - from.tip).dot(chord) / (length * length)).clamp(0.0, 1.0);
            let off = at.distance(from.tip + chord * t);
            let axis = from.axis.get().lerp(to.axis.get(), t).normalize_or_zero();
            let tilt = axis.angle_between(samples[k].axis.get());
            off <= tolerance && tilt * gauge <= tolerance
        })
    };
    let mut keep = vec![0];
    let mut anchor = 0;
    let mut end = 1;
    while end < n {
        let next = end + 1;
        let extend = next < n
            && next - anchor <= MERGE_WINDOW
            && same(end, next)
            && !lifted(end)
            && !lifted(next)
            && fits(anchor, next);
        if extend {
            end = next;
        } else {
            keep.push(end);
            anchor = end;
            end += 1;
        }
    }
    (keep.len() < n).then_some(keep)
}

#[cfg(test)]
mod machine_scene_tests {
    use chipwise_geom::{Aabb3, Point3};
    use chipwise_stockview::{AnalyticStock, StockBlank};

    use super::machine_scene;

    /// From #154: the machine bodies clear the original blank. A round
    /// blank's tessellated boundary sits inside the true cylinder, so it is
    /// held at its tessellation error; a box is exact.
    #[test]
    fn a_round_blank_is_grown_by_its_tessellation_error() {
        let part =
            crate::engine::environment::box_mesh(Point3::new(0., 0., 0.), Point3::new(1., 1., 1.))
                .unwrap();
        let clearance = |blank: StockBlank| {
            let stock = AnalyticStock::new(blank, 0.05).unwrap();
            let scene = machine_scene(&part, &[], &stock, None).unwrap();
            scene
                .obstacles()
                .find(|obstacle| obstacle.name == "original blank")
                .unwrap()
                .required_clearance
        };
        let boxed = clearance(StockBlank::Box(Aabb3 {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        }));
        let round = clearance(StockBlank::Cylinder {
            start: Point3::new(-1., 0.5, 0.5),
            end: Point3::new(2., 0.5, 0.5),
            radius: 2.,
        });
        assert_eq!(boxed, 0.0);
        assert!((round - 0.05).abs() < 1e-12, "{round}");
    }

    /// From #186: once earlier setups have cut the stock, the machine bodies
    /// clear the stock the setup starts from instead of the blank, held at
    /// its sampling error.
    #[test]
    fn a_later_setup_clears_its_entry_stock() {
        use chipwise_stockview::{DexelSettings, DexelStock, StockView};

        let part =
            crate::engine::environment::box_mesh(Point3::new(0., 0., 0.), Point3::new(1., 1., 1.))
                .unwrap();
        let bounds = Aabb3 {
            min: Point3::new(-1., -1., -1.),
            max: Point3::new(2., 2., 2.),
        };
        let blank = AnalyticStock::new(StockBlank::Box(bounds), 0.05).unwrap();
        let entry = DexelStock::new(StockBlank::Box(bounds), DexelSettings::default()).unwrap();
        let scene = machine_scene(&part, &[], &blank, Some(&entry)).unwrap();
        let names: Vec<_> = scene.obstacles().map(|obstacle| obstacle.name).collect();
        assert!(!names.contains(&"original blank"), "{names:?}");
        let stock = scene
            .obstacles()
            .find(|obstacle| obstacle.name == "entry stock")
            .unwrap();
        assert!((stock.required_clearance - entry.sampling_error()).abs() < 1e-12);
        assert!(stock.required_clearance > 0.0);
    }
}
