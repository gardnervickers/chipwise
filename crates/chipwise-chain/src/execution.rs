//! Shared execution for batch and interactive clients.
use super::*;
use chipwise_contact::DistanceSource;
use chipwise_finding::{Class, Finding, Severity, code};
use chipwise_geom::{Aabb3, Vec3};
use chipwise_kinematics::{
    Joints, LoweringError,
    lower::{LowerControl, OperationStore, SetupEnvelope, lower_reusing, lower_with_control},
};
use chipwise_stockview::{StockBlank, StockSnapshot};
use sha2::{Digest as _, Sha256};
use std::sync::Arc;

/// Why a setup's toolpaths could not be lowered or posted.
#[derive(Debug)]
pub enum ChainError {
    /// Lowering refused the motion.
    Lowering(LoweringError),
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
                None => hash.update(b"blank"),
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
            let material = incoming.map(|stock| stock.material_fingerprint());
            by_op.insert(path.op.0.clone(), remembered(clearance, assembly, material));
        }
    }
    let mut options = LowerOptions {
        tolerance: input.tolerance,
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
        let SetupEnvelope {
            stock, obstacles, ..
        } = envelope.clone()?;
        if axes.is_empty() {
            options.xyz_entry_clearance_z =
                Some(xyz_setup_top(input.setup, stock, obstacles) + options.rewind_distance_mm);
        } else {
            options.table_clearance_z = Some(
                table_sweep_top(
                    input.machine,
                    input.setup,
                    stock,
                    input.stock.enclosing_blank(),
                    obstacles,
                ) + options.rewind_distance_mm,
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
    let lowered = match lowered {
        Err(LoweringError::MachineCollision { .. } | LoweringError::RepositionBlocked { .. })
            if collision_preview =>
        {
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
    Ok(LowerOutput {
        arcs,
        lowered,
        machine: input.machine.clone(),
        setup: input.setup.clone(),
        options,
        collision_preview,
    })
}

/// Boxes around the stock and each obstacle of the scene, with the round
/// bar the stock was cut from when it has one.
pub fn setup_envelope(
    stock: &dyn StockView,
    scene: &ClearanceScene<'_>,
) -> Result<SetupEnvelope, String> {
    // The distance source's box is the material box when its boundary
    // stays inside it, so only a boundary that may reach past it is built.
    let bounds = if stock.boundary_within_bounds() {
        stock.material_bounds()
    } else {
        let source = stock.distance_source().map_err(|e| e.to_string())?;
        source.bounds()
    }
    .ok_or("Missing stock clearance bounds")?;
    let obstacles = scene
        .obstacles()
        .map(|obstacle| {
            let bounds = obstacle
                .source
                .bounds()
                .ok_or_else(|| format!("Missing clearance bounds for {}", obstacle.name))?;
            Ok((
                bounds,
                obstacle.required_clearance + obstacle.allowance.max(0.0),
            ))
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

/// Highest projected stock or obstacle point in the work frame.
pub fn xyz_setup_top(
    setup: &Setup,
    stock: Aabb3,
    obstacles: impl IntoIterator<Item = (Aabb3, f64)>,
) -> f64 {
    let [x, y, z, offset] = setup.work_from_part[8..12].try_into().unwrap();
    let normal = Vec3::new(x, y, z);
    let support = |bounds: Aabb3| {
        normal.dot(Vec3::new(
            if x < 0.0 { bounds.min.x } else { bounds.max.x },
            if y < 0.0 { bounds.min.y } else { bounds.max.y },
            if z < 0.0 { bounds.min.z } else { bounds.max.z },
        ))
    };
    obstacles
        .into_iter()
        .fold(support(stock), |top, (bounds, margin)| {
            top.max(support(bounds) + margin)
        })
        + offset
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
    answers: std::sync::Mutex<std::collections::HashMap<Digest, Result<(), usize>>>,
    reused: std::sync::atomic::AtomicUsize,
    checked: std::sync::atomic::AtomicUsize,
}

impl ClearanceMemo {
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

/// Upper bound on the machine-aligned work Z of the mounted material
/// through every table turn. A single axis sweeps circles. For a trunnion,
/// bound the inner sweep by a sphere and move its centre about the outer
/// pivot. Maxima of this convex bound occur at corners of the source box.
fn table_sweep_top(
    machine: &MachineModel,
    setup: &Setup,
    stock: Aabb3,
    enclosure: Option<StockBlank>,
    obstacles: impl IntoIterator<Item = (Aabb3, f64)>,
) -> f64 {
    let axes = machine.rotaries();
    let inner = &axes[0];
    let pivot = Vec3::from_array(inner.pivot);
    let m = setup.work_from_part;
    let height = |point: Vec3| {
        let work = Vec3::from_array(std::array::from_fn(|i| {
            let row = &m[4 * i..];
            Vec3::new(row[0], row[1], row[2]).dot(point) + row[3]
        }));
        let delta = work - pivot;
        let direction = inner.direction.get();
        let centre = pivot + direction * direction.dot(delta);
        let radius = delta.cross(direction).length();
        if let Some(outer) = axes.get(1) {
            let base = Vec3::from_array(outer.pivot);
            base.z + centre.distance(base) + radius
        } else {
            centre.z + radius * direction.cross(Vec3::Z).length()
        }
    };
    // Rotating the corners of a round bar's box invents a square
    // section. On one table the maximum height of a point through all
    // turns is convex and 1-Lipschitz (a maximum of rigid projections).
    // The axis segment is bounded by its ends, the bar by the segment
    // plus its radius. This also covers a tilted or eccentric bar.
    let bar = match enclosure {
        Some(StockBlank::Cylinder { start, end, radius }) if axes.len() == 1 => {
            Some(height(start).max(height(end)) + radius)
        }
        _ => None,
    };
    let box_top = |bounds: Aabb3| {
        (0..8)
            .map(move |corner| {
                let point = std::array::from_fn(|i| {
                    if corner & (1 << i) == 0 {
                        bounds.min[i]
                    } else {
                        bounds.max[i]
                    }
                });
                height(Vec3::from_array(point))
            })
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let top = box_top(stock);
    let top = bar.map_or(top, |height| top.min(height));
    obstacles
        .into_iter()
        .fold(top, |z, (bounds, margin)| z.max(box_top(bounds) + margin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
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
        axis: Unit3,
        certified: [bool; 2],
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
        let paths = [crossings(axis, certified)];
        let indexes: BTreeMap<_, _> = index
            .map(|joints| ("rough".to_owned(), joints))
            .into_iter()
            .collect();
        let incoming = BTreeMap::new();
        let mut output = lower_program(
            LowerInput {
                paths: &paths,
                machine,
                setup,
                tolerance: ToleranceBudget::finishing(),
                scene: &ClearanceScene::new(),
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
        let post = |certified, held| post_crossings(machine, setup, index, axis, certified, held);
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
    fn round_bar_index_keeps_the_real_sweep_height_and_fixture_margin() {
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
        let bounds = stock.material_bounds().unwrap();
        let top = |fixtures: Vec<_>| {
            table_sweep_top(
                &machine,
                &Setup::default(),
                bounds,
                stock.enclosing_blank(),
                fixtures,
            )
        };
        // Eccentricity 5 mm plus the 13 mm radius.
        assert_eq!(top(vec![]), 18.);
        let jaw = Aabb3 {
            min: Point3::new(-55., -12., -16.),
            max: Point3::new(-49., 12., 16.),
        };
        assert_eq!(top(vec![(jaw, 2.)]), 22.);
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
        let top = super::table_sweep_top(&machine, &Default::default(), stock, None, [(jaw, 2.)]);
        assert_eq!(top, 15.);
    }
}
