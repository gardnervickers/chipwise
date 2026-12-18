//! Capability probes on small chart-local coupons through planning and machine lowering.

#[path = "matrix/compare.rs"]
mod compare;
#[path = "matrix/coupon.rs"]
mod coupon;
#[path = "matrix/prismatic.rs"]
mod prismatic;
#[path = "matrix/rotary.rs"]
mod rotary;
#[path = "matrix/steep_shallow.rs"]
mod steep_shallow;
#[path = "matrix/surface.rs"]
mod surface;
#[path = "matrix/twins.rs"]
mod twins;

use std::{
    any::Any,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    panic::AssertUnwindSafe,
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_camcore::{
    axis::{
        AxisCtx, AxisPolicy, AxisPolicyError, AxisRequest, Fixed, LeadLean, PassPoint, SolverAxes,
    },
    chart::{Chart, ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    link::{LinkOptions, StockLinking},
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
    select::Selection,
};
use chipwise_chain::{
    self as chain, Failure, FixtureMesh, LowerInput, LowerTool, PlanInput, Stage,
    capabilities::{AxisMode, ChartKind, Expect, Machine, Strategy},
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, GeomError, Point2, Point3, Polyline2, Region2, TriMesh, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Lowered, MachineModel, Setup, profiles};
use chipwise_ops_prismatic::{
    floor::{FloorDirection, FloorFinish, FloorOpeningMode, FloorOptions, FloorPattern},
    holes::{Hole, HoleKind, Holes},
};
use chipwise_stockview::{
    AnalyticStock, DexelSettings, DexelStock, StockError, StockModel, StockView,
};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath, ValidateOptions, ValidationError};

use coupon::Coupon;

// The gate's own grid, independent of the catalogue it checks. The profile
// names are the gate's references to the real profiles.
const CHARTS: [ChartKind; 3] = [ChartKind::Plane, ChartKind::Tilted, ChartKind::Cylinder];
const XYZ: &str = "xyz";
const XYZA: &str = "xyza-table";
const XYZAC: &str = "xyzac-table-table";
const MACHINES: [(Machine, &str); 3] = [
    (Machine::Xyz, XYZ),
    (Machine::XyzaTable, XYZA),
    (Machine::XyzacTableTable, XYZAC),
];

/// Axis cases probed on a chart, each marked whether every strategy must
/// claim it. Only the cylinder has solver-owned probes, and they are optional.
fn probed_axes(kind: ChartKind) -> &'static [(AxisMode, bool)] {
    match kind {
        ChartKind::Plane | ChartKind::Tilted => {
            &[(AxisMode::Fixed, true), (AxisMode::LeadLean, true)]
        }
        ChartKind::Cylinder => &[
            (AxisMode::Fixed, true),
            (AxisMode::LeadLean, true),
            (AxisMode::SolverOwned, false),
        ],
    }
}

/// The family of real inputs a strategy plans from, which decides the cells
/// the gate probes it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Domain {
    /// Any chart, with a requested fixed or leaned axis.
    Grid,
    /// A wrap frame about the rotary that carries a bar: only its cylinder,
    /// with the tool axis held by the pattern's own radial poses or by a
    /// guide policy following the radial field.
    Rotary,
}

/// The gate's own choice of domain for each strategy, kept apart from the
/// catalogue. A new strategy must be given one here.
fn domain(strategy: Strategy) -> Domain {
    match strategy {
        Strategy::Facing
        | Strategy::Contour
        | Strategy::StockContour
        | Strategy::Trace
        | Strategy::Holes
        | Strategy::Floor
        | Strategy::Wall
        | Strategy::Chamfer
        | Strategy::Slot
        | Strategy::Parallel
        | Strategy::Waterline
        | Strategy::SteepShallow
        | Strategy::Scallop
        | Strategy::Rest
        | Strategy::RestRough
        | Strategy::Pencil
        | Strategy::Swarf => Domain::Grid,
        Strategy::WrappedPocket
        | Strategy::WrappedTrace
        | Strategy::RotaryRough
        | Strategy::RotaryFinish => Domain::Rotary,
    }
}

/// Every strategy in a domain, in matrix order.
fn in_domain(wanted: Domain) -> Vec<Strategy> {
    Strategy::ALL
        .iter()
        .copied()
        .filter(|&strategy| domain(strategy) == wanted)
        .collect()
}

/// The chart and axis cases probed in a domain, each marked whether every
/// strategy in it must claim the cell on every machine.
fn probed_cells(domain: Domain) -> Vec<(ChartKind, AxisMode, bool)> {
    match domain {
        Domain::Grid => CHARTS
            .iter()
            .flat_map(|&kind| {
                probed_axes(kind)
                    .iter()
                    .map(move |&(axis, required)| (kind, axis, required))
            })
            .collect(),
        Domain::Rotary => rotary::AXES
            .iter()
            .map(|&axis| (ChartKind::Cylinder, axis, true))
            .collect(),
    }
}

type Claim = (ChartKind, AxisMode, Machine, Expect);
type Cell = (Strategy, ChartKind, AxisMode, Machine);

/// Match each probed cell to its claim. Every required cell of the
/// strategy's domain is probed, with `None` when no claim covers it, and an
/// optional cell only when claimed. Also returns the errors found without
/// probing: a strategy listed twice, a duplicate claim and a claim no probe
/// of its domain would check.
fn claimed_cells<'a>(
    strategies: &[Strategy],
    claims: impl Fn(Strategy) -> &'a [Claim],
) -> (HashMap<Cell, Option<Expect>>, Vec<String>) {
    let mut errors = Vec::new();
    let mut listed = Vec::new();
    let mut declared = HashMap::new();
    for &strategy in strategies {
        if listed.contains(&strategy) {
            errors.push(format!("{strategy:?} listed twice"));
            continue;
        }
        listed.push(strategy);
        for &(chart, axis, machine, expect) in claims(strategy) {
            let cell = (strategy, chart, axis, machine);
            if declared.insert(cell, expect).is_some() {
                errors.push(format!("duplicate row for {cell:?}"));
            }
        }
    }
    let mut probed = HashMap::new();
    for strategy in listed {
        for (kind, axis, required) in probed_cells(domain(strategy)) {
            for (machine, _) in MACHINES {
                let cell = (strategy, kind, axis, machine);
                let claim = declared.remove(&cell);
                if required || claim.is_some() {
                    probed.insert(cell, claim);
                }
            }
        }
    }
    errors.extend(
        declared
            .keys()
            .map(|cell| format!("no probe for claimed {cell:?}")),
    );
    errors.sort();
    (probed, errors)
}

/// Why a probed cell fails the gate, if it does. A required cell without a
/// claim always fails, naming what its probe observed so the row is written
/// from evidence.
fn cell_failure(cell: Cell, claim: Option<Expect>, actual: &Observation) -> Option<String> {
    match claim {
        Some(expect) => actual
            .mismatch(expect)
            .map(|mismatch| format!("{cell:?} {mismatch}")),
        None => Some(format!(
            "add a row for {cell:?}, observed {}",
            actual.detail()
        )),
    }
}

const NO_PATH: &str = "planning succeeded without a path";
const NO_CUTS: &str = "planning succeeded without cutting moves";
const LOST_CUTS: &str = "lowering returned no cutting moves";
const SOLVER_AXES_LOST: &str = "canonical cutting axes do not match the cylindrical solver";
const LOWERED_SOLVER_AXES_LOST: &str = "lowered cutting axes do not match the cylindrical solver";
const FIXED_AXIS_IGNORED: &str = "cutting axes depart from the requested Fixed axis";
const LOWERED_FIXED_AXIS_LOST: &str = "lowered cutting axes depart from the requested Fixed axis";
const LEAD_LEAN_IGNORED: &str = "planner returned cuts without evaluating LeadLean";

// Keep a guide policy's real requests and distinguish a bypass from legal
// machine projection of a flexible request back onto a fixed machine axis.
struct Observed<P> {
    policy: P,
    evaluated: AtomicBool,
}

impl<P> Observed<P> {
    fn new(policy: P) -> Self {
        Self {
            policy,
            evaluated: AtomicBool::new(false),
        }
    }
}

impl<P: AxisPolicy> AxisPolicy for Observed<P> {
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        self.evaluated.store(true, Ordering::Relaxed);
        self.policy.axis(at, ctx)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        self.evaluated.store(true, Ordering::Relaxed);
        self.policy.try_axis(at, ctx)
    }

    fn needs_contact_normal(&self) -> bool {
        self.policy.needs_contact_normal()
    }

    fn prefers_source_normal(&self) -> bool {
        self.policy.prefers_source_normal()
    }
}

/// What a passing probe planned and lowered, kept for twin comparison.
#[derive(Debug)]
struct Passed {
    /// The canonical path as validated and lowered.
    path: Toolpath,
    lowered: Lowered,
    /// The mounting the motion was lowered for, seated on the table.
    seated: Setup,
}

impl Default for Passed {
    fn default() -> Self {
        Self {
            path: Toolpath {
                op: OpId(String::new()),
                tool: ToolId(String::new()),
                spans: Vec::new(),
                tolerance: Default::default(),
            },
            lowered: Lowered::default(),
            seated: Setup::default(),
        }
    }
}

/// A pass reads as its lowered program where only lowered motion is checked.
impl std::ops::Deref for Passed {
    type Target = Lowered;

    fn deref(&self) -> &Lowered {
        &self.lowered
    }
}

#[derive(Debug)]
enum Observation {
    /// Carries the planned and lowered job for twin comparison.
    Pass(Box<Passed>),
    Refuse(Failure),
    Gap(&'static str),
    Invalid(Vec<ValidationError>),
    Configure(Failure),
    Panic(String),
    /// The modes of one strategy observed differently on the same cell,
    /// each named with its outcome. Only a claim naming each mode's own
    /// outcome, in the same order, stands for them.
    Modes(Vec<(&'static str, Observation)>),
}

fn refusal_code(error: &Failure) -> Option<&str> {
    error
        .finding
        .as_deref()
        .map(|finding| finding.code.as_str())
}

fn refusal_detail(error: &Failure) -> String {
    match refusal_code(error) {
        Some(code) => format!("refusal code {code} ({error})"),
        None => format!("refusal without a typed finding ({error})"),
    }
}

impl Observation {
    /// Why this observation does not satisfy the claim. Only the exact typed
    /// code satisfies a refusal claim; stage and message never stand in for it.
    fn mismatch(&self, claim: Expect) -> Option<String> {
        let satisfied = match (self, claim) {
            (Self::Pass(_), Expect::Pass) => true,
            (Self::Refuse(error), Expect::RefuseCode(expected)) => {
                refusal_code(error) == Some(expected)
            }
            (Self::Modes(observed), Expect::Modes(claimed)) => {
                observed.len() == claimed.len()
                    && observed
                        .iter()
                        .zip(claimed)
                        .all(|((name, actual), (mode, expect))| {
                            name == mode && actual.mismatch(*expect).is_none()
                        })
            }
            _ => false,
        };
        (!satisfied).then(|| format!("expected {claim}, got {}", self.detail()))
    }

    fn detail(&self) -> String {
        match self {
            Self::Pass(_) => "pass".into(),
            Self::Refuse(error) => refusal_detail(error),
            Self::Configure(error) => format!("invalid probe, {}", refusal_detail(error)),
            Self::Gap(reason) => (*reason).into(),
            Self::Invalid(errors) => format!("canonical validation errors: {errors:?}"),
            Self::Panic(message) => format!("panic: {message}"),
            Self::Modes(modes) => {
                let modes: Vec<_> = modes
                    .iter()
                    .map(|(name, actual)| format!("{name}: {}", actual.detail()))
                    .collect();
                format!("modes differ: {}", modes.join("; "))
            }
        }
    }

    fn symbol(&self) -> char {
        match self {
            Self::Pass(_) => 'P',
            Self::Refuse(error) if error.finding.is_some() => 'R',
            Self::Refuse(_) => 'U',
            Self::Gap(FIXED_AXIS_IGNORED) => 'F',
            Self::Gap(LEAD_LEAN_IGNORED) => 'L',
            Self::Gap(_) | Self::Panic(_) => 'G',
            Self::Invalid(_) | Self::Configure(_) => '?',
            Self::Modes(_) => 'M',
        }
    }
}

#[derive(Clone, Copy)]
struct Probe<'scene> {
    strategy: Strategy,
    kind: ChartKind,
    chart: &'scene dyn Chart,
    axis: Unit3,
    axis_case: AxisMode,
    policy: &'scene dyn AxisPolicy,
    part: &'scene TriMesh,
    bvh: &'scene Bvh<'scene>,
    fixtures: &'scene [FixtureMesh<'scene>],
    /// The coupon's uncut blank. Planning reads it as is, or the in-process
    /// stock built on it when the pattern certifies against rolling stock.
    stock: &'scene AnalyticStock,
    region: &'scene Region2,
    rotation: DQuat,
    machine: &'scene MachineModel,
    setup: &'scene Setup,
    tolerance: ToleranceBudget,
    /// The rotary a wrapped probe turns about. Its cutting poses, canonical
    /// and lowered, must then follow the radial field in place of the
    /// grid's axis checks.
    wrap: Option<rotary::Wrap>,
}

impl<'scene> Probe<'scene> {
    fn plan<'a>(
        &'a self,
        pattern: &'a dyn Pattern,
        shape: CutterShape,
        links: LinkOptions,
        configure: impl FnOnce(&mut OpInput<'a>),
    ) -> Observation {
        self.plan_with(pattern, shape, links, configure, plan_and_link)
    }

    fn plan_selected<'a>(
        &'a self,
        pattern: &'a dyn Pattern,
        shape: CutterShape,
        links: LinkOptions,
        selection: &Selection,
        configure: impl FnOnce(&mut OpInput<'a>),
    ) -> Observation {
        self.plan_with(pattern, shape, links, configure, |job, input| {
            plan_and_link(&job.with_selection(selection).as_input(), input)
        })
    }

    fn plan_with<'a>(
        &'a self,
        pattern: &'a dyn Pattern,
        shape: CutterShape,
        links: LinkOptions,
        configure: impl FnOnce(&mut OpInput<'a>),
        planner: impl FnOnce(
            &OpInput<'_>,
            PlanInput<'_, 'scene>,
        ) -> Result<(Option<Toolpath>, ClearanceScene<'scene>), Failure>,
    ) -> Observation {
        let cutter = Cutter::new(shape, 3.0).unwrap();
        let shank_diameter = 2.0 * cutter.profile().max_radius();
        let assembly = Assembly::new(
            cutter,
            AssemblyGeometry {
                stickout: 4.0,
                shank_diameter,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let mut job = OpInput {
            op: OpId(format!("matrix/{:?}", self.strategy)),
            tool: ToolId("matrix-cutter".into()),
            chart: self.chart,
            region: Some(self.region),
            pattern,
            policy: self.policy,
            projection: Default::default(),
            fit_located_arcs: false,
            collision_response: CollisionResponse::Fail,
            allowance: 0.0,
            depth: 0.0,
            feeds: MoveFeeds {
                cut: 240.0,
                lead: 120.0,
                plunge: 80.0,
                ramp: 120.0,
                link: 240.0,
                retract: 180.0,
                rapid: None,
            },
            clearance_margin: 1.0,
            parameters: Default::default(),
        };
        configure(&mut job);
        // Rolling finish-stock limits certify each pass against the stock its
        // predecessors left, which only a model that commits cuts can hold.
        // The app always plans on one; the coupon's exact blank cannot.
        let committed;
        let stock: &dyn StockView = if rolls_stock(&links) {
            committed = match in_process_stock(self.stock, self.tolerance) {
                Ok(stock) => stock,
                Err(error) => return Observation::Configure(error),
            };
            &committed
        } else {
            self.stock
        };
        let input = PlanInput {
            part: self.part,
            fixtures: self.fixtures,
            assembly: &assembly,
            machine: self.machine,
            setup: self.setup,
            tolerance: self.tolerance,
            stock,
            link_options: links,
            cancellation: Default::default(),
        };
        let (path, scene) = match planner(&job, input) {
            Ok(result) => result,
            Err(error) if error.stage == Stage::Configure => return Observation::Configure(error),
            Err(error) => return Observation::Refuse(error),
        };
        let Some(path) = path else {
            return Observation::Gap(NO_PATH);
        };
        if !has_cuts(&path) {
            return Observation::Gap(NO_CUTS);
        }
        if let Err(errors) = path.validate(&ValidateOptions {
            budget: self.tolerance,
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        }) {
            return Observation::Invalid(errors);
        }
        let tools = BTreeMap::from([(
            path.tool.0.clone(),
            LowerTool {
                assembly: &assembly,
                axis_lever_mm: None,
            },
        )]);
        let lowered_cut = if path
            .spans
            .iter()
            .any(|span| matches!(span, Span::Cycle { .. }))
        {
            MoveKind::Plunge
        } else {
            MoveKind::Cut
        };
        let axis_gap = match (self.wrap, self.axis_case) {
            (Some(wrap), _) => wrap.canonical_gap(self, &path),
            (None, AxisMode::Fixed) if !has_fixed_cuts(&path, self.axis) => {
                Some(FIXED_AXIS_IGNORED)
            }
            (None, AxisMode::SolverOwned) if !has_cylindrical_solver_axes(&path, self.strategy) => {
                Some(SOLVER_AXES_LOST)
            }
            _ => None,
        };
        match chain::lower(LowerInput {
            paths: std::slice::from_ref(&path),
            machine: self.machine,
            setup: self.setup,
            tolerance: self.tolerance,
            scene: &scene,
            stock,
            tools: &tools,
        }) {
            Ok(lowered) => {
                // The mounting the motion was lowered for, seated on the table.
                let (lowered, _, seated, _) = lowered.into_parts();
                let gap = if !lowered.moves().any(|motion| motion.semantic == lowered_cut) {
                    Some(LOST_CUTS)
                } else if axis_gap.is_some() {
                    axis_gap
                } else if let Some(wrap) = self.wrap {
                    wrap.lowered_gap(self, &lowered, &seated)
                } else if self.axis_case == AxisMode::SolverOwned
                    && !self.has_lowered_solver_axes(&lowered)
                {
                    Some(LOWERED_SOLVER_AXES_LOST)
                } else if self.axis_case == AxisMode::Fixed
                    && !has_lowered_fixed_cuts(
                        self.machine,
                        &seated,
                        &lowered,
                        lowered_cut,
                        self.axis,
                    )
                {
                    Some(LOWERED_FIXED_AXIS_LOST)
                } else {
                    None
                };
                match gap {
                    Some(gap) => Observation::Gap(gap),
                    None => Observation::Pass(Box::new(Passed {
                        path,
                        lowered,
                        seated,
                    })),
                }
            }
            Err(error) => Observation::Refuse(error),
        }
    }

    fn has_lowered_solver_axes(&self, path: &Lowered) -> bool {
        let kinematics = self
            .machine
            .kinematics(self.setup)
            .expect("kinematics for the successfully lowered setup");
        let mut axes = path
            .moves()
            .filter(|motion| motion.semantic == MoveKind::Cut)
            .map(|motion| {
                [motion.from, motion.to]
                    .map(|joints| Vec3::from_array(kinematics.forward(joints).axis))
            });
        match self.strategy {
            Strategy::Trace => axes.any(|[from, to]| from.distance(to) > 1e-6),
            Strategy::Swarf => axes.flatten().all(|axis| axis.dot(Vec3::X) > 0.99999),
            _ => false,
        }
    }

    fn run(&self) -> Observation {
        match self.strategy {
            Strategy::Facing
            | Strategy::Contour
            | Strategy::StockContour
            | Strategy::Trace
            | Strategy::Holes
            | Strategy::Floor
            | Strategy::Wall
            | Strategy::Chamfer
            | Strategy::Slot => prismatic::run(self.strategy, self),
            Strategy::Parallel
            | Strategy::Waterline
            | Strategy::Scallop
            | Strategy::Rest
            | Strategy::RestRough
            | Strategy::Pencil
            | Strategy::Swarf => surface::run(self.strategy, self),
            Strategy::SteepShallow => steep_shallow::run(self),
            Strategy::WrappedPocket
            | Strategy::WrappedTrace
            | Strategy::RotaryRough
            | Strategy::RotaryFinish => {
                unreachable!("rotary strategies are probed mode by mode in matrix/rotary.rs")
            }
        }
    }
}

/// Whether `links` certify passes against the stock their predecessors left,
/// so planning runs on [in_process_stock] rather than the exact blank.
fn rolls_stock(links: &LinkOptions) -> bool {
    links.stock.finish.is_some() && links.stock.linking == StockLinking::Rolling
}

/// The app's dexel stock on the coupon's uncut blank, at the pitch the app's
/// stock builder asks for: the tolerance times sqrt(2), or a 128th of the
/// blank's longest side when that is finer. The rule is restated here because
/// the gate does not depend on the app. Its scope is a coupon: a blank a few
/// centimetres across always fits the model at that pitch, so the app's
/// fitting and coarsening of large blanks never apply, and a blank that does
/// not fit fails as an invalid probe rather than running coarser.
fn in_process_stock(
    stock: &AnalyticStock,
    tolerance: ToleranceBudget,
) -> Result<DexelStock, Failure> {
    let configure = |error: StockError| Failure {
        stage: Stage::Configure,
        detail: error.to_string(),
        plan_error: None,
        finding: Some(Box::new(error.finding())),
    };
    let size = StockModel::bounds(stock).extent().max_element();
    let tolerance = tolerance.total();
    let settings = DexelSettings {
        spacing: Some((tolerance * 2.0_f64.sqrt()).min(size / 128.0)),
        finish_tolerance: tolerance,
    };
    DexelStock::from_blank(stock.blank(), None, settings).map_err(configure)
}

/// The operation's draft: the probe validates and lowers it as planned.
fn plan_and_link<'scene>(
    job: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<(Option<Toolpath>, ClearanceScene<'scene>), Failure> {
    chain::draft_and_link(job, input).map(|draft| (Some(draft.path), draft.scene))
}

fn has_cuts(path: &Toolpath) -> bool {
    path.spans.iter().any(|span| match span {
        Span::ConstantAxis { moves, .. } => moves.iter().any(|m| m.kind == MoveKind::Cut),
        Span::Spline { kind, .. } => *kind == MoveKind::Cut,
        Span::Simultaneous { samples, .. } => {
            // Sample zero carries metadata for the first arriving segment.
            samples
                .iter()
                .skip(1)
                .any(|sample| sample.kind == MoveKind::Cut)
        }
        Span::Cycle { holes, .. } => !holes.is_empty(),
        Span::Reposition { .. } | Span::Event(_) => false,
    })
}

fn has_fixed_cuts(path: &Toolpath, expected: Unit3) -> bool {
    let aligned = |actual: &Unit3| actual.angle_to(&expected) < 1e-6;
    path.spans.iter().all(|span| match span {
        Span::ConstantAxis { axis, moves } => {
            !moves.iter().any(|m| m.kind == MoveKind::Cut) || aligned(axis)
        }
        Span::Spline { axis, kind, .. } => *kind != MoveKind::Cut || aligned(axis),
        Span::Cycle { axis, .. } => aligned(axis),
        Span::Simultaneous { samples, .. } => samples.windows(2).all(|pair| {
            pair[1].kind != MoveKind::Cut || (aligned(&pair[0].axis) && aligned(&pair[1].axis))
        }),
        Span::Reposition { .. } | Span::Event(_) => true,
    })
}

/// Whether every lowered move of the cutting kind holds `expected` at both
/// ends, sign included, as the machine's forward kinematics read its joints
/// through the mounting the motion was lowered for. The canonical axis is
/// the chart's own; this is the axis the machine then holds.
fn has_lowered_fixed_cuts(
    machine: &MachineModel,
    seated: &Setup,
    path: &Lowered,
    cut: MoveKind,
    expected: Unit3,
) -> bool {
    let kinematics = machine
        .kinematics(seated)
        .expect("kinematics for the successfully lowered setup");
    path.moves()
        .filter(|motion| motion.semantic == cut)
        .flat_map(|motion| [motion.from, motion.to])
        .all(|joints| {
            Unit3::new(Vec3::from_array(kinematics.forward(joints).axis))
                .is_some_and(|axis| axis.angle_to(&expected) < 1e-6)
        })
}

fn has_cylindrical_solver_axes(path: &Toolpath, strategy: Strategy) -> bool {
    match strategy {
        Strategy::Trace => path.spans.iter().any(|span| {
            let Span::Simultaneous { samples, .. } = span else {
                return false;
            };
            samples.windows(2).any(|pair| {
                pair[1].kind == MoveKind::Cut && pair[0].axis.angle_to(&pair[1].axis) > 1e-6
            })
        }),
        // The coupon's lower and upper rails rise along +X, so the swarf
        // tool points along the cylinder axis even though the chart is radial.
        Strategy::Swarf => has_fixed_cuts(path, Unit3::X),
        _ => false,
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).into()
    } else {
        "non-string panic payload".into()
    }
}

#[test]
fn strategy_capability_matrix() {
    // Claim errors fail the gate after every probe has still run.
    let strategies = in_domain(Domain::Grid);
    let (claims, mut failures) = claimed_cells(&strategies, Strategy::claims);

    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let machines = MACHINES.map(|(machine, name)| (machine, profiles::named(name).unwrap()));
    let setup = Setup::default();
    let headings = [
        "Z Fixed",
        "Z LeadLean",
        "Tilted Fixed",
        "Tilted LeadLean",
        "Cylinder Fixed",
        "Cylinder LeadLean",
        "Cylinder Solver",
    ];
    let mut table = format!("{:<14}", "Strategy");
    for heading in headings {
        write!(&mut table, " | {heading:<17}").unwrap();
    }
    for strategy in strategies {
        write!(&mut table, "\n{:<14}", strategy.name()).unwrap();
        for kind in CHARTS {
            let coupon = Coupon::new(strategy, kind, tolerance);
            let bvh = Bvh::new(&coupon.part);
            let fixed = Fixed(coupon.axis);
            let lead_lean = Observed::new(LeadLean {
                lead: 0.0,
                lean: 4.0_f64.to_radians(),
            });
            for &(axis, _) in probed_axes(kind) {
                let mut results = String::new();
                let policy: &dyn AxisPolicy = match axis {
                    AxisMode::Fixed => &fixed,
                    AxisMode::LeadLean => &lead_lean,
                    AxisMode::SolverOwned => &SolverAxes,
                    AxisMode::Radial => unreachable!("the grid has no radial probe"),
                };
                for (catalogued, machine) in &machines {
                    let cell = (strategy, kind, axis, *catalogued);
                    // Only an optional cell without a claim goes unprobed.
                    let Some(&claim) = claims.get(&cell) else {
                        results.push('-');
                        continue;
                    };
                    lead_lean.evaluated.store(false, Ordering::Relaxed);
                    let probe = Probe {
                        strategy,
                        kind,
                        chart: coupon.chart.as_ref(),
                        axis: coupon.axis,
                        axis_case: axis,
                        policy,
                        part: &coupon.part,
                        bvh: &bvh,
                        fixtures: &[],
                        stock: &coupon.stock,
                        region: &coupon.region,
                        rotation: coupon.rotation,
                        machine,
                        setup: &setup,
                        tolerance,
                        wrap: None,
                    };
                    let actual = std::panic::catch_unwind(AssertUnwindSafe(|| probe.run()))
                        .unwrap_or_else(|payload| Observation::Panic(panic_message(payload)));
                    let actual = if axis == AxisMode::LeadLean
                        && matches!(actual, Observation::Pass(_))
                        && !lead_lean.evaluated.load(Ordering::Relaxed)
                    {
                        Observation::Gap(LEAD_LEAN_IGNORED)
                    } else {
                        actual
                    };
                    results.push(actual.symbol());
                    failures.extend(cell_failure(cell, claim, &actual));
                }
                write!(&mut table, " | {results:<17}").unwrap();
            }
        }
    }
    eprintln!(
        "Machine order within each cell: {}\n\
         P = Pass, R = typed Refuse, U = Refuse without a finding, F/L/G = Gap, \
         ? = invalid probe, - = optional cell without a claim\n\
         F = {FIXED_AXIS_IGNORED}\n\
         L = {LEAD_LEAN_IGNORED}\n\
         {table}",
        MACHINES.map(|(_, name)| name).join(", "),
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn catalogue_names_profiles_and_supported_cells() {
    let mut listed = HashSet::new();
    for &strategy in Strategy::ALL {
        assert!(listed.insert(strategy), "{strategy:?} listed twice");
        assert_eq!(strategy.name(), format!("{strategy:?}"));
        let passing: Vec<_> = strategy
            .claims()
            .iter()
            .filter(|claim| claim.3 == Expect::Pass)
            .map(|&(chart, axis, machine, _)| (chart, axis, machine))
            .collect();
        let supported = strategy.supported();
        let unique: HashSet<_> = supported.iter().collect();
        assert_eq!(unique.len(), supported.len(), "{strategy:?} repeats a cell");
        assert_eq!(
            unique,
            passing.iter().collect(),
            "{strategy:?} supports exactly its passing claims"
        );
    }
    // The catalogue's profile names must load the profiles the gate probes.
    for (machine, name) in MACHINES {
        assert_eq!(machine.profile(), name);
        profiles::named(machine.profile()).unwrap();
    }
}

#[test]
fn every_declared_cell_is_probed_once() {
    use AxisMode::{Fixed, LeadLean, Radial, SolverOwned};
    use ChartKind::{Cylinder, Plane, Tilted};
    use Machine::{Xyz, XyzaTable, XyzacTableTable};

    let strategy = Strategy::ALL[0];
    let mut complete = Vec::new();
    for kind in CHARTS {
        for axis in [Fixed, LeadLean] {
            for (machine, _) in MACHINES {
                complete.push((kind, axis, machine, Expect::Pass));
            }
        }
    }
    complete.push((Cylinder, SolverOwned, XyzacTableTable, Expect::Pass));
    let (probed, errors) = claimed_cells(&[strategy], |_| complete.as_slice());
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(probed.len(), 19);
    assert!(probed.values().all(Option::is_some));
    assert!(probed.contains_key(&(strategy, Cylinder, SolverOwned, XyzacTableTable)));
    assert!(!probed.contains_key(&(strategy, Cylinder, SolverOwned, XyzaTable)));

    // A missing required cell, a repeated cell with another expectation, and
    // claims on axis cases the gate does not probe. The missing cell is still
    // probed; the others fail without a probe.
    let mut broken = complete.clone();
    broken.retain(|claim| claim.0 != Tilted || claim.1 != LeadLean || claim.2 != Xyz);
    broken.push((Plane, Fixed, Xyz, Expect::RefuseCode("plan.unreachable")));
    broken.push((Cylinder, Radial, XyzaTable, Expect::Pass));
    broken.push((Plane, SolverOwned, Xyz, Expect::Pass));
    let name = format!("{strategy:?}");
    let (probed, errors) = claimed_cells(&[strategy], |_| broken.as_slice());
    assert_eq!(
        errors,
        [
            format!("duplicate row for ({name}, Plane, Fixed, Xyz)"),
            format!("no probe for claimed ({name}, Cylinder, Radial, XyzaTable)"),
            format!("no probe for claimed ({name}, Plane, SolverOwned, Xyz)"),
        ]
    );
    assert_eq!(probed.len(), 19);
    assert_eq!(probed[&(strategy, Tilted, LeadLean, Xyz)], None);

    // A strategy listed twice is refused once, and probed once, whether or
    // not it has claims.
    let unclaimed: &[Claim] = &[];
    for rows in [complete.as_slice(), unclaimed] {
        let (probed, errors) = claimed_cells(&[strategy, strategy], |_| rows);
        assert_eq!(errors, [format!("{name} listed twice")]);
        assert_eq!(probed.len(), if rows.is_empty() { 18 } else { 19 });
    }
}

#[test]
fn missing_coverage_reports_the_observed_outcome_and_fails() {
    use AxisMode::{Fixed, LeadLean, SolverOwned};
    use ChartKind::{Cylinder, Tilted};
    use Machine::{XyzaTable, XyzacTableTable};
    use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage as PlanStage};

    // Grid strategies with no claims at all: every required cell is probed
    // with no expectation, no optional cell is, and nothing fails before
    // probing.
    let grid = in_domain(Domain::Grid);
    let [first, .., last] = grid.as_slice() else {
        unreachable!("the grid lists several strategies")
    };
    let unclaimed: &[Claim] = &[];
    let (probed, errors) = claimed_cells(&[*first, *last], |_| unclaimed);
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(probed.len(), 2 * 18);
    assert!(probed.values().all(Option::is_none));
    assert!(!probed.keys().any(|cell| cell.2 == SolverOwned));

    // A claimed strategy beside one missing a single required cell: only that
    // cell lacks an expectation, and the unclaimed solver cells stay unprobed.
    let mut complete = Vec::new();
    for kind in CHARTS {
        for axis in [Fixed, LeadLean] {
            for (machine, _) in MACHINES {
                complete.push((kind, axis, machine, Expect::Pass));
            }
        }
    }
    let partial: Vec<_> = complete
        .iter()
        .copied()
        .filter(|claim| (claim.0, claim.1, claim.2) != (Cylinder, LeadLean, XyzacTableTable))
        .collect();
    let (probed, errors) = claimed_cells(&[*first, *last], |strategy| {
        if strategy == *last {
            partial.as_slice()
        } else {
            complete.as_slice()
        }
    });
    assert_eq!(errors, Vec::<String>::new());
    assert_eq!(probed.len(), 2 * 18);
    let missing: Vec<_> = probed.iter().filter(|(_, claim)| claim.is_none()).collect();
    assert_eq!(
        missing,
        [(&(*last, Cylinder, LeadLean, XyzacTableTable), &None)]
    );

    // A missing cell fails whatever its probe observed, and names the outcome:
    // a pass, the exact typed code, or the error that is neither.
    let unsupported = PlanError::new(
        &OpId("matrix/probe".into()),
        PlanStage::Pattern,
        None,
        PlanErrorKind::UnsupportedChart,
        "Unsupported chart",
    );
    let refuse = |stage, typed: bool| Failure {
        stage,
        detail: unsupported.to_string(),
        finding: typed.then(|| Box::new(unsupported.finding())),
        plan_error: Some(Box::new(unsupported.clone())),
    };
    let cell = (*last, Tilted, Fixed, XyzaTable);
    let row = format!("add a row for ({last:?}, Tilted, Fixed, XyzaTable), observed");
    let observed = |actual: Observation| cell_failure(cell, None, &actual).unwrap();
    assert_eq!(
        observed(Observation::Pass(Box::default())),
        format!("{row} pass")
    );
    assert_eq!(
        observed(Observation::Refuse(refuse(Stage::Plan, true))),
        format!(
            "{row} refusal code plan.unsupported_chart \
             (Plan: matrix/probe (Pattern) — Unsupported chart)"
        )
    );
    assert_eq!(
        observed(Observation::Refuse(refuse(Stage::Lower, false))),
        format!(
            "{row} refusal without a typed finding \
             (Lower: matrix/probe (Pattern) — Unsupported chart)"
        )
    );
    assert!(
        observed(Observation::Configure(refuse(Stage::Configure, true))).starts_with(&format!(
            "{row} invalid probe, refusal code plan.unsupported_chart"
        ))
    );
    assert_eq!(
        observed(Observation::Gap(NO_CUTS)),
        format!("{row} {NO_CUTS}")
    );
    assert_eq!(
        observed(Observation::Panic("boom".into())),
        format!("{row} panic: boom")
    );

    // The same observations under a matching claim pass, and under another
    // claim report the mismatch, not missing coverage.
    let code = Expect::RefuseCode("plan.unsupported_chart");
    let typed = || Observation::Refuse(refuse(Stage::Plan, true));
    let pass = Observation::Pass(Box::default());
    assert_eq!(cell_failure(cell, Some(Expect::Pass), &pass), None);
    assert_eq!(cell_failure(cell, Some(code), &typed()), None);
    assert_eq!(
        cell_failure(cell, Some(Expect::Pass), &typed()),
        Some(format!(
            "({last:?}, Tilted, Fixed, XyzaTable) expected pass, got refusal code \
             plan.unsupported_chart (Plan: matrix/probe (Pattern) — Unsupported chart)"
        ))
    );
}

#[test]
fn refusal_claims_require_the_exact_typed_code() {
    use chipwise_camcore::pipeline::{
        EntryBlock, LinkRefusal, PlanError, PlanErrorKind, Stage as PlanStage,
    };

    // Same op, stage, kind and message; only the link evidence picks the code.
    let entry = |block| {
        let mut error = PlanError::new(
            &OpId("matrix/probe".into()),
            PlanStage::Linking,
            None,
            PlanErrorKind::NoAdmissibleEntry,
            "No admissible entry",
        );
        error.link_refusal = Some(LinkRefusal::Entry {
            block,
            stock_above_tip_mm: None,
        });
        error
    };
    let failure = |stage, error: PlanError, typed: bool| Failure {
        stage,
        detail: error.to_string(),
        finding: typed.then(|| Box::new(error.finding())),
        plan_error: Some(Box::new(error)),
    };
    let holder = || failure(Stage::Link, entry(Some(EntryBlock::Holder)), true);
    let blocked = Observation::Refuse(failure(Stage::Link, entry(None), true));
    let untyped = Observation::Refuse(failure(Stage::Link, entry(Some(EntryBlock::Holder)), false));

    let claim = Expect::RefuseCode("plan.entry_holder");
    assert_eq!(Observation::Refuse(holder()).mismatch(claim), None);
    assert_eq!(
        blocked.mismatch(claim).as_deref(),
        Some(
            "expected refusal code plan.entry_holder, got refusal code plan.entry_blocked \
             (Link: matrix/probe (Linking) — No admissible entry)"
        )
    );
    assert_eq!(
        untyped.mismatch(claim).as_deref(),
        Some(
            "expected refusal code plan.entry_holder, got refusal without a typed finding \
             (Link: matrix/probe (Linking) — No admissible entry)"
        )
    );
    // A code is matched whole, not by prefix or scope.
    assert!(
        Observation::Refuse(holder())
            .mismatch(Expect::RefuseCode("plan.entry"))
            .is_some()
    );
    assert!(
        Observation::Refuse(holder())
            .mismatch(Expect::RefuseCode("entry_holder"))
            .is_some()
    );

    // A different kind refused at lowering: the code decides, whatever the stage.
    let chart = PlanError::new(
        &OpId("matrix/probe".into()),
        PlanStage::Pattern,
        None,
        PlanErrorKind::UnsupportedChart,
        "Unsupported chart",
    );
    let lowered = || Observation::Refuse(failure(Stage::Lower, chart.clone(), true));
    assert_eq!(
        lowered().mismatch(Expect::RefuseCode("plan.unsupported_chart")),
        None
    );
    assert!(lowered().mismatch(claim).is_some());
    // An invalid probe never satisfies a claim, even with the claimed code.
    let configure = Observation::Configure(failure(Stage::Configure, chart.clone(), true));
    assert!(
        configure
            .mismatch(Expect::RefuseCode("plan.unsupported_chart"))
            .is_some()
    );

    let pass = || Observation::Pass(Box::default());
    assert_eq!(pass().mismatch(Expect::Pass), None);
    assert_eq!(
        pass().mismatch(claim).as_deref(),
        Some("expected refusal code plan.entry_holder, got pass")
    );
    assert_eq!(
        lowered().mismatch(Expect::Pass).as_deref(),
        Some(
            "expected pass, got refusal code plan.unsupported_chart \
             (Lower: matrix/probe (Pattern) — Unsupported chart)"
        )
    );
    assert!(Observation::Gap(NO_CUTS).mismatch(claim).is_some());
    assert_eq!((blocked.symbol(), untyped.symbol()), ('R', 'U'));
}

#[test]
fn removed_motion_and_an_empty_region_never_satisfy_each_other() {
    use chipwise_camcore::pipeline::{PlanError, PlanErrorKind, Stage as PlanStage};

    // Resolve's shared wording for both. Only the kind tells whether the
    // pattern made no motion or clearance removed all it made.
    const MESSAGE: &str = "No continuous cutting motion remains in the selected region.";
    let refuse = |stage, kind| {
        let error = PlanError::new(&OpId("matrix/probe".into()), stage, None, kind, MESSAGE);
        Observation::Refuse(Failure {
            stage: Stage::Plan,
            detail: error.to_string(),
            finding: Some(Box::new(error.finding())),
            plan_error: Some(Box::new(error)),
        })
    };
    let empty = Expect::RefuseCode("plan.empty_region");
    let removed = Expect::RefuseCode("plan.motion_removed");
    let generated_none = refuse(PlanStage::Pattern, PlanErrorKind::RegionEmpty);
    // Cut clearance reports at the pattern stage, a fixture trim at clearance.
    for stage in [PlanStage::Pattern, PlanStage::Clearance] {
        let cleared = refuse(stage, PlanErrorKind::MotionRemoved);
        assert_eq!(cleared.mismatch(removed), None, "{stage:?}");
        assert_eq!(
            cleared.mismatch(empty),
            Some(format!(
                "expected refusal code plan.empty_region, got refusal code plan.motion_removed \
                 (Plan: matrix/probe ({stage:?}) — {MESSAGE})"
            ))
        );
    }
    assert_eq!(generated_none.mismatch(empty), None);
    assert_eq!(
        generated_none.mismatch(removed).as_deref(),
        Some(
            "expected refusal code plan.motion_removed, got refusal code plan.empty_region \
             (Plan: matrix/probe (Pattern) — No continuous cutting motion remains in the \
             selected region.)"
        )
    );
}

/// A lowered Fixed cut is held to the signed axis asked for, read through
/// the machine rather than from the canonical path. On the A table a cut at
/// A0 holds the spindle axis, and one turned 18 degrees holds the axis that
/// turn gives: 18 degrees from the spindle and square to the rotary. Neither
/// holds the other's axis, the tilt's mirror or a reversed axis, and one end
/// off the axis is enough. Moves that do not cut are not held to it.
#[test]
fn lowered_fixed_cuts_hold_the_signed_axis_through_the_machine() {
    use chipwise_kinematics::{Joints, LoweredItem, MoveFlags, Source, TcpMotion, TcpMove};
    use chipwise_toolpath::Feed;

    let machine = profiles::named(XYZA).unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    let turned = |a: f64| -> Joints { [1.0, 2.0, 3.0, a, 0.0, 0.0] };
    let axis_at =
        |a: f64| Unit3::new(Vec3::from_array(kinematics.forward(turned(a)).axis)).unwrap();
    let (upright, tilted) = (axis_at(0.0), axis_at(18.0));
    assert!(upright.get().distance(Vec3::Z) < 1e-12, "{upright:?}");
    let cos = tilted.get().dot(upright.get());
    assert!((cos - 18.0_f64.to_radians().cos()).abs() < 1e-12, "{cos}");
    assert!(tilted.get().dot(Vec3::X).abs() < 1e-12, "{tilted:?}");
    let mirror = Unit3::new(tilted.get() * Vec3::new(1.0, -1.0, 1.0)).unwrap();

    let stroke = |kind: MoveKind, from: f64, to: f64| Lowered {
        items: vec![LoweredItem::Move(TcpMove {
            motion: TcpMotion::Linear,
            semantic: kind,
            from: turned(from),
            to: turned(to),
            feed: Feed::PerMinute(240.0),
            spindle_rpm: None,
            start_s: 0.0,
            duration_s: 0.0,
            achievable_duration_s: None,
            tool: 0,
            op: 0,
            source: Source { span: 0, index: 0 },
            stations: Box::default(),
            tag: None,
            flags: MoveFlags::default(),
        })],
        ..Lowered::default()
    };
    let holds = |lowered: &Lowered, axis: Unit3| {
        has_lowered_fixed_cuts(&machine, &setup, lowered, MoveKind::Cut, axis)
    };
    let level = stroke(MoveKind::Cut, 0.0, 0.0);
    let indexed = stroke(MoveKind::Cut, 18.0, 18.0);
    assert!(holds(&level, upright) && holds(&indexed, tilted));
    for wrong in [tilted, mirror, -upright] {
        assert!(!holds(&level, wrong), "A0 against {wrong:?}");
    }
    for wrong in [upright, mirror, -tilted] {
        assert!(!holds(&indexed, wrong), "A18 against {wrong:?}");
    }
    let turning = stroke(MoveKind::Cut, 0.0, 18.0);
    assert!(!holds(&turning, upright) && !holds(&turning, tilted));
    assert!(holds(&stroke(MoveKind::Rapid, 18.0, 18.0), upright));
}

/// The strategies that plan only on a planar stock-section chart.
const PLANAR_ONLY: [Strategy; 9] = [
    Strategy::Facing,
    Strategy::Holes,
    Strategy::Floor,
    Strategy::Wall,
    Strategy::Chamfer,
    Strategy::Slot,
    Strategy::Rest,
    Strategy::RestRough,
    Strategy::Pencil,
];

/// A planar coupon's chart behind a chart that does not name its geometry,
/// as a host's own chart would. Its coordinates are `scale` times the plane's,
/// and `uniform` is whether it says its metric is constant.
struct CustomChart<'a> {
    plane: &'a dyn Chart,
    scale: f64,
    uniform: bool,
}

impl CustomChart<'_> {
    fn stretch(&self, at: ChartPoint) -> ChartPoint {
        let square = self.scale * self.scale;
        let Metric2 { uu, uv, vv } = at.metric;
        ChartPoint {
            metric: Metric2 {
                uu: uu * square,
                uv: uv * square,
                vv: vv * square,
            },
            ..at
        }
    }
}

impl ChartGeometry for CustomChart<'_> {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        Ok(self.plane.to_chart(p)? / self.scale)
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        Ok(self.stretch(self.plane.lift(q * self.scale, depth)?))
    }

    fn uniform_metric(&self) -> bool {
        self.uniform
    }
}

impl Chart for CustomChart<'_> {
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        let path = Polyline2::new(path.points().iter().map(|&q| q * self.scale).collect())?;
        let mut lifted = self.plane.lift_polyline(&path, depth, tolerance)?;
        for (q, at) in &mut lifted.vertices {
            *q /= self.scale;
            *at = self.stretch(*at);
        }
        Ok(lifted)
    }
}

/// What `run` observes on a Fixed probe on xyz over `coupon`, with its
/// chart read as `chart`.
fn observe_fixed(
    strategy: Strategy,
    kind: ChartKind,
    coupon: &Coupon,
    chart: &dyn Chart,
    tolerance: ToleranceBudget,
    run: impl FnOnce(&Probe<'_>) -> Observation,
) -> Observation {
    let machine = profiles::named(XYZ).unwrap();
    let setup = Setup::default();
    let bvh = Bvh::new(&coupon.part);
    let fixed = Fixed(coupon.axis);
    let probe = Probe {
        strategy,
        kind,
        chart,
        axis: coupon.axis,
        axis_case: AxisMode::Fixed,
        policy: &fixed,
        part: &coupon.part,
        bvh: &bvh,
        fixtures: &[],
        stock: &coupon.stock,
        region: &coupon.region,
        rotation: coupon.rotation,
        machine: &machine,
        setup: &setup,
        tolerance,
        wrap: None,
    };
    std::panic::catch_unwind(AssertUnwindSafe(|| run(&probe)))
        .unwrap_or_else(|payload| Observation::Panic(panic_message(payload)))
}

/// Why `actual` is not an unsupported-chart refusal found while generating
/// the pattern, if it is not.
fn not_unsupported_at_pattern(actual: &Observation) -> Option<String> {
    use chipwise_camcore::pipeline::Stage as PlanStage;

    actual
        .mismatch(Expect::RefuseCode("plan.unsupported_chart"))
        .or_else(|| match actual {
            Observation::Refuse(Failure {
                plan_error: Some(error),
                ..
            }) if error.stage == PlanStage::Pattern => None,
            _ => Some(format!("refused outside the pattern: {}", actual.detail())),
        })
}

/// Every planar-only strategy refuses a chart it cannot section as an
/// unsupported chart while generating its pattern, whatever that chart is:
/// the plane coupon's chart unnamed, stretched to twice its coordinates, or
/// not saying its metric is constant, beside the cylinder rows of the matrix.
/// Facing reads a chart by what it is, so it plans on the unnamed plane as
/// on the named one and refuses only the two it cannot section.
#[test]
fn custom_charts_are_unsupported_unless_the_strategy_can_section_them() {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let mut failures = Vec::new();
    for strategy in PLANAR_ONLY {
        let coupon = Coupon::new(strategy, ChartKind::Plane, tolerance);
        for (scale, uniform) in [(1.0, true), (2.0, true), (1.0, false)] {
            let chart = CustomChart {
                plane: coupon.chart.as_ref(),
                scale,
                uniform,
            };
            let actual = observe_fixed(
                strategy,
                ChartKind::Plane,
                &coupon,
                &chart,
                tolerance,
                |probe| probe.run(),
            );
            let sections = strategy == Strategy::Facing && scale == 1.0 && uniform;
            let failure = if sections {
                actual.mismatch(Expect::Pass)
            } else {
                not_unsupported_at_pattern(&actual)
            };
            failures.extend(failure.map(|failure| {
                format!("{strategy:?} at scale {scale}, uniform {uniform}: {failure}")
            }));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const MATRIX_FLAT: CutterShape = CutterShape::Flat { diameter: 0.8 };
const MATRIX_BALL: CutterShape = CutterShape::Ball { diameter: 0.8 };

fn floor_with(probe: &Probe<'_>, stepover_mm: f64, cutter: CutterShape) -> Observation {
    let pattern = FloorFinish::new(FloorOptions {
        stepover_mm,
        wall_allowance_mm: 0.0,
        floor_allowance_mm: 0.02,
        pattern: FloorPattern::Parallel {
            angle_rad: Some(0.0),
            zigzag: false,
        },
        boundary_cleanup: false,
        direction: FloorDirection::Climb,
        detect_z: Some(0.0),
        opening_mode: FloorOpeningMode::Keep,
    });
    probe.plan(&pattern, cutter, pattern.link_options(0.30, 0.27), |op| {
        op.region = None;
        op.projection = Projection::CheckOnlyAnalytic;
    })
}

#[expect(
    clippy::result_large_err,
    reason = "the public gate planning callback returns the hole planner's PlanError"
)]
fn spot_with(probe: &Probe<'_>, retract_mm: f64) -> Observation {
    let diameter = 0.8;
    let mouth = probe.chart.lift(Point2::ZERO, 0.24).unwrap().point;
    let pattern = Holes {
        holes: vec![Hole {
            mouth,
            axis: probe.axis,
            depth_mm: 0.12,
            diameter_mm: diameter,
            through: false,
            thread_pitch_mm: None,
            thread: None,
            tip_depth_mm: Some(0.12),
        }],
        axis: probe.axis,
        kind: HoleKind::SpotDrill,
        tool_diameter_mm: diameter,
        point_angle_rad: None,
        spot_diameter_mm: None,
        peck_mm: None,
        chip_break_mm: None,
        dwell_s: None,
        bore_stop: false,
        tap_pitch_mm: None,
        tap_lead_mm: None,
        tap_pilot_diameter_mm: None,
        helix_pitch_mm: None,
        bore_finish_allowance_mm: None,
        thread_mill: None,
        breakthrough_mm: 0.0,
        axial_stock_mm: 0.0,
        radial_stock_mm: 0.0,
        retract_mm,
        initial_clearance_mm: None,
        r_plane: None,
    };
    probe.plan_with(
        &pattern,
        CutterShape::Drill {
            diameter,
            point_angle: std::f64::consts::FRAC_PI_2,
        },
        LinkOptions::default(),
        |op| op.region = None,
        |op, input| {
            chain::with_planning_environment(op, input, |job, env, linker| {
                Ok(pattern.plan(job, env, linker)?.path)
            })
        },
    )
}

/// Floor finishing and hole cycles check their own parameters before the
/// chart, so on the cylinder coupon a zero stepover, a ball cutter for a
/// floor, or a zero retract is still an invalid input, while the same
/// operations with valid parameters are an unsupported chart.
#[test]
fn invalid_parameters_on_a_cylinder_chart_stay_invalid_input() {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let invalid = Expect::RefuseCode("plan.invalid_input");
    let cases: [(
        Strategy,
        &str,
        Option<Expect>,
        &dyn Fn(&Probe<'_>) -> Observation,
    ); 5] = [
        (Strategy::Floor, "valid", None, &|probe| {
            floor_with(probe, 0.55, MATRIX_FLAT)
        }),
        (Strategy::Floor, "zero stepover", Some(invalid), &|probe| {
            floor_with(probe, 0.0, MATRIX_FLAT)
        }),
        (Strategy::Floor, "ball cutter", Some(invalid), &|probe| {
            floor_with(probe, 0.55, MATRIX_BALL)
        }),
        (Strategy::Holes, "valid", None, &|probe| {
            spot_with(probe, 0.45)
        }),
        (Strategy::Holes, "zero retract", Some(invalid), &|probe| {
            spot_with(probe, 0.0)
        }),
    ];
    let mut failures = Vec::new();
    for (strategy, case, expect, run) in cases {
        let coupon = Coupon::new(strategy, ChartKind::Cylinder, tolerance);
        let actual = observe_fixed(
            strategy,
            ChartKind::Cylinder,
            &coupon,
            coupon.chart.as_ref(),
            tolerance,
            run,
        );
        let failure = match expect {
            Some(expect) => actual.mismatch(expect),
            None => not_unsupported_at_pattern(&actual),
        };
        failures.extend(failure.map(|failure| format!("{strategy:?} with {case}: {failure}")));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
