//! End-to-end acceptance runner for CAM framework slices.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::{collections::BTreeMap, fmt};

use chipwise_camcheck::{
    Case, Operation,
    gate::{Gate, standard_gates},
    metrics,
    posted::PostedCase,
};
use chipwise_camcore::{
    axis::{AdmissibleAxes, Projection},
    link::{LinkOptions, StandardLinker, StockViewAdapter, lowering_clearance},
    pipeline::{self, OpInput, PlanEnv, Stage as PlanStage},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Bvh, Curve3, Unit3, tolerance::ToleranceBudget};
use chipwise_kinematics::{
    Admissible, LowerOptions, Lowered, MachineModel, Setup, TcpMotion, lower, profiles,
};
use chipwise_post::{WorkOffset, tcp};
use chipwise_sim::stock::{Settings, StockShape, simulate_poses};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Span, Toolpath};

/// One framework operation on an independently described part and stock blank.
pub struct Slice<'a> {
    /// Coupon geometry, stock, fixtures, tool catalog and optional expectations.
    /// The runner installs the newly planned operation for verification.
    pub case: &'a Case,
    /// Operation inputs, including the extension points under test.
    pub operation: &'a OpInput<'a>,
    /// Name from the bundled machine profile registry.
    pub machine: &'a str,
    /// Name from the TCP dialect registry.
    pub dialect: &'a str,
    /// Part mounting and optional physical starting joints.
    pub setup: Setup,
    /// Named coupon faces the operation must finish.
    pub target_faces: &'a [String],
    /// Stock replay pitch in millimetres.
    pub spacing_mm: f64,
    /// Parameters for the standard linker.
    pub link_options: LinkOptions,
    /// Override the planning assembly for an equivalent replay tool geometry.
    pub assembly: Option<&'a Assembly>,
}

/// Ordered stages of a gate run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Resolve the coupon, machine, assembly and planning scene.
    Configure,
    /// Generate and resolve cutting passes.
    Plan,
    /// Link resolved passes using the standard linker.
    Link,
    /// Validate the canonical toolpath.
    Validate,
    /// Lower through the selected machine, with reposition clearance.
    Lower,
    /// Emit checked TCP G-code.
    Post,
    /// Independently decode the posted text for simulation.
    Parse,
    /// Replay decoded motion against the stock and fixtures.
    Simulate,
    /// Measure the stock and motion and evaluate the acceptance gates.
    Verify,
    /// Repeat the complete run and compare posted bytes.
    Determinism,
}

/// A failed stage and its diagnostic.
#[derive(Debug)]
pub struct Failure {
    /// Stage that could not complete or did not meet its gates.
    pub stage: Stage,
    /// Underlying machine, framework or oracle diagnostic.
    pub detail: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.stage, self.detail)
    }
}

/// Arc counts at the boundaries where intent can be lost.
#[derive(Debug, Default)]
pub struct ArcCounts {
    /// Constant-axis canonical arcs and helices.
    pub canonical: usize,
    /// Lowered TCP arc primitives.
    pub lowered: usize,
    /// Explicit G2/G3 words in the emitted program.
    pub posted: usize,
}

/// Evidence from every completed stage, including a prefix when a stage fails.
#[derive(Debug, Default)]
pub struct GateRun {
    /// Stages completed in execution order.
    pub stages: Vec<Stage>,
    /// Failure that ended the run, if any.
    pub failure: Option<Failure>,
    /// Validated part-frame path.
    pub canonical: Option<Toolpath>,
    /// Machine-specific program inspected by the post.
    pub lowered: Option<Lowered>,
    /// Checked G-code subsequently supplied to the independent parser.
    pub posted_text: Option<String>,
    /// Arc evidence for each available motion representation.
    pub arcs: ArcCounts,
    /// Standard acceptance and posted fidelity verdicts.
    pub gates: Vec<Gate>,
}

impl GateRun {
    /// Retain intermediate artifacts and repeat passing runs for byte determinism.
    pub fn run(slice: &Slice<'_>) -> Self {
        let mut report = Self::default();
        report.failure = report.execute(slice).err();
        if report.failure.is_none() {
            let mut repeat = Self::default();
            report.failure = match repeat.execute(slice) {
                Err(error) => Some(failure(
                    Stage::Determinism,
                    format!("Repeat failed: {error}"),
                )),
                Ok(()) if report.posted_text != repeat.posted_text => Some(failure(
                    Stage::Determinism,
                    "Repeated posts differ byte for byte",
                )),
                Ok(()) => {
                    report.stages.push(Stage::Determinism);
                    None
                }
            };
        }
        report
    }

    /// Return the report when the slice and its repeat pass all gates.
    pub fn verify(slice: &Slice<'_>) -> Result<Self, String> {
        let report = Self::run(slice);
        match &report.failure {
            Some(failure) => Err(failure.to_string()),
            None => Ok(report),
        }
    }

    fn execute(&mut self, slice: &Slice<'_>) -> Result<(), Failure> {
        let case = slice.case;
        let job = slice.operation;
        let configure = |detail: &str| failure(Stage::Configure, detail);
        if !slice.spacing_mm.is_finite() || slice.spacing_mm <= 0.0 {
            return Err(configure("Replay spacing must be finite and positive"));
        }
        if slice.target_faces.is_empty() {
            return Err(configure(
                "At least one target face is required for the leftover gate",
            ));
        }
        let machine = profiles::named(slice.machine).map_err(|e| failure(Stage::Configure, e))?;
        let tool = case
            .tool(&job.tool.0)
            .ok_or_else(|| configure("Operation tool is absent from the case"))?;
        let catalog_assembly = tool.assembly().map_err(|e| failure(Stage::Configure, e))?;
        let assembly = slice.assembly.unwrap_or(&catalog_assembly);
        let mut setup = slice.setup.clone();
        setup.work_offset.get_or_insert([0.0; 3]);
        setup
            .gauge_lengths
            .entry(job.tool.0.clone())
            .or_insert_with(|| {
                tool.definition
                    .assembly_gauge_length(tool.holder.as_ref())
                    .unwrap_or(assembly.reach())
            });
        let tolerance = case
            .validation_budget
            .map_or_else(
                || ToleranceBudget::finishing().scaled_to(case.tolerance_mm),
                Ok,
            )
            .map_err(|e| failure(Stage::Configure, e))?;
        let stock = AnalyticStock::new(blank(case.stock), tolerance.total())
            .map_err(|e| failure(Stage::Configure, e))?;
        let mut stock_source =
            StockViewAdapter::new(&stock).map_err(|e| failure(Stage::Configure, e))?;
        let mut scene = ClearanceScene::new();
        scene
            .add_part("target", &case.part, 0.0, job.allowance)
            .map_err(|e| failure(Stage::Configure, e))?;
        for fixture in &case.fixtures {
            scene
                .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
                .map_err(|e| failure(Stage::Configure, e))?;
        }
        let dialect = tcp::lookup(slice.dialect).ok_or_else(|| {
            failure(
                Stage::Configure,
                format!("Unknown TCP dialect {}", slice.dialect),
            )
        })?;
        let mut env = PlanEnv {
            part: &case.part,
            part_bvh: &Bvh::new(&case.part),
            scene: &scene,
            assembly,
            admissible: &MachineAxes {
                machine: &machine,
                setup: &setup,
            },
            tolerance,
            stock: Some(&mut stock_source),
            cancellation: Default::default(),
            progress: None,
        };
        let linker = StandardLinker::new(slice.link_options.clone(), Some(&stock));
        self.stages.push(Stage::Configure);

        let path = pipeline::plan(job, &mut env, &linker).map_err(|e| {
            let stage = match e.stage {
                PlanStage::Linking => {
                    self.stages.push(Stage::Plan);
                    Stage::Link
                }
                PlanStage::Validation => {
                    self.stages.extend([Stage::Plan, Stage::Link]);
                    Stage::Validate
                }
                _ => Stage::Plan,
            };
            failure(stage, e)
        })?;
        self.stages
            .extend([Stage::Plan, Stage::Link, Stage::Validate]);
        self.arcs.canonical = canonical_arcs(&path);
        self.canonical = Some(path.clone());
        let clearance = lowering_clearance(&scene, assembly, Some(&stock))
            .map_err(|e| failure(Stage::Lower, e))?;
        let levers = BTreeMap::from([(job.tool.0.clone(), assembly.reach())]);
        let options = LowerOptions {
            tolerance,
            tool_axis_levers: levers.clone(),
            clearance_radius_mm: clearance.clearance_radius_mm(),
            ..LowerOptions::default()
        };
        let lowered = lower(
            std::slice::from_ref(&path),
            &machine,
            &setup,
            &options,
            Some(&clearance),
        )
        .map_err(|e| failure(Stage::Lower, e))?;
        self.arcs.lowered = lowered
            .moves()
            .filter(|m| matches!(m.motion, TcpMotion::Arc { .. }))
            .count();
        self.lowered = Some(lowered.clone());
        self.stages.push(Stage::Lower);

        let assignments = BTreeMap::from([(
            job.tool.0.clone(),
            tcp::ToolAssignment {
                number: tool.number(),
                length_register: tool.number(),
                comment: Some(job.tool.0.clone()),
            },
        )]);
        let request = tcp::Request {
            lowered: &lowered,
            machine: &machine,
            setup: &setup,
            tools: &assignments,
            operation_names: &BTreeMap::new(),
            work_offset: WorkOffset::G54,
            header_comments: std::slice::from_ref(&case.title),
            lowering_options: Some(&options),
        };
        let program = tcp::post(&request, dialect.as_ref(), &tcp::Options::default())
            .map_err(|e| failure(Stage::Post, e))?;
        self.arcs.posted = program
            .text
            .lines()
            .flat_map(|line| {
                line.split(['(', ';'])
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
            })
            .filter(|word| matches!(*word, "G2" | "G02" | "G3" | "G03"))
            .count();
        self.posted_text = Some(program.text.clone());
        self.stages.push(Stage::Post);

        let mut case = case.clone();
        case.operations = vec![Operation {
            path,
            allowance_mm: job.allowance,
            target_faces: slice.target_faces.to_vec(),
        }];
        let posted = PostedCase::from_program(machine, setup, lowered, program, levers)
            .map_err(|e| failure(Stage::Parse, e))?;
        let decoded = posted
            .decode(slice.spacing_mm)
            .map_err(|e| failure(Stage::Parse, e))?;
        self.stages.push(Stage::Parse);
        let replay = decoded
            .simulate(&case)
            .map_err(|e| failure(Stage::Simulate, e))?;
        self.stages.push(Stage::Simulate);

        let mut metrics = replay
            .measure(&case, slice.spacing_mm)
            .map_err(|e| failure(Stage::Verify, e))?;
        metrics.validation = metrics::validate(&case).map_err(|e| failure(Stage::Verify, e))?;
        self.gates = standard_gates(&case, &metrics);
        self.gates.extend(replay.fidelity_gates);
        self.gates.push(Gate::at_most(
            "gouge/tolerance",
            "gouge_max_mm",
            Some(metrics.gouge_max_mm),
            case.tolerance_mm,
            metrics.gouge_location,
        ));
        self.gates.push(Gate::at_least(
            "cutting_motion",
            "cutting_move_count",
            Some(
                posted
                    .lowered
                    .moves()
                    .filter(|m| m.semantic == chipwise_toolpath::MoveKind::Cut)
                    .count() as f64,
            ),
            1.0,
            None,
        ));
        // Use the same sampling grid for both volumes, including when a
        // cylindrical blank's discretized volume differs from its exact one.
        let uncut = simulate_poses(
            &[],
            case.stock,
            &BTreeMap::new(),
            None,
            Settings {
                spacing: Some(slice.spacing_mm),
                finish_tolerance: 0.0,
            },
        )
        .map_err(|e| failure(Stage::Verify, e))?;
        let removed = uncut.summary.remaining_mm3 - replay.sweep.simulation.summary.remaining_mm3;
        self.gates.push(Gate::at_least(
            "stock_removed",
            "removed_volume_mm3",
            Some(removed),
            slice.spacing_mm.powi(3) / 2.0,
            None,
        ));
        let failed: Vec<_> = self.gates.iter().filter(|gate| !gate.pass).collect();
        if !failed.is_empty() {
            return Err(failure(
                Stage::Verify,
                format!(
                    "{} on {} via {}: {failed:?}",
                    case.id, slice.machine, slice.dialect
                ),
            ));
        }
        self.stages.push(Stage::Verify);
        Ok(())
    }
}

fn failure(stage: Stage, detail: impl fmt::Display) -> Failure {
    Failure {
        stage,
        detail: detail.to_string(),
    }
}

fn blank(stock: StockShape) -> StockBlank {
    match stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    }
}

fn canonical_arcs(path: &Toolpath) -> usize {
    path.spans
        .iter()
        .map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .filter(|m| matches!(m.curve, Curve3::Arc { .. } | Curve3::Helix { .. }))
                .count(),
            _ => 0,
        })
        .sum()
}

struct MachineAxes<'a> {
    machine: &'a MachineModel,
    setup: &'a Setup,
}

impl AdmissibleAxes for MachineAxes<'_> {
    fn project(&self, desired: Unit3) -> Projection {
        let result = Admissible::project_for_machine(self.machine, self.setup, desired);
        Projection {
            axis: result.axis,
            error_rad: result.error_rad,
        }
    }
}
