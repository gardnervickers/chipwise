//! Capability probes on small chart-local coupons through planning and machine lowering.

#[path = "matrix/claims.rs"]
mod claims;
#[path = "matrix/coupon.rs"]
mod coupon;
#[path = "matrix/prismatic.rs"]
mod prismatic;
#[path = "matrix/surface.rs"]
mod surface;

use std::{
    any::Any,
    collections::{BTreeMap, HashMap},
    fmt::Write,
    panic::AssertUnwindSafe,
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_camcore::{
    axis::{
        AxisCtx, AxisPolicy, AxisPolicyError, AxisRequest, Fixed, LeadLean, PassPoint, SolverAxes,
    },
    chart::Chart,
    link::LinkOptions,
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
    select::Selection,
};
use chipwise_chain::{self as chain, Failure, LowerInput, LowerTool, PlanInput, Stage};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Bvh, Region2, TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{Lowered, MachineModel, Setup, profiles};
use chipwise_stockview::StockView;
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath, ValidateOptions, ValidationError};

use claims::CLAIMS;
use coupon::Coupon;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Strategy {
    Facing,
    Contour,
    StockContour,
    Trace,
    Holes,
    Floor,
    Wall,
    Chamfer,
    Parallel,
    Waterline,
    Scallop,
    Rest,
    RestRough,
    Pencil,
    Swarf,
}

const STRATEGIES: [Strategy; 15] = [
    Strategy::Facing,
    Strategy::Contour,
    Strategy::StockContour,
    Strategy::Trace,
    Strategy::Holes,
    Strategy::Floor,
    Strategy::Wall,
    Strategy::Chamfer,
    Strategy::Parallel,
    Strategy::Waterline,
    Strategy::Scallop,
    Strategy::Rest,
    Strategy::RestRough,
    Strategy::Pencil,
    Strategy::Swarf,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ChartKind {
    Plane,
    Tilted,
    Cylinder,
}

const CHARTS: [ChartKind; 3] = [ChartKind::Plane, ChartKind::Tilted, ChartKind::Cylinder];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Axis {
    Fixed,
    LeadLean,
    SolverOwned,
}

const AXES: [Axis; 2] = [Axis::Fixed, Axis::LeadLean];
const XYZ: &str = "xyz";
const XYZA: &str = "xyza-table";
const XYZAC: &str = "xyzac-table-table";
const MACHINES: [&str; 3] = [XYZ, XYZA, XYZAC];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Pass,
    Refuse,
    RefuseCode(&'static str),
}

type Claim = (Strategy, ChartKind, Axis, &'static str, Expect);

const NO_PATH: &str = "planning succeeded without a path";
const NO_CUTS: &str = "planning succeeded without cutting moves";
const LOST_CUTS: &str = "lowering returned no cutting moves";
const SOLVER_AXES_LOST: &str = "canonical cutting axes do not match the cylindrical solver";
const LOWERED_SOLVER_AXES_LOST: &str = "lowered cutting axes do not match the cylindrical solver";
const FIXED_AXIS_IGNORED: &str = "cutting axes depart from the requested Fixed axis";
const LEAD_LEAN_IGNORED: &str = "planner returned cuts without evaluating LeadLean";

// Keep the real LeadLean requests and distinguish a bypass from legal machine
// projection of a flexible request back onto a fixed machine axis.
struct ObservedLeadLean {
    policy: LeadLean,
    evaluated: AtomicBool,
}

impl AxisPolicy for ObservedLeadLean {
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

#[derive(Debug)]
enum Observation {
    Pass,
    Refuse(Failure),
    Gap(&'static str),
    Invalid(Vec<ValidationError>),
    Configure(Failure),
    Panic(String),
}

impl Observation {
    fn matches(&self, claim: Expect) -> bool {
        match (self, claim) {
            (Self::Pass, Expect::Pass) | (Self::Refuse(_), Expect::Refuse) => true,
            (Self::Refuse(error), Expect::RefuseCode(expected)) => error
                .finding
                .as_ref()
                .is_some_and(|finding| finding.code.as_str() == expected),
            _ => false,
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Pass => "pass".into(),
            Self::Refuse(error) | Self::Configure(error) => error.to_string(),
            Self::Gap(reason) => (*reason).into(),
            Self::Invalid(errors) => format!("canonical validation errors: {errors:?}"),
            Self::Panic(message) => format!("panic: {message}"),
        }
    }

    fn symbol(&self) -> char {
        match self {
            Self::Pass => 'P',
            Self::Refuse(_) => 'R',
            Self::Gap(FIXED_AXIS_IGNORED) => 'F',
            Self::Gap(LEAD_LEAN_IGNORED) => 'L',
            Self::Gap(_) | Self::Panic(_) => 'G',
            Self::Invalid(_) | Self::Configure(_) => '?',
        }
    }
}

struct Probe<'scene> {
    strategy: Strategy,
    kind: ChartKind,
    chart: &'scene dyn Chart,
    axis: Unit3,
    axis_case: Axis,
    policy: &'scene dyn AxisPolicy,
    part: &'scene TriMesh,
    bvh: &'scene Bvh<'scene>,
    stock: &'scene dyn StockView,
    region: &'scene Region2,
    rotation: DQuat,
    machine: &'scene MachineModel,
    setup: &'scene Setup,
    tolerance: ToleranceBudget,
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
        let input = PlanInput {
            part: self.part,
            fixtures: &[],
            assembly: &assembly,
            machine: self.machine,
            setup: self.setup,
            tolerance: self.tolerance,
            stock: self.stock,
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
        let axis_gap = match self.axis_case {
            Axis::Fixed if !has_fixed_cuts(&path, self.axis) => Some(FIXED_AXIS_IGNORED),
            Axis::SolverOwned if !has_cylindrical_solver_axes(&path, self.strategy) => {
                Some(SOLVER_AXES_LOST)
            }
            _ => None,
        };
        match chain::lower(LowerInput {
            paths: &[path],
            machine: self.machine,
            setup: self.setup,
            tolerance: self.tolerance,
            scene: &scene,
            stock: self.stock,
            tools: &tools,
        }) {
            Ok(lowered) => {
                if !lowered
                    .lowered
                    .moves()
                    .any(|motion| motion.semantic == lowered_cut)
                {
                    Observation::Gap(LOST_CUTS)
                } else if let Some(gap) = axis_gap {
                    Observation::Gap(gap)
                } else if self.axis_case == Axis::SolverOwned
                    && !self.has_lowered_solver_axes(&lowered.lowered)
                {
                    Observation::Gap(LOWERED_SOLVER_AXES_LOST)
                } else {
                    Observation::Pass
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
            | Strategy::Chamfer => prismatic::run(self.strategy, self),
            Strategy::Parallel
            | Strategy::Waterline
            | Strategy::Scallop
            | Strategy::Rest
            | Strategy::RestRough
            | Strategy::Pencil
            | Strategy::Swarf => surface::run(self.strategy, self),
        }
    }
}

fn plan_and_link<'scene>(
    job: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
) -> Result<(Option<Toolpath>, ClearanceScene<'scene>), Failure> {
    chain::plan_and_link(job, input).map(|planned| (Some(planned.path), planned.scene))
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

#[test]
fn solver_owned_cylindrical_trace_and_swarf_preserve_cut_axes_through_lowering() {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let setup = Setup::default();
    let kind = ChartKind::Cylinder;
    for (strategy, machines) in [
        (Strategy::Trace, &[XYZA, XYZAC][..]),
        (Strategy::Swarf, &[XYZAC][..]),
    ] {
        let coupon = Coupon::new(strategy, kind, tolerance);
        let bvh = Bvh::new(&coupon.part);
        for &name in machines {
            let machine = profiles::named(name).unwrap();
            let probe = Probe {
                strategy,
                kind,
                chart: coupon.chart.as_ref(),
                axis: coupon.axis,
                axis_case: Axis::SolverOwned,
                policy: &SolverAxes,
                part: &coupon.part,
                bvh: &bvh,
                stock: &coupon.stock,
                region: &coupon.region,
                rotation: coupon.rotation,
                machine: &machine,
                setup: &setup,
                tolerance,
            };
            let actual = probe.run();
            assert!(
                actual.matches(Expect::Pass),
                "{strategy:?} on {name}: {}",
                actual.detail()
            );
        }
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
    let mut claims = HashMap::new();
    for &(strategy, chart, axis, machine, expect) in CLAIMS {
        let cell = (strategy, chart, axis, machine);
        assert!(
            claims.insert(cell, expect).is_none(),
            "duplicate row for {cell:?}"
        );
    }

    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let machines = MACHINES.map(|name| profiles::named(name).unwrap());
    let setup = Setup::default();
    let headings = [
        "Z Fixed",
        "Z LeadLean",
        "Tilted Fixed",
        "Tilted LeadLean",
        "Cylinder Fixed",
        "Cylinder LeadLean",
    ];
    let mut table = format!("{:<14}", "Strategy");
    for heading in headings {
        write!(&mut table, " | {heading:<17}").unwrap();
    }
    let mut mismatches = Vec::new();
    for strategy in STRATEGIES {
        let name = format!("{strategy:?}");
        write!(&mut table, "\n{name:<14}").unwrap();
        for kind in CHARTS {
            let coupon = Coupon::new(strategy, kind, tolerance);
            let bvh = Bvh::new(&coupon.part);
            let fixed = Fixed(coupon.axis);
            let lead_lean = ObservedLeadLean {
                policy: LeadLean {
                    lead: 0.0,
                    lean: 4.0_f64.to_radians(),
                },
                evaluated: AtomicBool::new(false),
            };
            for axis in AXES {
                let mut results = String::new();
                let policy: &dyn AxisPolicy = match axis {
                    Axis::Fixed => &fixed,
                    Axis::LeadLean => &lead_lean,
                    Axis::SolverOwned => &SolverAxes,
                };
                for (name, machine) in MACHINES.into_iter().zip(&machines) {
                    let cell = (strategy, kind, axis, name);
                    let expected = claims
                        .remove(&cell)
                        .unwrap_or_else(|| panic!("add a row for {cell:?}"));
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
                        stock: &coupon.stock,
                        region: &coupon.region,
                        rotation: coupon.rotation,
                        machine,
                        setup: &setup,
                        tolerance,
                    };
                    let actual = std::panic::catch_unwind(AssertUnwindSafe(|| probe.run()))
                        .unwrap_or_else(|payload| Observation::Panic(panic_message(payload)));
                    let actual = if axis == Axis::LeadLean
                        && matches!(actual, Observation::Pass)
                        && !lead_lean.evaluated.load(Ordering::Relaxed)
                    {
                        Observation::Gap(LEAD_LEAN_IGNORED)
                    } else {
                        actual
                    };
                    results.push(actual.symbol());
                    if !actual.matches(expected) {
                        mismatches.push(format!(
                            "{cell:?} expected {expected:?}, got {}",
                            actual.detail()
                        ));
                    }
                }
                write!(&mut table, " | {results:<17}").unwrap();
            }
        }
    }
    eprintln!(
        "Machine order within each cell: {}\n\
         P = Pass, R = typed Refuse, F/L/G = Gap, ? = invalid probe\n\
         F = {FIXED_AXIS_IGNORED}\n\
         L = {LEAD_LEAN_IGNORED}\n\
         {table}",
        MACHINES.join(", "),
    );
    assert!(claims.is_empty(), "claims outside the matrix: {claims:?}");
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
