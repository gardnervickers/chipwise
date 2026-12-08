//! End-to-end acceptance runner for CAM framework slices.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod chain;

use std::{collections::BTreeMap, fmt};

use chipwise_camcheck::{
    Case, Operation,
    gate::{Gate, standard_gates},
    metrics, sweep,
};
use chipwise_camcore::{
    link::LinkOptions,
    pipeline::{OpInput, PlanError},
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::Assembly;
use chipwise_dexel::stock::{Settings, StockShape};
use chipwise_geom::{Aabb3, tolerance::ToleranceBudget};
use chipwise_kinematics::{Lowered, MachineModel, Setup, profiles};
use chipwise_post::{WorkOffset, tcp};
use chipwise_sim::verdict::{Simulation, simulate_poses};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{MoveKind, Toolpath};

use chain::{FixtureMesh, LowerInput, LowerTool, PlanInput, PostInput};

/// One framework operation on an independently described part and stock blank.
pub struct Slice<'a> {
    /// Coupon geometry, stock blank, fixtures, tool catalog and optional expectations.
    /// The runner starts both stock models from this blank.
    pub case: &'a Case,
    /// Prior canonical operations in execution order, in the same part frame.
    /// Their final material is used for linking and replay. The gates score the
    /// operation under test, with cycle time and stock removal measured from
    /// the end of preparation.
    pub preparation: &'a [Operation],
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
    /// Resolve inputs and prepare the planning scene.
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
    /// Repeat the complete run and compare posted bytes. Only
    /// [GateRun::run_twice] and [GateRun::repeat] reach this stage.
    Determinism,
}

/// A failed stage and its diagnostic.
#[derive(Debug)]
pub struct Failure {
    /// Stage that could not complete or did not meet its gates.
    pub stage: Stage,
    /// Underlying machine, framework or oracle diagnostic.
    pub detail: String,
    /// Original pipeline diagnostic, including its part-frame witness.
    pub plan_error: Option<Box<PlanError>>,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.stage, self.detail)
    }
}

impl std::error::Error for Failure {}

/// Arc counts at the boundaries where intent can be lost.
#[derive(Debug, Clone, Copy, Default)]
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
    /// Setup fixture IDs where cutting motion was trimmed, alongside the posted replay measurements.
    pub fixture_leftovers: Vec<String>,
    /// Machine-specific program inspected by the post.
    pub lowered: Option<Lowered>,
    /// Checked G-code subsequently supplied to the independent parser.
    pub posted_text: Option<String>,
    /// Arc evidence for each available motion representation.
    pub arcs: ArcCounts,
    /// Standard acceptance and posted fidelity verdicts.
    pub gates: Vec<Gate>,
    /// Posted replay measurements, retained even when a gate fails.
    pub metrics: Option<metrics::Metrics>,
}

impl GateRun {
    /// Run the chain once and retain its intermediate artifacts.
    pub fn run(slice: &Slice<'_>) -> Self {
        Self::run_on(slice, None)
    }

    /// As [Self::run], planning and linking against the caller's stock
    /// snapshot in place of one built from the case blank. The snapshot must
    /// be that blank with the slice's preparation cuts taken, because the
    /// posted replay still starts from the case blank on its own stock. A
    /// snapshot that reaches outside the blank is refused; one that differs
    /// inside it is the caller's error.
    pub fn run_with_stock(slice: &Slice<'_>, stock: &dyn StockView) -> Self {
        Self::run_on(slice, Some(stock))
    }

    /// As [Self::run], then [Self::repeat]. One test for each strategy runs
    /// its slice this way; the others run once.
    pub fn run_twice(slice: &Slice<'_>) -> Self {
        Self::run(slice).repeat(slice)
    }

    /// Run the slice of a passing report again and require the same posted
    /// bytes and the same fixture leftovers. A report that already failed is
    /// returned as it is.
    pub fn repeat(mut self, slice: &Slice<'_>) -> Self {
        if self.failure.is_none() {
            let repeat = Self::run(slice);
            self.failure = match repeat.failure {
                Some(error) => Some(failure(
                    Stage::Determinism,
                    format!("Repeat failed: {error}"),
                )),
                None if self.posted_text != repeat.posted_text => Some(failure(
                    Stage::Determinism,
                    "Repeated posts differ byte for byte",
                )),
                None if self.fixture_leftovers != repeat.fixture_leftovers => Some(failure(
                    Stage::Determinism,
                    "Repeated runs differ in fixture leftovers",
                )),
                None => {
                    self.stages.push(Stage::Determinism);
                    None
                }
            };
        }
        self
    }

    /// Plan and link the slice once, then lower, post and replay that one
    /// path with each named dialect in place of [Slice::dialect]. The plan
    /// does not depend on the dialect. Returns one report for each dialect,
    /// in the order given; a failure before lowering is in every report.
    pub fn run_dialects(slice: &Slice<'_>, dialects: &[&str]) -> Vec<Self> {
        Self::execute(slice, None, dialects)
    }

    fn run_on(slice: &Slice<'_>, planning: Option<&dyn StockView>) -> Self {
        Self::execute(slice, planning, &[slice.dialect])
            .pop()
            .expect("one report for the slice's dialect")
    }

    /// Return the report when the slice passes all gates.
    pub fn verify(slice: &Slice<'_>) -> Result<Self, String> {
        Self::run(slice).passed()
    }

    /// Return the report when the slice and its repeat pass all gates.
    pub fn verify_twice(slice: &Slice<'_>) -> Result<Self, String> {
        Self::run_twice(slice).passed()
    }

    /// As [Self::verify], with the planning stock of [Self::run_with_stock].
    pub fn verify_with_stock(slice: &Slice<'_>, stock: &dyn StockView) -> Result<Self, String> {
        Self::run_with_stock(slice, stock).passed()
    }

    fn passed(self) -> Result<Self, String> {
        match &self.failure {
            Some(failure) => Err(failure.to_string()),
            None => Ok(self),
        }
    }

    fn execute(
        slice: &Slice<'_>,
        planning: Option<&dyn StockView>,
        dialects: &[&str],
    ) -> Vec<Self> {
        let mut planned = Self::default();
        let mut runs = Vec::new();
        if let Err(mut error) = planned.plan_and_post(slice, planning, dialects, &mut runs) {
            // Nothing was lowered, so every dialect reports the same failure.
            runs = dialects
                .iter()
                .map(|_| Self {
                    stages: planned.stages.clone(),
                    failure: Some(Failure {
                        stage: error.stage,
                        detail: error.detail.clone(),
                        plan_error: error.plan_error.take(),
                    }),
                    ..Self::default()
                })
                .collect();
        }
        runs
    }

    /// Plan and link once into `self`, then push one report for each dialect.
    /// An error is a failure before any dialect was lowered.
    fn plan_and_post(
        &mut self,
        slice: &Slice<'_>,
        planning: Option<&dyn StockView>,
        dialects: &[&str],
        runs: &mut Vec<Self>,
    ) -> Result<(), Failure> {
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
        for dialect in dialects {
            chain::lookup_dialect(dialect)?;
        }
        if let Some(planning) = planning {
            // The posted replay starts from the case blank. A snapshot that
            // reaches outside it cannot be that blank with cuts taken.
            let bounds = |view: &dyn StockView| {
                view.conservative_bounds()
                    .map_err(|e| failure(Stage::Configure, e))
            };
            if let (Some(given), Some(blank)) = (bounds(planning)?, bounds(&stock)?) {
                let within = blank.expanded(planning.sampling_error() + tolerance.total());
                if !within.contains_point(given.min) || !within.contains_point(given.max) {
                    return Err(configure(
                        "The planning stock reaches outside the case blank",
                    ));
                }
            }
        }
        let prepared = match planning {
            Some(_) => None,
            None => prepare_planning_stock(slice, &stock, tolerance)?,
        };
        let stock: &dyn StockView = planning.unwrap_or_else(|| {
            prepared
                .as_ref()
                .map_or(&stock, |prepared| prepared as &dyn StockView)
        });
        let fixtures: Vec<_> = case
            .fixtures
            .iter()
            .map(|fixture| FixtureMesh {
                name: &fixture.name,
                mesh: &fixture.mesh,
                clearance_mm: 0.0,
            })
            .collect();
        let planned = chain::plan_and_link(
            job,
            PlanInput {
                part: &case.part,
                fixtures: &fixtures,
                assembly,
                machine: &machine,
                setup: &setup,
                tolerance,
                stock,
                link_options: slice.link_options.clone(),
                cancellation: Default::default(),
            },
        );
        self.stages.extend(
            [Stage::Configure, Stage::Plan, Stage::Link, Stage::Validate]
                .into_iter()
                .take_while(|stage| {
                    planned
                        .as_ref()
                        .err()
                        .is_none_or(|error| *stage < error.stage)
                }),
        );
        let chain::Planned {
            path,
            fixture_leftovers,
            scene,
        } = planned?;
        for &dialect in dialects {
            let mut run = Self {
                stages: self.stages.clone(),
                canonical: Some(path.clone()),
                fixture_leftovers: fixture_leftovers.clone(),
                ..Self::default()
            };
            run.arcs.canonical = chain::canonical_arcs(&path);
            run.failure = run
                .post_and_replay(
                    slice,
                    dialect,
                    &Linked {
                        path: &path,
                        machine: &machine,
                        setup: &setup,
                        tolerance,
                        scene: &scene,
                        stock,
                        assembly,
                        tool_number: tool.number(),
                        tool_comment: tool.definition.post_comment(&job.tool.0),
                    },
                )
                .err();
            runs.push(run);
        }
        Ok(())
    }

    /// Lower, post, decode and replay one linked path with one dialect, and
    /// evaluate the gates.
    fn post_and_replay(
        &mut self,
        slice: &Slice<'_>,
        dialect: &str,
        linked: &Linked<'_>,
    ) -> Result<(), Failure> {
        let case = slice.case;
        let job = slice.operation;
        let &Linked {
            path,
            machine,
            setup,
            tolerance,
            scene,
            stock,
            assembly,
            tool_number,
            ref tool_comment,
        } = linked;
        let lowering = chain::lower(LowerInput {
            paths: std::slice::from_ref(path),
            machine,
            setup,
            tolerance,
            scene,
            stock,
            tools: &BTreeMap::from([(
                job.tool.0.clone(),
                LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )]),
        })?;
        self.arcs = lowering.arcs;
        self.lowered = Some(lowering.lowered.clone());
        self.stages.push(Stage::Lower);

        let assignments = BTreeMap::from([(
            job.tool.0.clone(),
            tcp::ToolAssignment {
                number: tool_number,
                length_register: tool_number,
                comment: Some(tool_comment.clone()),
            },
        )]);
        let posted = chain::post(
            &lowering,
            PostInput {
                dialect,
                assignments: &assignments,
                work_offset: WorkOffset::G54,
                header_comments: std::slice::from_ref(&case.title),
            },
        )?;
        self.arcs = posted.arcs;
        self.posted_text = Some(posted.program.text.clone());
        self.stages.push(Stage::Post);

        let mut case = case.clone();
        case.operations = vec![Operation {
            path: path.clone(),
            allowance_mm: job.allowance,
            target_faces: slice.target_faces.to_vec(),
        }];
        let cutting_moves = lowering
            .lowered
            .moves()
            .filter(|m| m.semantic == MoveKind::Cut)
            .count();
        let decoded = chain::decode_posted(lowering, posted, slice.spacing_mm)?;
        self.stages.push(Stage::Parse);
        let (replay, incoming_volume) = if slice.preparation.is_empty() {
            (decoded.simulate(&case), None)
        } else {
            let incoming = replay_preparation(slice)?;
            let volume = incoming.summary.remaining_mm3;
            (decoded.simulate_from_stock(&case, incoming), Some(volume))
        };
        let replay = replay.map_err(|e| failure(Stage::Simulate, e))?;
        self.stages.push(Stage::Simulate);

        let mut metrics = replay
            .measure(&case, slice.spacing_mm)
            .map_err(|e| failure(Stage::Verify, e))?;
        metrics.validation = metrics::validate(&case).map_err(|e| failure(Stage::Verify, e))?;
        self.gates = standard_gates(&case, &metrics);
        self.gates.extend(replay.fidelity_gates);
        if case.benchmark.is_none() {
            self.gates.push(Gate::at_most(
                "gouge/tolerance",
                "gouge_max_mm",
                Some(metrics.gouge_max_mm),
                case.tolerance_mm,
                metrics.gouge_location.clone(),
            ));
        }
        self.metrics = Some(metrics);
        self.gates.push(Gate::at_least(
            "cutting_motion",
            "cutting_move_count",
            Some(cutting_moves as f64),
            1.0,
            None,
        ));
        // Compare both volumes on the same grid, including for cylinders.
        let incoming_volume = match incoming_volume {
            Some(volume) => volume,
            None => {
                simulate_poses(
                    &[],
                    case.stock,
                    &BTreeMap::new(),
                    None,
                    Settings {
                        spacing: Some(slice.spacing_mm),
                        finish_tolerance: 0.0,
                    },
                )
                .map_err(|e| failure(Stage::Verify, e))?
                .summary
                .remaining_mm3
            }
        };
        let removed = incoming_volume - replay.sweep.simulation.summary.remaining_mm3;
        self.gates.push(Gate::at_least(
            "stock_removed",
            "removed_volume_mm3",
            Some(removed),
            slice.spacing_mm.powi(3) / 2.0,
            None,
        ));
        let failed: Vec<_> = self.gates.iter().filter(|gate| !gate.pass).collect();
        if !failed.is_empty() {
            let mut detail = format!("{} on {} via {dialect}: {failed:?}", case.id, slice.machine);
            if !self.fixture_leftovers.is_empty() {
                detail.push_str(&format!(
                    ". Cutting was trimmed around setup fixtures {}.",
                    self.fixture_leftovers.join(", ")
                ));
            }
            return Err(failure(Stage::Verify, detail));
        }
        self.stages.push(Stage::Verify);
        Ok(())
    }
}

/// One planned and linked path with what lowering and posting it needs.
struct Linked<'a> {
    path: &'a Toolpath,
    machine: &'a MachineModel,
    setup: &'a Setup,
    tolerance: ToleranceBudget,
    scene: &'a ClearanceScene<'a>,
    stock: &'a dyn StockView,
    assembly: &'a Assembly,
    tool_number: u32,
    tool_comment: String,
}

fn prepare_planning_stock(
    slice: &Slice<'_>,
    blank: &AnalyticStock,
    tolerance: ToleranceBudget,
) -> Result<Option<DexelStock>, Failure> {
    if slice.preparation.is_empty() {
        return Ok(None);
    }
    let mut tools = ToolTable::new();
    for operation in slice.preparation {
        let id = &operation.path.tool;
        if tools.get(id).is_none() {
            let tool = slice.case.tool(&id.0).ok_or_else(|| {
                failure(
                    Stage::Configure,
                    format!("Preparation tool {} is absent from the case", id.0),
                )
            })?;
            tools.insert(
                id.clone(),
                tool.assembly().map_err(|e| failure(Stage::Configure, e))?,
            );
        }
    }
    // As in the app, keep the maximum transverse distance to a native ray
    // within the tolerance used for planning.
    let spacing = slice.spacing_mm.min(tolerance.total() * 2.0_f64.sqrt());
    let mut stock = DexelStock::from_analytic(
        blank,
        Settings {
            spacing: Some(spacing),
            finish_tolerance: tolerance.total(),
        },
    )
    .map_err(|e| failure(Stage::Configure, e))?;
    for operation in slice.preparation {
        stock = stock
            .commit(
                &operation.path,
                &tools,
                CommitOptions {
                    budget: tolerance,
                    ..CommitOptions::default()
                },
            )
            .map_err(|e| failure(Stage::Configure, e))?;
        if let Some(collision) = stock
            .last_commit()
            .and_then(|commit| commit.collisions.first())
        {
            return Err(failure(
                Stage::Configure,
                format!(
                    "Preparation {} hit stock: {collision:?}",
                    operation.path.op.0
                ),
            ));
        }
    }
    Ok(Some(stock))
}

fn replay_preparation(slice: &Slice<'_>) -> Result<Simulation, Failure> {
    let mut case = slice.case.clone();
    case.operations = slice.preparation.to_vec();
    let replay = sweep::sweep(&case, sweep::Level::L3, slice.spacing_mm)
        .map_err(|e| failure(Stage::Simulate, e))?;
    if let Some(collision) = replay.simulation.collisions.first() {
        return Err(failure(
            Stage::Simulate,
            format!("Preparation hit stock: {collision:?}"),
        ));
    }
    if let Some(collision) = replay.fixture_collisions.first() {
        return Err(failure(
            Stage::Simulate,
            format!("Preparation hit a fixture: {collision:?}"),
        ));
    }
    if let Some(collision) = replay.part_collisions.first() {
        return Err(failure(
            Stage::Simulate,
            format!("Preparation hit the part: {collision:?}"),
        ));
    }
    Ok(replay.simulation)
}

fn failure(stage: Stage, detail: impl fmt::Display) -> Failure {
    Failure {
        stage,
        detail: detail.to_string(),
        plan_error: None,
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
