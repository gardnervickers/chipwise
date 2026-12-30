//! Shared execution for batch and interactive clients.
use super::*;

use chipwise_finding::{Class, Finding, Severity, code};
use chipwise_geom::{Aabb3, Vec3};
use chipwise_kinematics::{
    Joints, LoweringError,
    lower::{Hull, LowerControl, OperationStore, SetupEnvelope, lower_reusing, lower_with_control},
};
use chipwise_stockview::{AnalyticStock, StockBlank, StockSnapshot};
use sha2::{Digest as _, Sha256};
use std::sync::Arc;

/// Why a setup's toolpaths could not be lowered or posted.
#[derive(Debug)]
pub enum ChainError {
    /// Lowering refused the motion.
    Lowering(LoweringError),
    /// The ordered stock proof refused a path before machine expansion.
    Stock(Box<PlanError>),
    /// The post refused the motion, or its readback differed.
    Post(tcp::Error),
    /// The inputs to lowering or posting could not be prepared.
    Input(String),
}

impl ChainError {
    /// This failure as an error finding, located when the layer that failed
    /// knows the operation and the place. The setup is the caller's to fill in.
    pub fn finding(&self) -> Finding {
        match self {
            Self::Lowering(error) => error.finding(),
            Self::Stock(error) => error.finding(),
            Self::Post(error) => error.finding(),
            Self::Input(reason) => Finding {
                detail: Some(reason.clone()),
                ..Finding::new(code::NOT_POSTED, Class::Unsupported, Severity::Error)
            },
        }
    }
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lowering(error) => error.fmt(formatter),
            Self::Stock(error) => error.fmt(formatter),
            Self::Post(error) => error.fmt(formatter),
            Self::Input(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for ChainError {}

impl From<LoweringError> for ChainError {
    fn from(error: LoweringError) -> Self {
        Self::Lowering(error)
    }
}

impl From<tcp::Error> for ChainError {
    fn from(error: tcp::Error) -> Self {
        Self::Post(error)
    }
}

impl From<String> for ChainError {
    fn from(reason: String) -> Self {
        Self::Input(reason)
    }
}

impl From<&str> for ChainError {
    fn from(reason: &str) -> Self {
        Self::Input(reason.into())
    }
}

impl From<ChainError> for String {
    fn from(error: ChainError) -> Self {
        error.to_string()
    }
}

/// Which assemblies and stock must clear a reposition.
#[derive(Clone, Copy)]
pub enum ClearancePolicy<'a> {
    /// Check every used assembly against the job stock, including in acceptance runs.
    AllTools,
    /// Check the active assembly against incoming material, defaulting to job stock.
    Indexed {
        /// Physical index at each operation.
        indexes: &'a BTreeMap<String, Joints>,
        /// Material present before each operation.
        incoming: &'a BTreeMap<String, Arc<dyn StockSnapshot>>,
    },
}

/// Only checked runs can consume cached operations or be posted.
pub enum RunMode<'a> {
    /// Check the machine and transfers, optionally reusing verified operations.
    Checked(Option<&'a dyn OperationStore>),
    /// Allow nominal motion for playback of diagnosed collisions.
    CollisionPreview,
}

/// Lower an ordered job. Supply a memo only with a stable identity covering
/// the entire clearance scene and original stock, including their tolerances.
pub fn lower_program(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    policy: ClearancePolicy<'_>,
    mode: RunMode<'_>,
    scene: Option<(&ClearanceMemo, [u8; 16])>,
) -> Result<LowerOutput, ChainError> {
    execute(input, control, policy, mode, scene, None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProgramKey {
    geometry: [u8; 32],
    rates: [u8; 32],
}

impl LowerRequest<'_, AnalyticStock> {
    /// Checked lowering from the original analytic blank. Only this typed
    /// entry can reuse the pre-expansion proof. For indexed programs the
    /// incoming views must also be native and named. Actual reposition
    /// clearance and lowering still run under the requested policy.
    pub fn lower_cached(
        self,
        control: &LowerControl<'_>,
        store: &dyn OperationStore,
        memo: &ClearanceMemo,
        scene: [u8; 16],
        policy: ClearancePolicy<'_>,
    ) -> Result<LowerOutput, ChainError> {
        if canceled(control) {
            return Err(LoweringError::Canceled.into());
        }
        let key = self.program_key(scene, control, policy);
        execute(
            LowerInput {
                paths: self.paths,
                machine: self.machine,
                setup: self.setup,
                tolerance: self.tolerance,
                scene: self.scene,
                stock: self.stock,
                tools: self.tools,
            },
            control,
            policy,
            RunMode::Checked(Some(store)),
            Some((memo, scene)),
            key.map(|key| (memo, key)),
        )
    }

    // Fixed policy: chronological zero-gap proof with expansion deferred.
    // Validate a changed feed clock separately. A change in any
    // geometric or semantic input invalidates the entire proof.
    fn program_key(
        &self,
        scene: [u8; 16],
        control: &LowerControl<'_>,
        policy: ClearancePolicy<'_>,
    ) -> Option<ProgramKey> {
        use pipeline::FingerprintHasher;
        let mut hash = Sha256::new();
        hash.update(b"chipwise/pre-expansion/2");
        match policy {
            ClearancePolicy::AllTools => hash.update([0]),
            ClearancePolicy::Indexed { indexes, incoming } => {
                hash.update([1]);
                hash.update(FingerprintHasher::exact_value(indexes)?.as_bytes());
                // Absence is significant: that operation uses the blank.
                // Bind the assignment as well as both kinds of geometry.
                // Equal sampled material cannot name an ordered prefix.
                hash.update((incoming.len() as u64).to_le_bytes());
                for (op, stock) in incoming {
                    if canceled(control) {
                        return None;
                    }
                    chipwise_stockview::DexelStock::behind(stock.as_ref())?;
                    hash.update(FingerprintHasher::exact_value(op)?.as_bytes());
                    hash.update(stock.material_fingerprint()?);
                    hash.update(stock.continuous_stock()?.fingerprint()?);
                }
            }
        }
        hash.update(
            FingerprintHasher::exact_value(&(
                scene,
                self.stock.continuous_stock()?.fingerprint()?,
                self.stock.tolerance(),
                self.setup,
                self.machine.machine(),
                self.tolerance,
            ))?
            .as_bytes(),
        );
        let mut rates = Sha256::new();
        hash.update((self.paths.len() as u64).to_le_bytes());
        for path in self.paths {
            if canceled(control) {
                return None;
            }
            let tool = self.tools.get(&path.tool.0)?;
            let commands = chipwise_camcore::link::stock_command_key(path)?;
            hash.update(
                FingerprintHasher::exact_value(&(tool.assembly, tool.axis_lever_mm))?.as_bytes(),
            );
            hash.update(commands.geometry);
            rates.update(commands.rates);
        }
        Some(ProgramKey {
            geometry: hash.finalize().into(),
            rates: rates.finalize().into(),
        })
    }
}

fn canceled(control: &LowerControl<'_>) -> bool {
    control
        .cancel
        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

fn execute(
    input: LowerInput<'_>,
    control: &LowerControl<'_>,
    policy: ClearancePolicy<'_>,
    mode: RunMode<'_>,
    scene: Option<(&ClearanceMemo, [u8; 16])>,
    program: Option<(&ClearanceMemo, ProgramKey)>,
) -> Result<LowerOutput, ChainError> {
    if canceled(control) {
        return Err(LoweringError::Canceled.into());
    }
    if input.paths.is_empty() {
        return Err("At least one toolpath is required".into());
    }
    let (collision_preview, store) = match mode {
        RunMode::Checked(store) => (false, store),
        RunMode::CollisionPreview => (true, None),
    };
    let mut clearances = Vec::new();
    let mut by_op = BTreeMap::new();
    let mut levers = BTreeMap::new();
    let mut radius = 0.0_f64;
    // An answer depends on the scene, the authored blank or the operation's
    // incoming material, and the assembly.
    let remembered = |clearance, assembly: &Assembly, stock: Option<Option<[u8; 32]>>| {
        let memo = scene.and_then(|(memo, scene)| {
            let mut hash = Sha256::new();
            hash.update(scene);
            hash.update(serde_json::to_vec(assembly).ok()?);
            match stock {
                None => {
                    hash.update(b"blank");
                    hash.update(input.stock.continuous_stock()?.fingerprint()?);
                }
                Some(material) => {
                    hash.update(b"stock");
                    hash.update(material?);
                }
            }
            Some((memo, digest(hash)))
        });
        Remembered { clearance, memo }
    };
    let tool_ids: BTreeSet<_> = input.paths.iter().map(|path| &path.tool.0).collect();
    for id in tool_ids {
        let tool = input
            .tools
            .get(id)
            .ok_or_else(|| format!("Missing assembly for tool {id}"))?;
        let clearance = lowering_clearance(input.scene, tool.assembly, Some(input.stock))
            .map_err(|e| e.to_string())?;
        radius = radius.max(clearance.clearance_radius_mm());
        clearances.push((id.as_str(), remembered(clearance, tool.assembly, None)));
        levers.insert(
            id.clone(),
            tool.axis_lever_mm.unwrap_or_else(|| tool.assembly.reach()),
        );
    }
    let approved = program.is_some_and(|(memo, key)| {
        memo.approved(key, || {
            input.paths.iter().all(|path| {
                !canceled(control)
                    && chipwise_camcore::link::stock_clock_valid(
                        path,
                        input.tools[&path.tool.0].assembly,
                        input.tolerance,
                    )
            })
        })
    });
    if !collision_preview && !approved {
        // A Reposition supplies endpoints and a clearance request. Its
        // display route is not a lowerable motion. The PoseClearance
        // passed to lower_reusing below checks the actual expanded legs,
        // including a raised park and any machine-dependent rotary turn.
        // The check consumes one path at a time. Keep its table slot,
        // including when two restored operations share a label.
        let mut op = 0;
        chipwise_camcore::link::certify_stock_before_expansion(
            input.stock,
            input.paths.iter().enumerate().map(|(index, path)| {
                op = index;
                (path, input.tools[&path.tool.0].assembly)
            }),
            input.tolerance,
            control.cancel,
        )
        .map_err(|why| match why.kind {
            PlanErrorKind::Cancelled => ChainError::Lowering(LoweringError::Canceled),
            PlanErrorKind::StockValidation(error) => {
                ChainError::Lowering(LoweringError::InvalidToolpath { op, error })
            }
            _ => ChainError::Stock(Box::new(why)),
        })?;
    }
    if canceled(control) {
        return Err(LoweringError::Canceled.into());
    }
    if let ClearancePolicy::Indexed {
        incoming: stocks, ..
    } = policy
    {
        for path in input.paths {
            let assembly = input.tools[&path.tool.0].assembly;
            let incoming = stocks.get(&path.op.0);
            let stock = incoming.map_or(input.stock, |stock| stock.as_ref() as &dyn StockView);
            let clearance = lowering_clearance(input.scene, assembly, Some(stock))
                .map_err(|e| e.to_string())?;
            let material = incoming.map(|stock| {
                let mut hash = Sha256::new();
                hash.update(stock.material_fingerprint()?);
                hash.update(stock.continuous_stock()?.fingerprint()?);
                Some(hash.finalize().into())
            });
            by_op.insert(path.op.0.clone(), remembered(clearance, assembly, material));
        }
    }
    let mut options = LowerOptions {
        tolerance: input.tolerance,
        // A delivered visit is uninterrupted. Only a canonical reposition
        // authorizes a break inside it, with the supplied endpoints and
        // clearance. Setup arrival and tool-change policy are separate.
        allow_rewind: false,
        tool_axis_levers: levers,
        clearance_radius_mm: radius,
        indexed_rotaries: match policy {
            ClearancePolicy::Indexed { indexes, .. } => indexes.clone(),
            ClearancePolicy::AllTools => BTreeMap::new(),
        },
        ..LowerOptions::default()
    };
    // What bounds the entry clearance of a setup also bounds the floor under
    // its posted rapids, at whatever angle a table or head holds the tool.
    let envelope = setup_envelope(input.stock, input.scene);
    let axes = input.machine.rotaries();
    if input.setup.start_joints.is_none()
        && axes
            .iter()
            .all(|axis| axis.side == chipwise_tools::RotarySide::Table)
    {
        let bounds = envelope.as_ref().map_err(Clone::clone)?;
        if axes.is_empty() {
            options.xyz_entry_clearance_z =
                Some(xyz_setup_top(input.setup, bounds) + options.rewind_distance_mm);
        } else {
            options.table_clearance_z = Some(
                table_sweep_top(input.machine, input.setup, bounds) + options.rewind_distance_mm,
            );
        }
    }
    options.setup_envelope = envelope.ok();
    let all = AssemblyClearance {
        tools: &clearances,
        by_op,
    };
    let clearance: &dyn PoseClearance = match (policy, clearances.as_slice()) {
        (ClearancePolicy::AllTools, [(_, only)]) => only,
        _ => &all,
    };
    let lowered = lower_reusing(
        input.paths,
        input.machine,
        input.setup,
        &options,
        Some(clearance),
        control,
        store,
    );
    // A retained path can also hit a machine body or block a transfer during
    // lowering. In that case replay its nominal motion with physical kinematics.
    let mut used_nominal_motion = false;
    let lowered = match lowered {
        Err(LoweringError::MachineCollision { .. } | LoweringError::RepositionBlocked { .. })
            if collision_preview =>
        {
            used_nominal_motion = true;
            options.xyz_entry_clearance_z = None;
            options.table_clearance_z = None;
            lower_with_control(
                input.paths,
                &input.machine.without_bodies(),
                input.setup,
                &options,
                None,
                control,
            )
        }
        result => result,
    }?;
    let arcs = ArcCounts {
        canonical: input.paths.iter().map(canonical_arcs).sum(),
        lowered: lowered
            .moves()
            .filter(|m| matches!(m.motion, TcpMotion::Arc { .. }))
            .count(),
        posted: 0,
    };
    if canceled(control) {
        return Err(LoweringError::Canceled.into());
    }
    if !approved && let Some((memo, key)) = program {
        memo.remember(key);
    }
    Ok(LowerOutput {
        arcs,
        lowered,
        machine: input.machine.clone(),
        setup: input.setup.clone(),
        options,
        collision_preview,
        used_nominal_motion,
    })
}

/// A box around the stock, with the round bar the stock was cut from when
/// it has one, and a hull of each obstacle of the scene: the points of a
/// closed mesh that hold it, or else the corners of its box.
pub fn setup_envelope(
    stock: &dyn StockView,
    scene: &ClearanceScene<'_>,
) -> Result<SetupEnvelope, String> {
    // A sampled box may shrink past an unresolved ridge or disappear.
    // Setup transfers must clear at least the complete original enclosure.
    let exact = stock
        .continuous_stock()
        .or_else(|| {
            let outer = stock.enclosing_blank()?;
            let analytic = chipwise_stockview::AnalyticStock::new(
                outer,
                chipwise_contact::SweepOptions::default().tolerance,
            )
            .ok()?;
            analytic.continuous_stock()
        })
        .ok_or("Missing original stock clearance bounds")?
        .bounds();
    let mut bounds = Aabb3 {
        min: Point3::from_array(exact.min),
        max: Point3::from_array(exact.max),
    };
    if let Some(sampled) = stock.material_bounds() {
        bounds.min = bounds.min.min(sampled.min);
        bounds.max = bounds.max.max(sampled.max);
    }
    let obstacles = scene
        .obstacles()
        .map(|obstacle| {
            let source = obstacle.source;
            let bounds = source
                .bounds()
                .ok_or_else(|| format!("Missing clearance bounds for {}", obstacle.name))?;
            let margin = obstacle.required_clearance + obstacle.allowance.max(0.0);
            // A closed mesh whose occupancy changes only at its boundary
            // holds its material inside the hull of its vertices. Any other
            // source is held only by its box.
            let hull = source
                .fingerprint_mesh()
                .filter(|_| source.signed_distance_is_lipschitz())
                .and_then(|mesh| Hull::new(mesh.vertices().to_vec()))
                .unwrap_or_else(|| bounds.into());
            Ok((hull, margin))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let bar = match stock.enclosing_blank() {
        Some(StockBlank::Cylinder { start, end, radius }) => Some((start, end, radius)),
        _ => None,
    };
    Ok(SetupEnvelope {
        stock: bounds,
        bar,
        obstacles,
    })
}

/// Highest stock or obstacle point of the setup in work Z.
pub fn xyz_setup_top(setup: &Setup, envelope: &SetupEnvelope) -> f64 {
    let [x, y, z, offset] = setup.work_from_part[8..12].try_into().unwrap();
    Unit3::new(Vec3::new(x, y, z)).map_or(f64::INFINITY, |axis| envelope.top(axis)) + offset
}

/// Resolved controller configuration and program labels.
pub struct ControllerPost<'a> {
    /// Controller dialect before pivot selection.
    pub dialect: &'a dyn tcp::Dialect,
    /// Controller formatting and motion options.
    pub options: &'a tcp::Options,
    /// Controller registers by tool.
    pub assignments: &'a BTreeMap<String, tcp::ToolAssignment>,
    /// Labels by operation ID.
    pub operation_names: &'a BTreeMap<String, String>,
    /// Coordinate system.
    pub work_offset: WorkOffset,
    /// Passive header lines.
    pub header_comments: &'a [String],
}

/// Emit and independently read back TCP G-code using the lowering configuration.
pub fn post_program(
    lowering: &LowerOutput,
    input: ControllerPost<'_>,
) -> Result<tcp::Posted, ChainError> {
    post_with_blocks(lowering, input, None, None)
}

/// Post with optional verified formatter candidates and posted operations,
/// using the same readback checks. The result is the same without them.
pub fn post_with_blocks(
    lowering: &LowerOutput,
    input: ControllerPost<'_>,
    store: Option<&dyn tcp::BlockStore>,
    stretches: Option<&dyn tcp::StretchStore>,
) -> Result<tcp::Posted, ChainError> {
    if lowering.collision_preview {
        return Err("Resolve the toolpath collision before posting.".into());
    }
    let request = tcp::Request {
        lowered: &lowering.lowered,
        machine: &lowering.machine,
        setup: &lowering.setup,
        tools: input.assignments,
        operation_names: input.operation_names,
        work_offset: input.work_offset,
        header_comments: input.header_comments,
        lowering_options: Some(&lowering.options),
    };
    // A rotary machine whose controller has no TCP cannot run a TCP
    // program. Post the same motion with that controller's pivot post.
    let pivot = tcp::pivot_for(input.dialect, &lowering.machine);
    let dialect = pivot.as_deref().unwrap_or(input.dialect);
    let options = pivot.as_ref().map(|_| tcp::pivot_options(input.options));
    Ok(tcp::post_with_stretches(
        &request,
        dialect,
        options.as_ref().unwrap_or(input.options),
        store,
        stretches,
    )?)
}

type Digest = [u8; 16];

fn digest(hash: Sha256) -> Digest {
    let mut out = Digest::default();
    out.copy_from_slice(&hash.finalize()[..16]);
    out
}

struct AssemblyClearance<'a> {
    tools: &'a [(&'a str, Remembered<'a>)],
    by_op: BTreeMap<String, Remembered<'a>>,
}

/// Answers to lowering's reposition clearance questions, kept by what was
/// asked.
///
/// An answer depends only on the clearance scene, the stock it was checked
/// against, the tool assembly and the poses and travel bounds of the
/// question. The key is a hash of exactly those, so an answer taken from the
/// memo is the one checking again would give. It holds no
/// reference to a job and can serve every lowering in a process: the motion
/// summary, the posting for the simulation and later revisions.
#[derive(Default)]
pub struct ClearanceMemo {
    // Completed stock checks only. Retain no paths, tools, stock or
    // lowering output. The independent pose memo has its own lifetime.
    programs: std::sync::Mutex<std::collections::VecDeque<ProgramKey>>,
    #[cfg(test)]
    program_hits: std::sync::atomic::AtomicUsize,
    answers: std::sync::Mutex<std::collections::HashMap<Digest, Result<(), usize>>>,
    reused: std::sync::atomic::AtomicUsize,
    checked: std::sync::atomic::AtomicUsize,
}

impl ClearanceMemo {
    const PROGRAMS: usize = 16;

    fn approved(&self, key: ProgramKey, validate_clock: impl FnOnce() -> bool) -> bool {
        let previous = self
            .programs
            .lock()
            .expect("program proofs")
            .iter()
            .find(|prior| prior.geometry == key.geometry)
            .copied();
        // Drop the memo lock before lowering. Unrepresentable clocks
        // take the fresh path to preserve the original refusal.
        let found = previous.is_some_and(|prior| prior.rates == key.rates || validate_clock());
        #[cfg(test)]
        if found {
            self.program_hits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        found
    }

    fn remember(&self, key: ProgramKey) {
        let mut programs = self.programs.lock().expect("program proofs");
        if !programs.iter().any(|prior| prior.geometry == key.geometry) {
            if programs.len() == Self::PROGRAMS {
                programs.pop_front();
            }
            programs.push_back(key);
        }
    }

    /// Past this many answers the memo starts again from empty.
    const LIMIT: usize = 1 << 18;

    /// Questions answered from the memo, and questions checked, since it
    /// was made.
    pub fn counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        (
            self.reused.load(Ordering::Relaxed),
            self.checked.load(Ordering::Relaxed),
        )
    }

    fn answer(&self, key: Digest, check: impl FnOnce() -> Result<(), usize>) -> Result<(), usize> {
        use std::sync::atomic::Ordering;
        if let Some(&known) = self.answers.lock().expect("clearance memo").get(&key) {
            self.reused.fetch_add(1, Ordering::Relaxed);
            return known;
        }
        let answer = check();
        self.checked.fetch_add(1, Ordering::Relaxed);
        let mut answers = self.answers.lock().expect("clearance memo");
        if answers.len() >= Self::LIMIT {
            answers.clear();
        }
        answers.insert(key, answer);
        answer
    }
}

/// A tool's reposition clearance whose path answers go through a memo
/// under the key that names its scene, stock and assembly.
struct Remembered<'a> {
    clearance: ContactPoseClearance<'a>,
    memo: Option<(&'a ClearanceMemo, Digest)>,
}

impl PoseClearance for Remembered<'_> {
    fn machine_geometry(&self, id: &str) -> Option<MachineGeometry<'_>> {
        self.clearance.machine_geometry(id)
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.clearance.pose_margin(tip, axis)
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.clearance.translation_is_clear(from, to, axis)
    }

    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        axis: Unit3,
        travel: f64,
    ) -> bool {
        self.clearance
            .rotation_is_clear(center, direction, tip, axis, travel)
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        let Some((memo, key)) = self.memo else {
            return self.clearance.path_clear(poses, bounds);
        };
        let mut hash = Sha256::new();
        hash.update(key);
        hash.update((poses.len() as u64).to_le_bytes());
        for (tip, axis) in poses {
            for value in tip.to_array().into_iter().chain(axis.get().to_array()) {
                hash.update(value.to_bits().to_le_bytes());
            }
        }
        for bound in bounds {
            hash.update(bound.to_bits().to_le_bytes());
        }
        memo.answer(digest(hash), || self.clearance.path_clear(poses, bounds))
    }
}

impl PoseClearance for AssemblyClearance<'_> {
    fn machine_geometry(&self, id: &str) -> Option<MachineGeometry<'_>> {
        self.tools
            .iter()
            .find(|(tool, _)| *tool == id)?
            .1
            .machine_geometry(id)
    }

    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64 {
        self.tools
            .iter()
            .map(|(_, tool)| tool.pose_margin(tip, axis))
            .fold(f64::INFINITY, f64::min)
    }

    fn translation_is_clear(&self, from: Point3, to: Point3, axis: Unit3) -> bool {
        self.tools
            .iter()
            .all(|(_, tool)| tool.translation_is_clear(from, to, axis))
    }

    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        axis: Unit3,
        travel: f64,
    ) -> bool {
        self.tools
            .iter()
            .all(|(_, tool)| tool.rotation_is_clear(center, direction, tip, axis, travel))
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.tools
            .iter()
            .filter_map(|(_, tool)| tool.path_clear(poses, bounds).err())
            .min()
            .map_or(Ok(()), Err)
    }

    fn for_operation(&self, operation: &str) -> Option<&dyn PoseClearance> {
        self.by_op
            .get(operation)
            .map(|tool| tool as &dyn PoseClearance)
    }
}

/// Upper bound on the machine-aligned work Z of the mounted setup through
/// every table turn. A single axis sweeps circles. For a trunnion, bound
/// the inner sweep by a sphere and move its centre about the outer pivot.
/// This bound at a point is convex, so over a hull it peaks at one of the
/// hull's points.
fn table_sweep_top(machine: &MachineModel, setup: &Setup, envelope: &SetupEnvelope) -> f64 {
    let axes = machine.rotaries();
    let inner = &axes[0];
    let pivot = Vec3::from_array(inner.pivot);
    let direction = inner.direction.get();
    let outer = axes.get(1).map(|axis| Vec3::from_array(axis.pivot));
    let Ok(frame) = chipwise_kinematics::WorkFrame::new(setup.work_from_part) else {
        return f64::INFINITY;
    };
    let height = |point: Point3| {
        let delta = Vec3::from_array(frame.work_point(point.to_array())) - pivot;
        let centre = pivot + direction * direction.dot(delta);
        let radius = delta.cross(direction).length();
        match outer {
            Some(base) => base.z + centre.distance(base) + radius,
            None => centre.z + radius * direction.cross(Vec3::Z).length(),
        }
    };
    let hull_top = |hull: &Hull| {
        hull.points()
            .iter()
            .map(|&point| height(point))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    // Rotating the corners of a round bar's box invents a square section.
    // The true height of a point through all turns is a maximum of rigid
    // projections, so convex and 1-Lipschitz: over the bar it peaks within
    // the radius of an end of its axis, where `height` bounds it. Only the
    // true height is carried off the axis. On one table `height` is that
    // height, but on a trunnion it adds two radii, which grow by up to √2
    // times the distance moved, so `height` itself is not carried. The same
    // holds an obstacle's margin.
    let bar = envelope
        .bar
        .map(|(start, end, radius)| height(start).max(height(end)) + radius);
    // A stock box that holds the whole bar adds nothing to it, and its
    // corners would only tie the bound to the part frame.
    let boxed = || hull_top(&envelope.stock.into());
    let stock = match (envelope.bar, bar) {
        (Some(round), Some(bar)) if holds_bar(envelope.stock, round) => bar,
        (_, Some(bar)) => bar.min(boxed()),
        _ => boxed(),
    };
    envelope
        .obstacles
        .iter()
        .fold(stock, |z, (hull, margin)| z.max(hull_top(hull) + margin))
}

/// Whether `bounds` holds the bar from `start` to `end` of `radius` mm.
fn holds_bar(bounds: Aabb3, (start, end, radius): (Point3, Point3, f64)) -> bool {
    let along = (end - start).normalize_or_zero();
    let reach = (Vec3::ONE - along * along).max(Vec3::ZERO).sqrt() * radius;
    let (low, high) = (start.min(end) - reach, start.max(end) + reach);
    let rounding = 1e-9 * (1.0 + low.abs().max(high.abs()).max_element());
    (0..3).all(|i| bounds.min[i] <= low[i] + rounding && bounds.max[i] >= high[i] - rounding)
}

#[cfg(test)]
mod tests {
    mod approval;

    use super::*;
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh, glam::DQuat};
    use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, ToolId};

    /// A 40 x 20 x 20 mm block about the part origin.
    const BLOCK: StockBlank = StockBlank::Box(Aabb3 {
        min: Point3::new(-20., -10., -10.),
        max: Point3::new(20., 10., 10.),
    });

    /// Where the crossings start: 5 mm to one side, 12 mm over the block.
    fn start(axis: Unit3) -> Point3 {
        let top = BLOCK.support_height(axis);
        axis.any_orthonormal_pair().0.get() * -5. + axis.get() * (top + 12.)
    }

    /// Feed down the tool axis to 4 mm over the block and cross it with a
    /// rapid, feed up to 10.5 mm over it and cross back with another, and
    /// feed out to 12 mm over it. Each rapid is certified or not.
    fn crossings(axis: Unit3, certified: [bool; 2]) -> Toolpath {
        let top = BLOCK.support_height(axis);
        let across = axis.any_orthonormal_pair().0.get();
        let at = |along: f64, over: f64| across * along + axis.get() * (top + over);
        let movement = |from, to, kind, feed, rapid_clearance_certified| Move {
            curve: Curve3::line(from, to).unwrap(),
            kind,
            feed,
            tag: MoveTag {
                rapid_clearance_certified,
                ..MoveTag::default()
            },
        };
        let fed = Feed::PerMinute(300.);
        let rapid =
            |from, to, certified| movement(from, to, MoveKind::Rapid, Feed::Rapid, certified);
        Toolpath {
            op: OpId("rough".into()),
            tool: ToolId("ball".into()),
            spans: vec![Span::ConstantAxis {
                axis,
                moves: vec![
                    movement(start(axis), at(-5., 4.), MoveKind::Plunge, fed, false),
                    rapid(at(-5., 4.), at(5., 4.), certified[0]),
                    movement(at(5., 4.), at(5., 10.5), MoveKind::Retract, fed, false),
                    rapid(at(5., 10.5), at(-5., 10.5), certified[1]),
                    movement(at(-5., 10.5), at(-5., 12.), MoveKind::Retract, fed, false),
                ],
            }],
            tolerance: Default::default(),
        }
    }

    /// Lower the crossings against the block and post them. `held` holds
    /// the operation's rapids to its clearance, with the level it asks for.
    fn post_crossings(
        machine: &MachineModel,
        setup: &Setup,
        index: Option<Joints>,
        paths: &[Toolpath],
        scene: &ClearanceScene<'_>,
        held: Option<Option<f64>>,
    ) -> Result<(LowerOutput, tcp::Posted), ChainError> {
        let stock = chipwise_stockview::AnalyticStock::new(BLOCK, 0.01).unwrap();
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Ball { diameter: 6. }, 12.).unwrap(),
            AssemblyGeometry {
                stickout: 30.,
                shank_diameter: 6.,
                neck: None,
                gauge_length: Some(50.),
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let tools = BTreeMap::from([(
            "ball".to_owned(),
            LowerTool {
                assembly: &assembly,
                axis_lever_mm: None,
            },
        )]);
        let indexes: BTreeMap<_, _> = paths
            .iter()
            .filter_map(|path| index.map(|joints| (path.op.0.clone(), joints)))
            .collect();
        let incoming = BTreeMap::new();
        let mut output = lower_program(
            LowerInput {
                paths,
                machine,
                setup,
                tolerance: ToleranceBudget::finishing(),
                scene,
                stock: &stock,
                tools: &tools,
            },
            &LowerControl::default(),
            match index {
                Some(_) => ClearancePolicy::Indexed {
                    indexes: &indexes,
                    incoming: &incoming,
                },
                None => ClearancePolicy::AllTools,
            },
            RunMode::Checked(None),
            None,
        )?;
        if let Some(requested) = held {
            output.require_rapid_clearance("rough", requested)?;
        }
        let dialect = lookup_dialect("linuxcnc-tcp").unwrap();
        let posted = post_program(
            &output,
            ControllerPost {
                dialect: dialect.as_ref(),
                options: &tcp::Options::default(),
                assignments: &BTreeMap::from([(
                    "ball".to_owned(),
                    tcp::ToolAssignment {
                        number: 1,
                        length_register: 1,
                        comment: None,
                    },
                )]),
                operation_names: &BTreeMap::new(),
                work_offset: WorkOffset::G54,
                header_comments: &[],
            },
        )?;
        Ok((output, posted))
    }

    /// Post the crossings on one machine, held and not, certified and not,
    /// and return the planes the operation's rapids are held to when it
    /// asks for a clearance 11 mm over the block.
    ///
    /// Held, the low crossing needs the linker's certificate. The high one
    /// is over the setup's own clearance, 10 mm over the block, and needs
    /// one only under the level the operation asks for.
    fn hold_crossings(
        name: &str,
        machine: &MachineModel,
        setup: &Setup,
        index: Option<Joints>,
        axis: Unit3,
    ) -> Vec<chipwise_kinematics::lower::Floor> {
        // The level is along the tool axis from the work origin.
        let origin = machine.kinematics(setup).unwrap().forward([0.; 6]).tip;
        let level = BLOCK.support_height(axis) + 11. - axis.get().dot(Vec3::from_array(origin));
        let post = |certified, held| {
            post_crossings(
                machine,
                setup,
                index,
                &[crossings(axis, certified)],
                &ClearanceScene::new(),
                held,
            )
        };
        let posts = |result: Result<_, ChainError>| match result {
            Ok((output, _)) => output,
            Err(error) => panic!("{name}: {error}"),
        };
        let refused = |result: Result<_, ChainError>| match result {
            Err(ChainError::Post(error))
                if error.kind == tcp::ErrorKind::Readback
                    && error.message.contains("has no clearance certificate") => {}
            Err(error) => panic!("{name}: {error}"),
            Ok(_) => panic!("{name}: a rapid under its clearance posted with no certificate"),
        };
        posts(post([false, false], None));
        refused(post([false, false], Some(None)));
        posts(post([true, false], Some(None)));
        refused(post([true, false], Some(Some(level))));
        posts(post([true, true], Some(Some(level))))
            .options()
            .rapid_floors("rough", axis)
            .collect()
    }

    /// The same crossings of the same block on a machine that holds the
    /// tool axis with locked rotaries or a fixed spindle, and on a
    /// fixed-axis machine mounted so that its Z is that axis. Every pair
    /// holds the rapids to the same two part-frame planes and refuses and
    /// posts the same programs: a table through the pivot post and with
    /// TCP, a shifted mounting, a tilted head, and a fixed-axis setup that
    /// starts at given joints and so has no entry clearance.
    #[test]
    fn locked_index_and_fixed_axis_hold_the_same_rapid_to_its_clearance() {
        let a90 = Some([0., 0., 0., 90., 0., 0.]);
        let shifted = Setup {
            work_from_part: [
                1., 0., 0., 3., 0., 1., 0., -2., 0., 0., 1., 4., 0., 0., 0., 1.,
            ],
            ..Setup::default()
        };
        let [x, y, z] = start(Unit3::Z).to_array();
        let started = Setup {
            start_joints: Some([x, y, z, 0., 0., 0.]),
            ..Setup::default()
        };
        for (name, machine, setup, index) in [
            ("pivot table", "xyza-table", Setup::default(), a90),
            ("tcp table", "xyza-table-tcp", Setup::default(), a90),
            ("shifted table", "xyza-table-tcp", shifted, a90),
            (
                "tilted head",
                "xyzbc-head-head",
                Setup::default(),
                Some([0., 0., 0., 0., 30., 0.]),
            ),
            ("started fixed axis", "xyz", started, None),
        ] {
            let machine = bodiless(machine);
            let axis = machine
                .kinematics(&setup)
                .unwrap()
                .forward(index.unwrap_or_default())
                .axis;
            let axis = Unit3::new(Vec3::from_array(axis)).unwrap();
            let locked = hold_crossings(name, &machine, &setup, index, axis);
            // The fixed-axis mounting whose work Z is that tool axis.
            let (x, y) = axis.any_orthonormal_pair();
            let [x, y, z] = [x, y, axis].map(|row| row.get().to_array());
            let across = Setup {
                work_from_part: [
                    x[0], x[1], x[2], 7., y[0], y[1], y[2], -3., z[0], z[1], z[2], 5., 0., 0., 0.,
                    1.,
                ],
                ..Setup::default()
            };
            let fixed = hold_crossings(
                &format!("fixed axis for {name}"),
                &bodiless("xyz"),
                &across,
                None,
                axis,
            );
            // The setup's clearance and the level asked for, over the block.
            let top = BLOCK.support_height(axis);
            for floors in [locked, fixed] {
                let heights: Vec<_> = floors.iter().map(|floor| floor.height - top).collect();
                assert_eq!(heights.len(), 2, "{name}");
                assert!((heights[0] - 10.).abs() < 1e-9, "{name}: {heights:?}");
                assert!((heights[1] - 11.).abs() < 1e-9, "{name}: {heights:?}");
                for floor in floors {
                    assert!(floor.normal.angle_to(&axis) < 1e-9, "{name}");
                }
            }
        }
    }

    /// The two operations end and start well clear of the block. A jaw
    /// beside them stands higher, even though the index does not change.
    #[test]
    fn same_index_transfer_clears_the_jaw_in_the_tool_direction() {
        use chipwise_kinematics::LoweredItem;
        let machine = bodiless("xyza-table");
        let setup = Setup::default();
        let mesh = chuck(0., true, rigs()[0].chuck);
        let mut scene = ClearanceScene::new();
        scene
            .add_mesh("jaw", ObstacleKind::Fixture, &mesh, 2.)
            .unwrap();
        for angle in [90., -90.] {
            let index = [0., 0., 0., angle, 0., 0.];
            let axis = Unit3::new(Vec3::from_array(
                machine.kinematics(&setup).unwrap().forward(index).axis,
            ))
            .unwrap();
            let path = crossings(axis, [true; 2]);
            let mut first = path.clone();
            first.op = OpId("first".into());
            let Span::ConstantAxis { moves, .. } = &mut first.spans[0] else {
                unreachable!()
            };
            moves.truncate(3);
            let paths = [first, path];
            let post = |request| {
                post_crossings(&machine, &setup, Some(index), &paths, &scene, Some(request))
            };
            let (output, _) = post(None).unwrap();
            let link = output
                .lowered
                .items
                .iter()
                .find_map(|item| match item {
                    LoweredItem::Reposition(r) => {
                        r.expanded.iter().find(|m| m.semantic == MoveKind::Link)
                    }
                    _ => None,
                })
                .unwrap();
            // The first jaw reaches 38 mm along +Y. In -Y only the
            // 30 mm body reaches that direction. Keep 2 mm plus 10 mm.
            let expected = if axis.get().y > 0. { 50. } else { 42. };
            for end in [link.from, link.to] {
                assert!((end[1] * axis.get().y - expected).abs() < 1e-8, "{end:?}");
                assert_eq!(end[3], angle);
            }
            assert!(link.tag.is_none());
            assert!(
                matches!(post(Some(60.)), Err(ChainError::Post(e)) if e.kind == tcp::ErrorKind::Readback)
            );
        }
    }

    /// With nothing bounding the setup there is no floor to hold a rapid
    /// to. The operation is refused as unsupported and nothing is recorded.
    #[test]
    fn rapid_clearance_is_refused_where_the_setup_has_no_bounds() {
        let mut output = LowerOutput {
            lowered: Lowered::default(),
            arcs: ArcCounts::default(),
            machine: bodiless("xyza-table"),
            setup: Setup::default(),
            options: LowerOptions::default(),
            collision_preview: false,
            used_nominal_motion: false,
        };
        let error = output
            .require_rapid_clearance("rough", Some(15.))
            .unwrap_err();
        assert!(matches!(error, ChainError::Input(_)), "{error}");
        assert!(matches!(error.finding().class, Class::Unsupported));
        assert!(output.options().rapid_clearance_by_op.is_empty());
    }

    fn bodiless(name: &str) -> MachineModel {
        chipwise_kinematics::profiles::named(name)
            .unwrap()
            .without_bodies()
    }

    #[test]
    fn table_sweep_of_a_round_bar_keeps_the_real_height_and_fixture_margin() {
        let mut machine = chipwise_kinematics::profiles::named("xyza-table").unwrap();
        machine.zero_on_a_axis();
        let stock = chipwise_stockview::AnalyticStock::new(
            StockBlank::Cylinder {
                start: Point3::new(-50., 3., 4.),
                end: Point3::new(50., 3., 4.),
                radius: 13.,
            },
            0.01,
        )
        .unwrap();
        let envelope = setup_envelope(&stock, &ClearanceScene::new()).unwrap();
        let top = |obstacles| {
            let envelope = SetupEnvelope {
                obstacles,
                ..envelope.clone()
            };
            table_sweep_top(&machine, &Setup::default(), &envelope)
        };
        // Eccentricity 5 mm plus the 13 mm radius.
        assert_eq!(top(vec![]), 18.);
        let jaw = Aabb3 {
            min: Point3::new(-55., -12., -16.),
            max: Point3::new(-49., 12., 16.),
        };
        assert_eq!(top(vec![(jaw.into(), 2.)]), 22.);
    }

    #[test]
    fn table_clearance_covers_stock_and_fixtures_through_a_full_turn() {
        let mut machine = chipwise_kinematics::profiles::named("xyza-table").unwrap();
        machine.zero_on_a_axis();
        let stock = Aabb3 {
            min: Point3::new(-100., -3., -4.),
            max: Point3::new(100., 3., 4.),
        };
        let jaw = Aabb3 {
            min: Point3::new(0., -12., -5.),
            max: Point3::new(5., 0., 0.),
        };
        let envelope = SetupEnvelope {
            stock,
            bar: None,
            obstacles: vec![(jaw.into(), 2.)],
        };
        let top = super::table_sweep_top(&machine, &Default::default(), &envelope);
        assert_eq!(top, 15.);
    }

    /// A rigid motion of the part frame: a turn, then a shift.
    #[derive(Clone, Copy)]
    struct Motion {
        turn: DQuat,
        shift: Vec3,
    }

    impl Motion {
        const NONE: Self = Self {
            turn: DQuat::IDENTITY,
            shift: Vec3::ZERO,
        };

        fn apply(self, point: Point3) -> Point3 {
            self.turn * point + self.shift
        }

        /// The mounting that holds the moved part where `setup` held it.
        fn compensate(self, setup: &Setup) -> Setup {
            let mut m = setup.work_from_part;
            for i in 0..3 {
                let row = self.turn * Vec3::new(m[4 * i], m[4 * i + 1], m[4 * i + 2]);
                m[4 * i..4 * i + 3].copy_from_slice(&row.to_array());
                m[4 * i + 3] -= row.dot(self.shift);
            }
            Setup {
                work_from_part: m,
                ..setup.clone()
            }
        }
    }

    /// A table machine, its mounting, an eccentric bar skew to the table,
    /// where the chuck's own frame lies in the part frame, and the part
    /// frame direction of the inner table axis.
    struct Rig {
        name: &'static str,
        machine: MachineModel,
        setup: Setup,
        bar: (Point3, Point3, f64),
        chuck: fn(Point3) -> Point3,
        table: Vec3,
    }

    fn rigs() -> [Rig; 2] {
        let mut single = chipwise_kinematics::profiles::named("xyza-table").unwrap();
        single.zero_on_a_axis();
        [
            Rig {
                name: "A table",
                machine: single,
                setup: Setup::default(),
                bar: (Point3::new(-50., 3., 4.), Point3::new(50., -2., 6.), 13.),
                // The chuck stands along part X behind the bar.
                chuck: |p| Point3::new(p.z - 80., p.x, p.y),
                table: Vec3::X,
            },
            Rig {
                name: "trunnion",
                machine: bodiless("xyzac-table-table"),
                setup: Setup {
                    work_from_part: [
                        1., 0., 0., 4., 0., 1., 0., -3., 0., 0., 1., 10., 0., 0., 0., 1.,
                    ],
                    ..Setup::default()
                },
                bar: (Point3::new(2., -1., 0.), Point3::new(-3., 4., 60.), 15.),
                // The chuck stands along part Z under the bar.
                chuck: |p| p - Vec3::Z * 45.,
                table: Vec3::Z,
            },
        ]
    }

    /// The jaws: centre angle and half width in degrees, and reach in mm.
    const JAWS: [(f64, f64, f64); 3] = [(0., 6., 38.), (100., 9., 36.), (230., 4., 37.)];

    /// A three-jaw chuck 30 mm long in its own frame: a 30 mm body with
    /// unequal jaws, standing on Z. The first jaw reaches `extra` mm
    /// further. Without `closed` one side panel is missing.
    fn chuck(extra: f64, closed: bool, place: impl Fn(Point3) -> Point3) -> TriMesh {
        let outline: Vec<_> = (0..72)
            .map(|step| {
                let angle = 5. * step as f64;
                let reach = JAWS
                    .iter()
                    .enumerate()
                    .find(|(_, (centre, half, _))| {
                        let off = (angle - centre).rem_euclid(360.);
                        off.min(360. - off) <= *half
                    })
                    .map_or(30., |(jaw, &(.., reach))| {
                        reach + if jaw == 0 { extra } else { 0. }
                    });
                let ray = DQuat::from_rotation_z(angle.to_radians()) * Vec3::X * reach;
                (ray.x, ray.y)
            })
            .collect();
        let n = outline.len() as u32;
        let mut vertices = vec![place(Point3::ZERO), place(Point3::Z * 30.)];
        for z in [0., 30.] {
            vertices.extend(outline.iter().map(|&(x, y)| place(Point3::new(x, y, z))));
        }
        let [bottom, top] = [2, 2 + n].map(|first| move |i: u32| first + i % n);
        let mut triangles = Vec::new();
        for i in 0..n {
            triangles.extend([[0, bottom(i + 1), bottom(i)], [1, top(i), top(i + 1)]]);
            if closed || i > 0 {
                triangles.extend([
                    [bottom(i), bottom(i + 1), top(i + 1)],
                    [bottom(i), top(i + 1), top(i)],
                ]);
            }
        }
        let face_of = vec![FaceId(0); triangles.len()];
        let faces = vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }];
        TriMesh::new(
            vertices,
            triangles,
            face_of,
            faces,
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    /// The rig's bar and chuck, moved by `motion`, with a 2 mm margin.
    fn moved(rig: &Rig, motion: Motion, extra: f64, closed: bool) -> (SetupEnvelope, TriMesh) {
        let (start, end, radius) = rig.bar;
        let stock = chipwise_stockview::AnalyticStock::new(
            StockBlank::Cylinder {
                start: motion.apply(start),
                end: motion.apply(end),
                radius,
            },
            0.01,
        )
        .unwrap();
        let mesh = chuck(extra, closed, |p| motion.apply((rig.chuck)(p)));
        let envelope = {
            let mut scene = ClearanceScene::new();
            scene
                .add_mesh("chuck", chipwise_contact::ObstacleKind::Fixture, &mesh, 2.)
                .unwrap();
            setup_envelope(&stock, &scene).unwrap()
        };
        (envelope, mesh)
    }

    /// Clocking the chuck and bar 50° about the table axis, and an oblique
    /// turn and shift of the whole part frame.
    fn motions(rig: &Rig) -> [(&'static str, Motion); 2] {
        [
            (
                "clocked",
                Motion {
                    turn: DQuat::from_axis_angle(rig.table, 50f64.to_radians()),
                    shift: Vec3::ZERO,
                },
            ),
            (
                "oblique",
                Motion {
                    turn: DQuat::from_axis_angle(
                        Vec3::new(1., 2., -0.5).normalize(),
                        37f64.to_radians(),
                    ),
                    shift: Vec3::new(12., -7., 5.),
                },
            ),
        ]
    }

    /// The envelope with each obstacle held only by the corners of the
    /// part-frame box around its hull.
    fn boxed(envelope: &SetupEnvelope) -> SetupEnvelope {
        let obstacles = envelope
            .obstacles
            .iter()
            .map(|(hull, margin)| {
                let points = hull.points();
                let min = points.iter().fold(points[0], |low, &p| low.min(p));
                let max = points.iter().fold(points[0], |high, &p| high.max(p));
                (Aabb3 { min, max }.into(), *margin)
            })
            .collect();
        SetupEnvelope {
            obstacles,
            ..envelope.clone()
        }
    }

    /// Clocking the chuck and bar 50° about the table axis, or moving the
    /// whole part frame obliquely, with the mounting compensated, moves
    /// nothing on the machine. The table sweep and the envelope's top along
    /// each direction stay where they were, on one table and on a
    /// trunnion. The same chuck held by its part-frame box moves with the
    /// frame, and a jaw that really reaches 1 mm further raises the sweep.
    #[test]
    fn table_sweep_and_envelope_tops_follow_the_part_not_its_frame() {
        let directions: Vec<Vec3> = (0..27)
            .map(|i| {
                Vec3::new(
                    (i % 3) as f64 - 1.,
                    (i / 3 % 3) as f64 - 1.,
                    (i / 9) as f64 - 1.,
                )
            })
            .filter_map(|v| v.try_normalize())
            .collect();
        for rig in rigs() {
            let sweep = |setup: &Setup, envelope: &SetupEnvelope| {
                table_sweep_top(&rig.machine, setup, envelope)
            };
            let (base, _) = moved(&rig, Motion::NONE, 0., true);
            let at_rest = sweep(&rig.setup, &base);
            let boxed_at_rest = sweep(&rig.setup, &boxed(&base));
            for (name, motion) in motions(&rig) {
                let context = format!("{} {name}", rig.name);
                let (envelope, _) = moved(&rig, motion, 0., true);
                let setup = motion.compensate(&rig.setup);
                let top = sweep(&setup, &envelope);
                assert!((top - at_rest).abs() < 1e-6, "{context}: {top} {at_rest}");
                for &u in &directions {
                    let turned = Unit3::new(motion.turn * u).unwrap();
                    let expected =
                        base.top(Unit3::new(u).unwrap()) + turned.get().dot(motion.shift);
                    let top = envelope.top(turned);
                    assert!(
                        (top - expected).abs() < 1e-6,
                        "{context} {u}: {top} {expected}"
                    );
                }
                // The box's corners move with the frame.
                let corners = sweep(&setup, &boxed(&envelope));
                assert!(
                    (corners - boxed_at_rest).abs() > 0.1,
                    "{context}: {corners}"
                );
            }
            let (longer, _) = moved(&rig, Motion::NONE, 1., true);
            let raised = sweep(&rig.setup, &longer);
            assert!(raised - at_rest > 0.5, "{}: {raised} {at_rest}", rig.name);
            if rig.name == "A table" {
                // The longest jaw's 38 mm reach and the 2 mm margin.
                assert!((at_rest - 40.).abs() < 1e-6, "{at_rest}");
                assert!((raised - 41.).abs() < 1e-6, "{raised}");
            }
        }
    }

    /// The highest work Z of each point turned about the machine's table
    /// axes, inner first, at sampled angles: independent of the bound.
    fn sampled_sweep(machine: &MachineModel, setup: &Setup, points: &[Point3]) -> f64 {
        let m = setup.work_from_part;
        let axes: Vec<_> = machine
            .rotaries()
            .iter()
            .map(|axis| (Vec3::from_array(axis.pivot), axis.direction.get()))
            .collect();
        // Every degree on one table, every 5° and 10° on two.
        let steps = if axes.len() == 1 { [360, 1] } else { [72, 36] };
        let [inner, outer] = [0, 1].map(|index| {
            (0..steps[index])
                .map(|step| {
                    axes.get(index).map_or(DQuat::IDENTITY, |&(_, direction)| {
                        let angle = std::f64::consts::TAU * step as f64 / steps[index] as f64;
                        DQuat::from_axis_angle(direction, angle)
                    })
                })
                .collect::<Vec<_>>()
        });
        let pivot = |index: usize| axes.get(index).map_or(Vec3::ZERO, |axis| axis.0);
        let mut top = f64::NEG_INFINITY;
        for &point in points {
            let work = Vec3::from_array(std::array::from_fn(|i| {
                Vec3::new(m[4 * i], m[4 * i + 1], m[4 * i + 2]).dot(point) + m[4 * i + 3]
            }));
            for &first in &inner {
                let turned = pivot(0) + first * (work - pivot(0));
                for &second in &outer {
                    top = top.max((pivot(1) + second * (turned - pivot(1))).z);
                }
            }
        }
        top
    }

    /// The sweep bound holds every sampled height of the bar's surface and
    /// of the chuck with its margin, through table turns sampled by turning
    /// each point about the machine's axes, on one table and on a trunnion,
    /// in the original, clocked and oblique frames. On one table, where the
    /// bound is exact, the samples come within their spacing of it. The bar
    /// alone sweeps lower than the corners of its box on both.
    #[test]
    fn table_sweep_top_holds_independently_sampled_swept_heights() {
        for rig in rigs() {
            let single = rig.machine.rotaries().len() == 1;
            for (name, motion) in [("at rest", Motion::NONE)].into_iter().chain(motions(&rig)) {
                let context = format!("{} {name}", rig.name);
                let (envelope, mesh) = moved(&rig, motion, 0., true);
                let setup = motion.compensate(&rig.setup);
                let (start, end, radius) = envelope.bar.unwrap();
                let along = (end - start).normalize();
                let (across, _) = Unit3::new(along).unwrap().any_orthonormal_pair();
                let surface: Vec<_> = (0..=10)
                    .flat_map(|station| {
                        (0..72).map(move |step| {
                            let turn =
                                DQuat::from_axis_angle(along, step as f64 * 5f64.to_radians());
                            start
                                + (end - start) * (station as f64 / 10.)
                                + turn * across.get() * radius
                        })
                    })
                    .collect();
                let bar = SetupEnvelope {
                    obstacles: Vec::new(),
                    ..envelope.clone()
                };
                let bound = table_sweep_top(&rig.machine, &setup, &bar);
                let round = sampled_sweep(&rig.machine, &setup, &surface);
                assert!(round <= bound + 1e-9, "{context} bar: {round} {bound}");
                if single {
                    assert!(bound - round < 0.1, "{context} bar: {round} {bound}");
                }
                let corners = SetupEnvelope {
                    bar: None,
                    ..bar.clone()
                };
                let corners = table_sweep_top(&rig.machine, &setup, &corners);
                assert!(bound < corners - 1., "{context}: {bound} {corners}");

                let bound = table_sweep_top(&rig.machine, &setup, &envelope);
                let sampled =
                    (sampled_sweep(&rig.machine, &setup, mesh.vertices()) + 2.).max(round);
                assert!(sampled <= bound + 1e-9, "{context}: {sampled} {bound}");
                if single {
                    assert!(bound - sampled < 0.01, "{context}: {sampled} {bound}");
                }
            }
        }
    }

    /// A closed mesh is held by the hull of its points: along each
    /// direction the envelope reaches its highest vertex and the margin,
    /// even after repeated changes of direction. A mesh missing a panel proves
    /// nothing about where its material ends and keeps its box.
    #[test]
    fn setup_envelope_holds_a_closed_mesh_by_its_hull_and_an_open_one_by_its_box() {
        let [rig, _] = rigs();
        for (name, motion) in [("at rest", Motion::NONE)].into_iter().chain(motions(&rig)) {
            let (closed, mesh) = moved(&rig, motion, 0., true);
            let (open, _) = moved(&rig, motion, 0., false);
            let (hull, _) = &closed.obstacles[0];
            assert_eq!(hull.points(), mesh.vertices(), "{name}");
            let bounds = mesh.bounds();
            for i in 0..64 {
                let cell = Vec3::new((i % 4) as f64, (i / 4 % 4) as f64, (i / 16) as f64);
                let u = Unit3::new(cell - 1.5).unwrap();
                let vertex = mesh
                    .vertices()
                    .iter()
                    .map(|&p| u.get().dot(p))
                    .fold(f64::NEG_INFINITY, f64::max);
                let corner = Hull::from(bounds).support(u);
                let reach = |envelope: &SetupEnvelope| {
                    let (hull, margin) = &envelope.obstacles[0];
                    hull.support(u) + margin
                };
                assert!((reach(&closed) - vertex - 2.).abs() < 1e-6, "{name} {u:?}");
                assert_eq!(reach(&open), corner + 2., "{name} {u:?}");
            }
        }
    }

    #[test]
    fn envelope_support_distinguishes_nearby_axes_across_clones() {
        let hull = Hull::new(vec![Vec3::X * 10_000., -Vec3::X * 100.]).unwrap();
        let other = hull.clone();
        let axis = |x| Unit3::new(Vec3::new(x, 0., 1.)).unwrap();
        for _ in 0..2 {
            assert_eq!(hull.support(Unit3::Z), 0.);
            assert_eq!(other.support(axis(1e-12)), 1e-8);
            assert_eq!(hull.support(axis(-1e-12)), 1e-10);
        }
    }
}
