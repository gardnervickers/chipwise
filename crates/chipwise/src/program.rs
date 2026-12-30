//! Shared mounting, tool assignments and lowering for job playback and output.
//!
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise_cam::{
    NO_TOOLPATHS, OperationOutcome, Part, Planned, SetupProgram,
    chain::{self, ChainError},
    effective_tool_library,
    engine::{
        environment::{
            ProgramGeometry, ResolvedFixture, assembly_for_machine, fixture_meshes, import_library,
            setup_mount, table_fit, tool_definition,
        },
        spec::{settings::CLEARANCE, targets::ROUGHING},
    },
};
use chipwise_cutter::Assembly;
use chipwise_kinematics::{Lowered, TcpMove, jerk_time::MoveTimes};
use chipwise_post::{
    PathMode,
    tcp::{self, ToolAssignment},
};
use chipwise_sim::motion::Timing;
use chipwise_toolpath::{MachineEvent, Span};

use serde_json::Value;

use crate::replay::ReplayMemo;

mod rotary;
pub(crate) use chipwise_cam::chain::motion::{LoweringTraces, RotaryBindings};
use chipwise_cam::chain::motion::{MotionInputs, MotionMemo};
pub(crate) use rotary::{Qualification, qualify_rotary};

pub struct LoweredSetup {
    pub lowering: chain::LowerOutput,
    pub definitions: BTreeMap<String, chipwise_tools::Tool>,
    pub assignments: BTreeMap<String, ToolAssignment>,
    pub library: chipwise_tools::Library,
    /// Tool assemblies by tool id, as lowering checked them.
    pub assemblies: BTreeMap<String, Assembly>,
    /// The setup's fixtures for these operations, in the part frame.
    pub fixtures: Vec<ResolvedFixture>,
    /// How far every tool must stay from those fixtures, in mm.
    pub fixture_clearance_mm: f64,
}

/// The clock for a setup's planned motion. Timing remains separate from the
/// exact-stop lowering, which is also used to audit and post the program.
pub struct PlaybackProgram {
    pub(crate) setup: LoweredSetup,
    pub(crate) controller: Option<MoveTimes>,
}

impl PlaybackProgram {
    /// Match the post's path mode without emitting or decoding a program.
    /// A retained planning collision does not change the controller model
    /// of physically lowered motion. An explicit blend needs certified caps,
    /// and nominal preview motion after failed lowering uses its own clock.
    pub fn build(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
        preview: bool,
    ) -> Result<Self, ChainError> {
        let preview = preview || has_collision(planned, &program.setup);
        let mut model = (|| {
            let dialect = crate::post::lookup(&planned.job.postprocessor).ok()?;
            let options = crate::post::tcp_options(planned, None).ok()?;
            let options = crate::post::for_dialect(dialect.as_ref(), &options);
            (!preview || options.path_mode != Some(PathMode::Blend)).then_some((dialect, options))
        })();
        let certify = model
            .as_mut()
            .map(|(_, options)| options)
            .filter(|options| options.path_mode == Some(PathMode::Blend));
        let (setup, _) = LoweredSetup::build_inner(
            part, planned, program, canceled, certify, memo, preview, None,
        )?;
        let controller = model
            .filter(|_| !setup.lowering.used_nominal_motion())
            .and_then(|(dialect, options)| {
                chain::controller_times(&setup.lowering, dialect.as_ref(), &options)
                    .ok()
                    .flatten()
            });
        Ok(Self { setup, controller })
    }

    pub fn lowered(&self) -> &Lowered {
        &self.setup.lowering.lowered
    }

    /// Model that supplies this playback clock.
    pub fn timing(&self) -> Timing {
        if self.controller.is_some() {
            Timing::Controller
        } else {
            Timing::Feed
        }
    }

    /// Setup seconds, including dwell before, between and after moves.
    pub fn total_s(&self) -> f64 {
        self.controller
            .as_ref()
            .map_or(self.lowered().total_time_s, |times| times.total_s)
    }

    /// Each move's start and duration on the playback clock. Preserve
    /// pauses at their original boundaries, including inside canned cycles.
    pub fn moves(&self) -> impl Iterator<Item = (&TcpMove, f64, f64)> {
        scheduled_moves(self.lowered(), self.controller.as_ref())
    }
}

fn scheduled_moves<'a>(
    lowered: &'a Lowered,
    controller: Option<&'a MoveTimes>,
) -> impl Iterator<Item = (&'a TcpMove, f64, f64)> {
    let mut nominal_end = 0.;
    let mut played_end = 0.;
    lowered.moves().enumerate().map(move |(index, motion)| {
        let exact = motion.achievable_duration_s();
        let Some(times) = controller else {
            return (motion, motion.start_s, exact);
        };
        let start = played_end + (motion.start_s - nominal_end).max(0.);
        nominal_end = motion.start_s + exact;
        let duration = times.moves[index];
        played_end = start + duration;
        (motion, start, duration)
    })
}

#[test]
fn playback_preserves_dwell_gaps_and_times_achieved_feed_per_move() {
    use chipwise_kinematics::{LoweredItem, TcpMotion, lower::Source};
    use chipwise_toolpath::{Feed, MoveKind};
    let line = |start_s| {
        LoweredItem::Move(TcpMove {
            motion: TcpMotion::Linear,
            semantic: MoveKind::Cut,
            from: [0.; 6],
            to: [10., 0., 0., 0., 0., 0.],
            feed: Feed::PerMinute(600.),
            spindle_rpm: None,
            duration_s: 1.,
            achievable_duration_s: Some(2.),
            start_s,
            op: 0,
            tool: 0,
            stations: Box::default(),
            source: Source { span: 0, index: 0 },
            tag: None,
            flags: Default::default(),
        })
    };
    let program = Lowered {
        items: vec![line(1.), line(6.)],
        total_time_s: 8.,
        ..Default::default()
    };
    let controller = MoveTimes {
        moves: vec![1.5, 4.],
        total_s: 9.5,
    };
    let moves = |times| {
        scheduled_moves(&program, times)
            .map(|(motion, start, duration)| {
                let movement =
                    chipwise_sim::lowered::timed_joint_move(&program, motion, start, duration);
                (
                    movement.t0,
                    movement.time_at(0.5),
                    movement.t1,
                    movement.mean_feed(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        moves(Some(&controller)),
        [(1., 1.75, 2.5, 400.), (5.5, 7.5, 9.5, 150.)]
    );
    assert_eq!(moves(None), [(1., 2., 3., 300.), (6., 7., 8., 300.)]);
}

pub(crate) struct LoweringEvidence {
    pub(crate) published: Option<[u8; 32]>,
    /// The content of every input of the lowered motion, which names it.
    /// `None` when reuse is off or an input cannot be keyed.
    pub(crate) motion: Option<[u8; 32]>,
    /// The setup-wide inputs of the lowering, and the key of each
    /// operation's lowering, which name each operation's motion.
    pub(crate) operations: Option<([u8; 32], Vec<[u8; 32]>)>,
    // Export can supply this prior lowering even from a different job. Its
    // motion and blend-certification request must both match.
    proof: Option<PostProof>,
    /// Geometry and blank that the independent fixture/part clearance stage
    /// replays against, covered by the motion key.
    pub(crate) replay_part: chipwise_geom::TriMesh,
    pub(crate) replay_blank: chipwise_stockview::AnalyticStock,
}

struct PostProof {
    motion: [u8; 32],
    options: [u8; 32],
}

/// The plan's record of a setup, or of the first setup when none is named.
pub fn plan_setup<'a>(planned: &'a Planned, setup: Option<&str>) -> Result<&'a Value, String> {
    let setups = planned.plan["setups"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if let Some(id) = setup {
        return setups
            .iter()
            .find(|setup| setup["id"] == id)
            .ok_or_else(|| format!("unknown setup {id:?}"));
    }
    setups
        .first()
        .ok_or_else(|| "plan has no display setup".into())
}

/// The outcome of each operation in this setup whose path is retained for
/// collision review. Each one holds the setup's program by itself.
pub(crate) fn collisions<'a>(
    outcomes: &'a [OperationOutcome],
    setup_id: &'a str,
) -> impl Iterator<Item = &'a OperationOutcome> + 'a {
    outcomes
        .iter()
        .filter(move |outcome| outcome["setup"] == setup_id && outcome.holds_collision())
}

/// An enabled operation in this setup has a path retained for collision review.
pub fn has_collision(planned: &Planned, setup_id: &str) -> bool {
    collisions(&planned.operation_outcomes, setup_id)
        .next()
        .is_some()
}

impl LoweredSetup {
    pub fn build(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
    ) -> Result<Self, ChainError> {
        let preview = has_collision(planned, &program.setup);
        Self::build_inner(part, planned, program, canceled, None, None, preview, None)
            .map(|(setup, _)| setup)
    }

    /// [Self::build] that takes the answers of earlier lowerings from
    /// `memo` and keeps its own there. The result is the same without it.
    pub fn build_remembering(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        memo: &ReplayMemo,
    ) -> Result<Self, ChainError> {
        let preview = has_collision(planned, &program.setup);
        Self::build_inner(
            part,
            planned,
            program,
            canceled,
            None,
            Some(memo),
            preview,
            None,
        )
        .map(|(setup, _)| setup)
    }

    /// Lower for viewing only: a move that hits a machine body or cannot
    /// reposition keeps its nominal motion. The result cannot be posted.
    /// With `memo`, as [Self::build_remembering].
    pub fn build_preview(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
    ) -> Result<Self, ChainError> {
        Self::build_inner(part, planned, program, canceled, None, memo, true, None)
            .map(|(setup, _)| setup)
    }

    pub fn build_for_post(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        post: &mut tcp::Options,
    ) -> Result<Self, ChainError> {
        Self::build_inner(part, planned, program, None, Some(post), None, false, None)
            .map(|(setup, _)| setup)
    }

    /// [Self::build_for_post] that stops once `canceled` is set. With
    /// `memo`, an operation whose blending was certified before, for the
    /// same moves, tool and scene, is not certified again, and a reposition
    /// checked before is not checked again.
    pub fn build_for_post_until(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        post: &mut tcp::Options,
        canceled: &AtomicBool,
        memo: Option<&ReplayMemo>,
    ) -> Result<Self, ChainError> {
        Self::build_inner(
            part,
            planned,
            program,
            Some(canceled),
            Some(post),
            memo,
            false,
            None,
        )
        .map(|(setup, _)| setup)
    }

    pub(super) fn for_output(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        post: &mut tcp::Options,
        canceled: Option<&AtomicBool>,
        memo: Option<&ReplayMemo>,
        previous: Option<&crate::post::Lowering>,
    ) -> Result<(Self, LoweringEvidence), ChainError> {
        Self::build_inner(
            part,
            planned,
            program,
            canceled,
            Some(post),
            memo,
            false,
            previous,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        part: &Part,
        planned: &Planned,
        program: &SetupProgram,
        canceled: Option<&AtomicBool>,
        mut post: Option<&mut tcp::Options>,
        memo: Option<&ReplayMemo>,
        preview: bool,
        previous: Option<&crate::post::Lowering>,
    ) -> Result<(Self, LoweringEvidence), ChainError> {
        let memo = memo.filter(|memo| memo.is_enabled());

        let selected = planned.checked_selection(&program.setup)?;
        let prepared = Prepared::prepare(
            part,
            planned,
            program,
            post.as_deref_mut(),
            selected.is_some(),
        )?;
        let meshes: Vec<_> = prepared.fixtures.iter().map(|f| f.as_mesh()).collect();
        // Never demote a checked selection to nominal collision preview.
        let inputs = prepared.inputs(&meshes, preview && selected.is_none());
        let env = &prepared.env;
        let machine = inputs.machine;
        let body_stock = prepared.body_stock;
        let trace = memo.is_some() || (post.is_some() && chipwise_cam::traces::reuse_enabled());
        // Binding is independent of trace reuse. Validate before considering
        // a previous lowering, even when no cache can be used.
        let request = inputs.request(trace || selected.is_some());
        let bound = selected
            .map(|b| b.checked(request.keys().map(|k| k.motion)))
            .transpose()?;
        let keys = request.keys().filter(|_| trace);
        let key = keys.map(|k| k.motion);
        // Table indexing after M6 assumes a withdrawn tool. Resolve the
        // job's stored retract policy before keying the post certificate.
        let axes = machine.rotaries();
        if !axes.is_empty()
            && axes
                .iter()
                .all(|axis| axis.side == chipwise_tools::RotarySide::Table)
            && let Some(options) = post.as_deref_mut()
        {
            options.g28 |= planned.effective_post_options.g28;
        }
        let certificate = post.as_deref().and_then(crate::post::options_key);
        let prior = previous.filter(|lowering| {
            lowering.evidence.proof.as_ref().is_some_and(|known| {
                Some(known.motion) == key && Some(known.options) == certificate
            })
        });
        let lowering = if let Some(prior) = prior {
            if let Some(options) = post.as_deref_mut() {
                options.clone_from(prior.certified());
            }
            prior.setup.lowering.clone()
        } else if let Some(selected) = bound {
            selected.clone()
        } else {
            request.lower(canceled, memo.map(motion_memo))?
        };
        let proof = key
            .zip(certificate)
            .map(|(motion, options)| PostProof { motion, options });
        if prior.is_none()
            && let Some(post) = post
            && (post.path_mode == Some(PathMode::Blend) || chain::controller_blends(post))
            // The controller's own rounding of rotary motion is not swept.
            && !chain::leave_rotary_rounding_unchecked(&env.machine, &program.toolpaths, post)
        {
            // Certification picks the moves that hold every rotary, with
            // any number of them, and sweeps each at its own tool axis.
            if let Some(stock) = body_stock {
                let scene = chain::clearance_scene(&env.part, &meshes, inputs.allowance)
                    .map_err(|error| error.to_string())?;
                chain::certify_blending(
                    &lowering,
                    &program.toolpaths,
                    scene,
                    stock,
                    &inputs.tools(),
                    post,
                );
            } else {
                chain::certify_blending_in(
                    &lowering,
                    &program.toolpaths,
                    &inputs.blend_scene(),
                    &inputs.tools(),
                    post,
                    memo.map(|memo| &memo.blends),
                );
            }
        }
        let evidence = LoweringEvidence {
            published: keys.map(|keys| keys.published),
            motion: key,
            operations: keys
                .as_ref()
                .and_then(|keys| Some((keys.scope(), keys.operation_keys(&lowering.lowered)?))),
            proof,
            replay_part: prepared.env.part,
            replay_blank: prepared.env.stock,
        };
        Ok((
            Self {
                lowering,
                definitions: prepared.definitions,
                assignments: prepared.assignments,
                library: prepared.library,
                assemblies: prepared.assemblies,
                fixtures: prepared.fixtures,
                fixture_clearance_mm: prepared.resolved_setup["fixture_clearance_mm"]
                    .as_f64()
                    .unwrap_or(0.0),
            },
            evidence,
        ))
    }
}

fn motion_memo(memo: &ReplayMemo) -> MotionMemo<'_> {
    MotionMemo {
        lowerings: &memo.lowerings,
        clearances: &memo.clearances,
    }
}

/// Resolve exactly the same assembly, mount, stock and operation inputs
/// when choosing a plan as when checking its playback or posting request.
struct Prepared<'a> {
    env: ProgramGeometry,
    setup: chipwise_kinematics::Setup,
    unseated: Option<chipwise_kinematics::MachineModel>,
    assemblies: BTreeMap<String, Assembly>,
    definitions: BTreeMap<String, chipwise_tools::Tool>,
    assignments: BTreeMap<String, ToolAssignment>,
    library: chipwise_tools::Library,
    fixtures: Vec<ResolvedFixture>,
    body_stock: Option<&'a dyn chipwise_stockview::StockSnapshot>,
    roughing_clearances: Vec<(&'a String, Option<f64>)>,
    resolved_setup: &'a Value,
    program: &'a SetupProgram,
}

impl<'a> Prepared<'a> {
    fn prepare(
        part: &Part,
        planned: &'a Planned,
        program: &'a SetupProgram,
        mut post: Option<&mut tcp::Options>,
        bound: bool,
    ) -> Result<Self, ChainError> {
        if program.toolpaths.is_empty() {
            return Err(NO_TOOLPATHS.into());
        }
        let env = ProgramGeometry::new(part, &planned.job)?;
        let library = import_library(&effective_tool_library(&planned.job)?)?;
        let resolved_setup = plan_setup(planned, Some(&program.setup))?;
        let mut setup = setup_mount(resolved_setup)?;
        // Seat the work on the machine's table bodies. Planning reports a setup
        // that does not fit, so its replay checks only the part and fixtures.
        let unseated = match table_fit(&env.machine, resolved_setup)? {
            Some(Ok(seat)) => {
                setup.table_from_work = Some(seat.table_from_work);
                None
            }
            Some(Err(_)) if bound => {
                return Err("The rotary schedule requires a seated setup".into());
            }
            Some(Err(_)) => Some(env.machine.without_bodies()),
            None => None,
        };
        let mut assemblies = BTreeMap::new();
        let mut definitions = BTreeMap::new();
        let mut assignments = BTreeMap::<String, ToolAssignment>::new();
        let mut explicit_registers = BTreeMap::new();
        let mut roughing_clearances = Vec::new();
        for path in &program.toolpaths {
            let id = &path.tool.0;
            let operation = planned
                .job
                .operations
                .iter()
                .find(|operation| operation.id == path.op.0)
                .ok_or_else(|| format!("Unknown canonical operation {}", path.op.0))?;
            if (post.is_some() || bound) && operation.kind == ROUGHING {
                let requested = operation.params[CLEARANCE.native]["value"]
                    .as_f64()
                    .or_else(|| operation.overrides.get(CLEARANCE.native)?.as_f64());
                roughing_clearances.push((&operation.id, requested));
            }
            if let Some(post) = post.as_deref_mut()
                && matches!(
                    operation.kind.as_str(),
                    "groove"
                        | "thread"
                        | "thread_mill"
                        | "tap"
                        | "tapping"
                        | "probe"
                        | "probing"
                        | "holes"
                        | "drilling"
                        | "spot"
                        | "counterbore"
                        | "bore"
                )
            {
                post.exact_operations.insert(operation.id.clone());
            }
            let definition = tool_definition(&library, operation, id)?;
            let assembly = assembly_for_machine(&library, &definition, &env.machine)?;
            if let Some(previous) = assemblies.get(id)
                && previous != &assembly
            {
                return Err(format!(
                    "Tool {id} has conflicting assemblies in setup {}",
                    program.setup
                )
                .into());
            }
            assemblies.insert(id.clone(), assembly);
            if let Some(gauge) = definition.assembly_gauge_length(library.holder_for(&definition)) {
                setup.gauge_lengths.insert(id.clone(), gauge);
            }
            let number = definition
                .number
                .ok_or_else(|| format!("Tool {id} has no tool number"))?;
            let assignment = assignments
                .entry(id.clone())
                .or_insert_with(|| ToolAssignment {
                    number,
                    length_register: number,
                    comment: Some(definition.post_comment(&definition.name)),
                });
            for span in &path.spans {
                if let Span::Event(MachineEvent::ToolChange {
                    number: requested,
                    length_register,
                    ..
                }) = span
                {
                    if *requested != number {
                        return Err(format!(
                            "Tool {id} requests T{requested}; catalog assigns T{number}"
                        )
                        .into());
                    }
                    if explicit_registers
                        .insert(id, *length_register)
                        .is_some_and(|previous| previous != *length_register)
                    {
                        return Err(format!("Tool {id} has conflicting length registers").into());
                    }
                    assignment.length_register = *length_register;
                }
            }
            definitions.insert(id.clone(), definition);
        }
        let operations: Vec<_> = program
            .toolpaths
            .iter()
            .map(|path| path.op.0.as_str())
            .collect();
        let fixtures = fixture_meshes(resolved_setup, &operations)?;
        let body_stock = if matches!(&planned.job.stock, chipwise_cam::Stock::Mesh { .. }) {
            Some(
                program
                    .entry_stock
                    .as_deref()
                    .ok_or("Missing setup entry material for the selected stock body")?,
            )
        } else {
            // A later setup starts on the actual committed prefix. Replacing
            // it with the untouched analytic blank would lose every cut.
            program.entry_stock.as_deref()
        };

        Ok(Self {
            env,
            setup,
            unseated,
            assemblies,
            definitions,
            assignments,
            library,
            fixtures,
            body_stock,
            roughing_clearances,
            resolved_setup,
            program,
        })
    }

    fn inputs<'b>(
        &'b self,
        meshes: &'b [chain::FixtureMesh<'b>],
        preview: bool,
    ) -> MotionInputs<'b> {
        MotionInputs {
            body_stock: self.body_stock,
            env: &self.env,
            machine: self.unseated.as_ref().unwrap_or(&self.env.machine),
            mount: &self.setup,
            paths: &self.program.toolpaths,
            fixtures: meshes,
            assemblies: &self.assemblies,
            allowance: self
                .program
                .allowances
                .values()
                .copied()
                .fold(0.0, f64::max),
            preview,
            indexes: &self.program.rotary_indexes,
            incoming: &self.program.incoming_stock,
            roughing_clearances: &self.roughing_clearances,
        }
    }
}
