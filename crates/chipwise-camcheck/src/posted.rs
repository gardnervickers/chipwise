//! Lowering, post configuration and downloadable program evidence for L4.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::BTreeMap;

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Part, Rigid, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_kinematics::{LowerOptions, Lowered, MachineModel, Setup, lower, profiles};
use chipwise_post::{
    WorkOffset,
    tcp::{self, Posted, Request, ToolAssignment},
};
use chipwise_sim::verdict::{RemovalAuthorization, Simulation};

use crate::{
    Case, Error,
    engagement::PostedEngagement,
    gate::Gate,
    metrics::Metrics,
    sweep::{Motion, Sweep},
};

pub(crate) mod machine;

/// Lowered input and checked program for a coupon or registered case.
#[derive(Debug)]
pub struct PostedCase {
    /// Profile used for lowering and decoding.
    pub machine: MachineModel,
    /// Mounting and physical reference used for the post.
    pub setup: Setup,
    /// Exact lowering input to the post.
    pub lowered: Lowered,
    /// Checked controller program and line map.
    pub program: Posted,
    pub(crate) rigid: Rigid<Part, Part>,
    pub(crate) levers: BTreeMap<String, f64>,
}

/// L4 replay for Lab consumers, with a physical line per indexed sweep move.
pub struct PostedReplay {
    /// Shared stock and fixture sweep of the decoded program.
    pub sweep: Sweep,
    /// Physical NC lines in the order of the sweep's indexed move origins.
    pub physical_lines: Vec<usize>,
    /// Independently decoded rapid commands, one flag per indexed sweep move.
    pub commanded_rapid: Vec<bool>,
    /// L5 comparisons of the decoded tip and axis with pre-post replay.
    pub fidelity_gates: Vec<Gate>,
}

/// Independently decoded NC motion and its correspondence to the lowered program.
pub struct DecodedProgram {
    pub(crate) motion: Motion,
    pub(crate) physical_lines: Vec<usize>,
    pub(crate) commanded_rapid: Vec<bool>,
    pub(crate) fidelity_gates: Vec<Gate>,
    pub(crate) spacing_mm: f64,
    pub(crate) machine_trace: Option<machine::Trace>,
}

impl DecodedProgram {
    /// Simulate the decoded motion against this program's original case.
    pub fn simulate(self, case: &Case) -> Result<PostedReplay, Error> {
        self.simulate_program(case, None, None)
    }

    /// Simulate against the final material and sampling grid from an earlier replay.
    pub fn simulate_from_stock(
        self,
        case: &Case,
        incoming: Simulation,
    ) -> Result<PostedReplay, Error> {
        self.simulate_program(case, Some(Box::new(incoming)), None)
    }

    fn simulate_program(
        self,
        case: &Case,
        incoming: Option<Box<Simulation>>,
        removal: Option<RemovalAuthorization>,
    ) -> Result<PostedReplay, Error> {
        let machine_collision = self
            .machine_trace
            .map(|trace| trace.first_collision(case, &self.motion))
            .transpose()?
            .flatten();
        let mut sweep =
            crate::sweep::sweep_motion(case, self.motion, self.spacing_mm, incoming, removal)?;
        sweep.machine_collision = machine_collision;
        Ok(PostedReplay {
            sweep,
            physical_lines: self.physical_lines,
            commanded_rapid: self.commanded_rapid,
            fidelity_gates: self.fidelity_gates,
        })
    }
}

impl PostedReplay {
    /// Sample engagement against historical replay stock, with an explicit
    /// maximum path step for convergence studies.
    pub fn engagement(&self, case: &Case, path_step_mm: f64) -> Result<PostedEngagement, Error> {
        crate::engagement::measure(case, self, path_step_mm)
    }

    /// Measure the swept stock and attribute findings to physical NC lines.
    pub fn measure(&self, case: &Case, spacing_mm: f64) -> Result<Metrics, Error> {
        crate::sweep::posted::measure(case, self, spacing_mm, None, true)
    }
}

impl PostedCase {
    /// Assemble evidence from a caller's lowering and checked TCP post.
    ///
    /// Supply the same machine and setup used for lowering and posting, with
    /// the axis levers used during lowering keyed by canonical tool ID.
    pub fn from_program(
        machine: MachineModel,
        setup: Setup,
        lowered: Lowered,
        program: Posted,
        levers: BTreeMap<String, f64>,
    ) -> Result<Self, Error> {
        if lowered.tools.iter().any(|tool| {
            !levers
                .get(&tool.id.0)
                .is_some_and(|lever| lever.is_finite() && *lever >= 0.0)
        }) {
            return Err(Error::Invalid("Missing or invalid tool axis lever".into()));
        }
        machine
            .kinematics(&setup)
            .map_err(|e| Error::Invalid(e.to_string()))?;
        let [a, b, _, x, d, e, _, y, g, h, _, z, ..] = setup.work_from_part;
        let axis = |vector: Vec3| {
            Unit3::new(vector).ok_or_else(|| Error::Invalid("Invalid work mounting".into()))
        };
        let rigid = Rigid::from_axes(
            Vec3::new(x, y, z),
            axis(Vec3::new(a, d, g))?,
            axis(Vec3::new(b, e, h))?,
            1e-8,
        )
        .map_err(crate::case::geom_error)?;
        Ok(Self {
            machine,
            setup,
            lowered,
            program,
            rigid,
            levers,
        })
    }

    /// Parse the posted text with the simulator and sample the decoded motion.
    pub fn decode(&self, spacing_mm: f64) -> Result<DecodedProgram, Error> {
        if !spacing_mm.is_finite() || spacing_mm <= 0.0 {
            return Err(Error::Invalid("Sweep needs a positive finite pitch".into()));
        }
        crate::sweep::posted::decode(self, spacing_mm)
    }

    /// Decode and sweep this program. Supply the same case used to post it.
    pub fn replay(&self, case: &Case, spacing_mm: f64) -> Result<PostedReplay, Error> {
        self.decode(spacing_mm)?.simulate(case)
    }

    /// Decode and sweep this program with operation-scoped removal volumes.
    /// The authorization receives indexes in case operation order.
    pub fn replay_with_removal(
        &self,
        case: &Case,
        spacing_mm: f64,
        removal: impl Into<RemovalAuthorization>,
    ) -> Result<PostedReplay, Error> {
        self.decode(spacing_mm)?
            .simulate_program(case, None, Some(removal.into()))
    }
}

/// Borrowed selections for a posted replay or export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct L4Options<'a> {
    /// Bundled machine profile name or path to a JSON or YAML profile.
    pub machine: &'a str,
    /// TCP post dialect identifier.
    pub dialect: &'a str,
    /// Named case transform to use as the initial part-to-work mounting.
    pub setup: Option<&'a str>,
    /// Enable native spline output on a capable post and machine.
    pub native_splines: bool,
}

impl<'a> L4Options<'a> {
    /// Use the selected machine with the default ISO TCP dialect and identity mounting.
    pub const fn new(machine: &'a str) -> Self {
        Self {
            machine,
            dialect: "iso-tcp",
            setup: None,
            native_splines: false,
        }
    }
}

/// Lower and post a case with the selected profile, dialect and optional mounting.
pub fn post_case(case: &Case, options: L4Options<'_>) -> Result<PostedCase, Error> {
    let rigid = options
        .setup
        .map(|name| {
            case.transforms
                .iter()
                .find(|setup| setup.name == name)
                .map(|setup| setup.rigid)
                .ok_or_else(|| Error::Invalid(format!("Unknown case setup {name}")))
        })
        .transpose()?
        .unwrap_or_else(Rigid::identity);
    post_with_setup(case, options, rigid)
}

pub(crate) fn post_with_setup(
    case: &Case,
    options: L4Options<'_>,
    rigid: Rigid<Part, Part>,
) -> Result<PostedCase, Error> {
    post_with_machine(
        case,
        resolve_profile(options.machine)?,
        options.dialect,
        &tcp::Options {
            native_splines: options.native_splines,
            ..tcp::Options::default()
        },
        rigid,
    )
}

pub(crate) fn post_with_machine(
    case: &Case,
    machine: MachineModel,
    dialect: &str,
    options: &tcp::Options,
    rigid: Rigid<Part, Part>,
) -> Result<PostedCase, Error> {
    let dialect = tcp::lookup(dialect)
        .ok_or_else(|| Error::Invalid(format!("Unknown TCP dialect {dialect}")))?;
    let CaseLowering {
        machine,
        setup,
        lowered,
        options: lower_options,
    } = lower_case_with_machine(case, machine, rigid)?;
    let assignments = case
        .tools
        .iter()
        .map(|tool| {
            (
                tool.id().into(),
                ToolAssignment {
                    number: tool.number(),
                    length_register: tool.number(),
                    comment: Some(tool.definition.post_comment(tool.id())),
                },
            )
        })
        .collect();
    let names = BTreeMap::new();
    let request = Request {
        lowered: &lowered,
        machine: &machine,
        setup: &setup,
        tools: &assignments,
        operation_names: &names,
        work_offset: WorkOffset::G54,
        header_comments: std::slice::from_ref(&case.title),
        lowering_options: Some(&lower_options),
    };
    let program =
        tcp::post(&request, dialect.as_ref(), options).map_err(|e| Error::Oracle(e.to_string()))?;
    Ok(PostedCase {
        machine,
        setup,
        lowered,
        program,
        rigid,
        levers: lower_options.tool_axis_levers,
    })
}

pub(crate) struct CaseLowering {
    pub machine: MachineModel,
    pub setup: Setup,
    pub lowered: Lowered,
    pub options: LowerOptions,
}

pub(crate) fn lower_case(
    case: &Case,
    profile: &str,
    rigid: Rigid<Part, Part>,
) -> Result<CaseLowering, Error> {
    lower_case_with_machine(case, resolve_profile(profile)?, rigid)
}

fn resolve_profile(profile: &str) -> Result<MachineModel, Error> {
    let machine = if profiles::NAMES.contains(&profile) {
        profiles::named(profile)
    } else {
        MachineModel::from_path(profile)
    };
    machine.map_err(|error| Error::Invalid(error.to_string()))
}

fn lower_case_with_machine(
    case: &Case,
    machine: MachineModel,
    rigid: Rigid<Part, Part>,
) -> Result<CaseLowering, Error> {
    case.check_inputs()?;
    let mut setup = Setup {
        work_from_part: transpose_array(rigid),
        work_offset: Some([0.0; 3]),
        ..Setup::default()
    };
    let mut levers = BTreeMap::new();
    for tool in &case.tools {
        let reach = tool.assembly()?.reach();
        let length = tool
            .definition
            .assembly_gauge_length(tool.holder.as_ref())
            .unwrap_or(reach);
        setup.gauge_lengths.insert(tool.id().into(), length);
        levers.insert(tool.id().into(), reach);
    }
    let entry = case.operations.iter().find_map(|op| {
        op.path
            .spans
            .iter()
            .find_map(|span| span.start_pose().map(|pose| (span, pose)))
            .map(|(span, pose)| {
                (
                    span,
                    pose,
                    levers.get(&op.path.tool.0).copied().unwrap_or_default(),
                )
            })
    });
    use chipwise_toolpath::Span;
    let initial = entry.filter(|(span, _, _)| match span {
        Span::ConstantAxis { moves, .. } => {
            matches!(moves[0].kind, chipwise_toolpath::MoveKind::Lead)
                || !moves[0].kind.is_cutting()
        }
        Span::Simultaneous { samples, .. } => !samples[0].kind.is_cutting(),
        Span::Spline { kind, .. } => {
            *kind == chipwise_toolpath::MoveKind::Lead || !kind.is_cutting()
        }
        Span::Cycle { .. } | Span::Reposition { .. } => true,
        Span::Event(_) => false,
    });
    if let Some((_, pose, reach)) = initial {
        let kin = machine
            .kinematics(&setup)
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let neutral = chipwise_geom::Vec3::from_array(kin.forward([0.0; 6]).axis);
        let axis = pose.axis.get();
        // Start on the clearance side of the authored entry pose when a
        // rotary alignment is needed. The entire approach is still swept.
        let tip = if axis.distance(neutral) > 1e-8 {
            let [min, max] = stock_bounds(case.stock);
            let outward = (pose.tip - pose.tip.clamp(min, max)).normalize_or_zero();
            let approach = (axis + 2.0 * outward).normalize();
            pose.tip + approach * (reach + 10.0)
        } else {
            pose.tip
        };
        setup.start_joints = Some([tip.x, tip.y, tip.z, 0.0, 0.0, 0.0]);
    }
    let tolerance = case.validation_budget.map_or_else(
        || {
            ToleranceBudget::finishing()
                .scaled_to(case.tolerance_mm)
                .map_err(|err| Error::Invalid(err.to_string()))
        },
        Ok,
    )?;
    let lower_options = LowerOptions {
        tolerance,
        tool_axis_levers: levers,
        ..LowerOptions::default()
    };
    let paths: Vec<_> = case.operations.iter().map(|op| op.path.clone()).collect();
    let lowered = if machine.bodies().is_empty() {
        lower(&paths, &machine, &setup, &lower_options, None)
    } else {
        let blank = machine::initial_stock(case)?;
        let geometry = machine::Geometry::new(case, &machine, &blank)?;
        lower(&paths, &machine, &setup, &lower_options, Some(&geometry))
    }
    .map_err(|e| Error::Lowering(e.to_string()))?;
    Ok(CaseLowering {
        machine,
        setup,
        lowered,
        options: lower_options,
    })
}

pub(crate) fn stock_bounds(stock: StockShape) -> [Vec3; 2] {
    match stock {
        StockShape::Box { min, max } => [min.into(), max.into()],
        StockShape::Cylinder { start, end, radius } => {
            let start: Vec3 = start.into();
            let end: Vec3 = end.into();
            let axis = (end - start).normalize_or_zero();
            let spread = (Vec3::ONE - axis * axis).max(Vec3::ZERO).sqrt() * radius;
            [start.min(end) - spread, start.max(end) + spread]
        }
    }
}

fn transpose_array(rigid: Rigid<Part, Part>) -> [f64; 16] {
    let matrix = rigid.to_matrix().to_cols_array();
    std::array::from_fn(|i| matrix[(i % 4) * 4 + i / 4])
}

#[cfg(test)]
#[path = "posted_tests.rs"]
pub(crate) mod tests;
