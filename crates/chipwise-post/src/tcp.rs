//! Checked posting of canonical, lowered TCP motion.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod blocks;
pub use blocks::{BlockStore, OperationBlocks};
mod curve;
mod dialect;
mod emit;
mod feed_limit;
mod finding;
mod pivot;
mod readback;
mod stretch;
pub use stretch::{PostedStretch, StretchKey, StretchState, StretchStore, post_whole};

pub use dialect::{
    AngularFeed, Descriptor, Dialect, FeedLimit, Options, Orientation, Switch, UncheckedBlend,
    lookup, pivot_for, pivot_options, registry,
};
pub use emit::{blend_candidate, blend_tolerance_mm};

use std::{collections::BTreeMap, fmt};

use chipwise_gcode::contract::MachineConfig;
use chipwise_gcode::linuxcnc::TracedProgram;
use chipwise_geom::{Point3, tolerance::ToleranceBudget};
use chipwise_kinematics::{
    Joints, LowerOptions, Lowered, LoweredItem, MachineModel, Point, Setup, Source, TcpMotion,
    TcpMove, Transform,
};
use serde::Serialize;

use crate::PathMode;

use crate::WorkOffset;

/// A canonical tool's controller assignment.
#[derive(Debug, Clone, Serialize)]
pub struct ToolAssignment {
    /// T number.
    pub number: u32,
    /// H number, which may be different from T.
    pub length_register: u32,
    /// Optional human-readable tool label.
    pub comment: Option<String>,
}

/// Inputs shared by all TCP dialects.
pub struct Request<'a> {
    /// Ordered motion and events produced by lowering.
    pub lowered: &'a Lowered,
    /// Machine that lowered this program.
    pub machine: &'a MachineModel,
    /// Mounting, optional carriage offset and optional gauge references.
    pub setup: &'a Setup,
    /// Controller tools by canonical ID.
    pub tools: &'a BTreeMap<String, ToolAssignment>,
    /// Human-readable operation labels.
    pub operation_names: &'a BTreeMap<String, String>,
    /// Controller work coordinate system.
    pub work_offset: WorkOffset,
    /// Passive program comments.
    pub header_comments: &'a [String],
    /// The lowering budget and lever overrides, if supplied.
    pub lowering_options: Option<&'a LowerOptions>,
}

/// One-based inclusive physical NC line range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Lines {
    /// First line.
    pub first: usize,
    /// Last line.
    pub last: usize,
}

impl Lines {
    /// Test whether a physical line belongs to this range.
    pub fn contains(self, line: usize) -> bool {
        self.first <= line && line <= self.last
    }
}

/// Canonical attribution for one lowered move.
#[derive(Debug, Clone, Serialize)]
pub struct MoveLines {
    /// Lowered item table index.
    pub item: usize,
    /// Canonical operation table index.
    pub operation: usize,
    /// Canonical span and move, sample or hole index.
    pub source: Source,
    /// Physical line range. Empty when rounding collapses the block.
    pub lines: Option<Lines>,
}

/// Physical lines of a controller-managed tool change.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ToolChange {
    /// Line containing M6.
    pub line: usize,
    /// Optional unchecked controller-managed G28 retract.
    pub retract_line: Option<usize>,
    /// Physical line containing the length register selection.
    pub length_line: usize,
    /// Physical tool number.
    pub number: u32,
}

/// Work-coordinate heights used by a posted XYZ operation, in millimetres.
#[derive(Debug, Clone, Default, Serialize)]
pub struct OperationHeights {
    /// Highest programmed Z for positioning at XY after M6.
    pub safe_z_after_tool_change_mm: Option<f64>,
    /// Highest Z held during a lateral rapid outside the M6 entry sequence.
    pub clearance_z_mm: Option<f64>,
    /// Highest operation-local withdrawal endpoint, including decoded cycle returns.
    pub retract_z_mm: Option<f64>,
}

/// Association of an independently decoded motion with a lowered move.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DecodedMove {
    /// Physical NC line shared by both decoders.
    pub line: usize,
    /// Index in the flattened lowered move sequence.
    pub move_index: usize,
    /// Consecutive equal-angle index chords represented by this one
    /// joint-mode rapid. One for ordinary motions.
    pub index_steps: usize,
    /// Start fraction in that move, for tessellated output.
    pub start_fraction: f64,
    /// End fraction in that move, for tessellated output.
    pub end_fraction: f64,
    /// Native cubic covering the entire canonical source. The move index
    /// points to the first lowered chord for provenance.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spline: bool,
    /// Maximum displacement of a controller blend from the nominal move.
    #[serde(skip_serializing_if = "is_zero_mm")]
    pub blend_mm: f64,
}

fn is_zero_mm(value: &f64) -> bool {
    *value == 0.0
}

/// Path control applied to the emitted motion of one operation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPathControl {
    /// Modal code used for cutting. Exact transitions can surround blended motion.
    pub mode: &'static str,
    /// Maximum commanded blend tolerance in millimetres, when blending was used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance_mm: Option<f64>,
}

/// Evidence from mandatory program readback.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Checks {
    /// Maximum part-frame tip deviation in mm, including chord error.
    pub max_tip_error_mm: f64,
    /// Maximum controller deviation reserved along the decoded program.
    #[serde(skip_serializing_if = "is_zero_mm")]
    pub max_blend_deviation_mm: f64,
    /// Maximum post-induced axis deviation in radians.
    pub max_axis_error_rad: f64,
    /// Maximum unwrapped rotary endpoint error in degrees.
    pub max_rotary_error_deg: f64,
    /// Maximum nominal pure-rotary duration error in seconds.
    pub max_rotary_time_error_s: f64,
    /// Arc and helix blocks.
    pub arcs: usize,
    /// Analytic arcs and helices emitted as chords.
    pub linearized_arcs: usize,
    /// Cubic B-splines emitted as native G5 blocks.
    #[serde(skip_serializing_if = "is_zero")]
    pub splines: usize,
    /// Cycle items emitted as canned cycles.
    pub cycles: usize,
    /// Cycle items emitted as expanded moves.
    pub expanded_cycles: usize,
    /// Budget for decimal and plane rounding in mm.
    pub rounding_mm: f64,
    /// Chord budget in mm, reserved from the post stage share.
    pub linearization_mm: f64,
    /// Chord allowed on a rapid in mm. It is an allowance on clearance, not
    /// on the cut surface: a pivot post may chord a turning rapid this far.
    pub rapid_chord_mm: f64,
    /// Seconds a pivot post adds to the planned time so that each turning
    /// block starts and ends at rest, as the simulator times G93 blocks.
    /// The posted cycle is the lowered one plus this. Whether a controller
    /// blends through the blocks instead is unmeasured (#361).
    #[serde(skip_serializing_if = "is_zero_mm")]
    pub pivot_stop_s: f64,
    /// The tool axis the program commands on its cutting moves, read back
    /// from the machine as the program finds it ([commanded_config]), against
    /// the planned axis. Present only when that start differs from the first
    /// move's rotaries, which the rest of the readback assumes; otherwise
    /// the rotary checks above already bound it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis_departure: Option<AxisDeparture>,
}

impl Checks {
    /// The program holds the tool on its planned axis on every cutting move,
    /// within [chipwise_kinematics::AXIS_DEPARTURE_TOLERANCE_DEG].
    pub fn holds_planned_axis(&self) -> bool {
        self.axis_departure.is_none_or(|departure| {
            departure.degrees <= chipwise_kinematics::AXIS_DEPARTURE_TOLERANCE_DEG
        })
    }
}

/// How far the commanded tool axis is from the planned one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AxisDeparture {
    /// Largest angle between the two over the cutting moves, in degrees.
    pub degrees: f64,
    /// The first line beyond the tolerance, or the line of the largest angle
    /// when none is.
    pub line: usize,
}

/// The decoder inputs for the machine as the program finds it.
///
/// [Posted::machine_config] starts each rotary where the first lowered move
/// does, an angle the program never commands when it starts there. The
/// controller starts where the setup declares ([Setup::start_joints]), and
/// with every rotary at zero, its home, when the setup declares nothing.
pub fn commanded_config(config: &MachineConfig, start_joints: Option<Joints>) -> MachineConfig {
    let start = start_joints.unwrap_or([0.0; 6]);
    let mut config = config.clone();
    for (axis, value) in [
        &mut config.rotary_a,
        &mut config.rotary_b,
        &mut config.rotary_c,
    ]
    .into_iter()
    .zip(&start[3..])
    {
        if let Some(axis) = axis {
            axis.initial_deg = *value;
        }
    }
    config
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// A joint velocity violation requested by a TCP feed word.
#[derive(Debug, Clone, Serialize)]
pub struct JointVelocityWarning {
    /// One-based physical block number.
    pub line: usize,
    /// Physical joint address.
    pub joint: String,
    /// Requested velocity, in mm/s or degrees/s.
    pub requested: f64,
    /// Profile limit in the same units.
    pub limit: f64,
}

/// The programmed feeds of one operation's cutting moves, in mm/min: the
/// first few distinct feeds in program order and the range of them all.
/// Its size is bounded, however many feeds the program uses.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CutFeeds {
    /// Up to [`CutFeeds::LISTED`] distinct feeds, in the order the program
    /// first cuts at them.
    pub listed: Vec<f64>,
    /// Whether the program cuts at further feeds than those listed.
    pub more: bool,
    /// The slowest and the fastest feed, when the operation cuts at all.
    pub range: Option<[f64; 2]>,
}

impl CutFeeds {
    /// Most distinct feeds listed.
    pub const LISTED: usize = 8;

    /// Count a cutting move programmed at `feed`.
    pub fn add(&mut self, feed: f64) {
        self.range = Some(self.range.map_or([feed, feed], |[slowest, fastest]| {
            [slowest.min(feed), fastest.max(feed)]
        }));
        if !self.listed.contains(&feed) {
            if self.listed.len() < Self::LISTED {
                self.listed.push(feed);
            } else {
                self.more = true;
            }
        }
    }
}

/// Checked program and physical-to-canonical mapping.
#[derive(Debug, Clone)]
pub struct Posted {
    /// Deterministic NC text.
    pub text: String,
    /// Controller-managed motion and conversion notices.
    pub warnings: Vec<String>,
    /// Joint velocity warnings for the emitted feed in [FeedLimit::Warn] mode.
    pub joint_velocity_warnings: Vec<JointVelocityWarning>,
    /// Readback evidence.
    pub checks: Checks,
    /// Physical ranges indexed by lowered item.
    pub item_lines: Vec<Option<Lines>>,
    /// Physical ranges indexed by flattened lowered move index.
    pub move_lines: Vec<MoveLines>,
    /// Physical tool-change lines.
    pub tool_changes: Vec<ToolChange>,
    /// One entry per decoded non-dwell segment of the planned motion.
    pub decoded_moves: Vec<DecodedMove>,
    /// Retracted turns before a tool's first move. These positioning commands decode to motion only
    /// when the rotaries need to turn. They have no lowered move index.
    pub rotary_position_lines: Vec<usize>,
    /// Distinct spindle speeds during decoded feed motion, indexed by operation.
    pub spindle_speeds_rpm: Vec<Vec<f64>>,
    /// Programmed feeds of decoded cutting moves, indexed by operation.
    pub cut_feeds: Vec<CutFeeds>,
    /// Programmed XYZ heights indexed by operation.
    pub operation_heights: Vec<OperationHeights>,
    /// Interpretation of the NC text used for the mandatory post checks.
    pub readback: TracedProgram,
    /// Path control used by each canonical operation.
    pub path_control: Vec<OperationPathControl>,
    /// Jerk-limited program estimate with the read-back path tolerances.
    pub cycle_time_jerk_s: Option<f64>,
    /// Independent decoder inputs used by this post.
    pub machine_config: MachineConfig,
    /// Gauge lengths by controller tool number, for simulator replay.
    pub gauge_lengths: BTreeMap<u32, f64>,
    /// Tool-table D register numbers selected for contour wear, in ascending order.
    pub wear_registers: Vec<u32>,
}

/// Machine-readable failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Invalid post inputs or unsupported motion semantics.
    Input,
    /// Machine profile exceeds dialect capabilities.
    UnsupportedMachine,
    /// The selected dialect has no output for a coolant event.
    UnsupportedCoolant,
    /// Profile uses wrapped rotary addressing.
    WrappedRotary,
    /// Contour wear cannot be represented on this motion or controller.
    WearCompensation,
    /// Emitted G-code differs from the lowered intent.
    Readback,
    /// Readback encountered a physical joint outside travel.
    TravelExceeded,
    /// The permitted feed cannot be represented or safely applied.
    FeedLimit,
}

/// Posting or verification failure with canonical and physical provenance.
#[derive(Debug, Clone, Serialize)]
pub struct Error {
    /// Failure category.
    pub kind: ErrorKind,
    /// Canonical operation ID, when motion is available.
    pub operation: Option<String>,
    /// The zero-based lowered item index.
    pub item: Option<usize>,
    /// Canonical span and position within that span.
    pub source: Option<Source>,
    /// Part-frame tip at the failure witness, in mm.
    pub location: Option<Point3>,
    /// One-based physical line, when an NC block exists.
    pub line: Option<usize>,
    /// Diagnostic detail.
    pub message: Box<str>,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(op) = &self.operation {
            write!(f, "operation {op}")?;
            if let Some(item) = self.item {
                write!(f, ", lowered item {item}")?;
            }
            if let Some(source) = self.source {
                write!(f, ", span {}, item {}", source.span, source.index)?;
            }
            f.write_str(": ")?;
        }
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        f.write_str(&self.message)?;
        if let Some(point) = self.location {
            write!(f, " at [{:.6}, {:.6}, {:.6}] mm", point.x, point.y, point.z)?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

/// Serialize lowered motion and require successful independent G-code readback.
pub fn post(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
) -> Result<Posted, Error> {
    post_with_blocks(request, dialect, options, None)
}

/// Post with optional formatter traces and independently verify the complete NC program.
pub fn post_with_blocks(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    store: Option<&dyn BlockStore>,
) -> Result<Posted, Error> {
    stretch::post(request, dialect, options, store, None)
}

/// [post_with_blocks], one operation at a time, taking each operation's
/// posted stretch from `stretches` when it holds one for the same inputs
/// and entry state. The result is the same with or without the stores.
pub fn post_with_stretches(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    blocks: Option<&dyn BlockStore>,
    stretches: Option<&dyn StretchStore>,
) -> Result<Posted, Error> {
    stretch::post(request, dialect, options, blocks, stretches)
}

/// The corner tolerance, in mm, in force where each flattened move ends:
/// zero for G61 and infinite for a bare G64.
///
/// With no path mode written, the machine profile's controller blend applies
/// to every block. Otherwise follows the emitter without emitting: a run
/// blends only XYZ cut lines of
/// one operation and tool that continue into another such line, within the
/// operation's certified cap. Links, retracts and each run's last cut end
/// in exact path, as do native splines and wear-compensated moves.
pub fn controller_blend_mm(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
) -> Vec<f64> {
    if !matches!(options.path_mode, Some(PathMode::Exact | PathMode::Blend)) {
        // No path control is written: every block ends in the controller's
        // own mode, infinite for a bare G64.
        let controller = request
            .machine
            .machine()
            .controller_blend_mm()
            .unwrap_or(f64::INFINITY);
        return vec![controller; request.lowered.moves().count()];
    }
    let budget = request
        .lowering_options
        .map_or_else(ToleranceBudget::finishing, |o| o.tolerance);
    let blend_mm = if options.path_mode == Some(PathMode::Blend)
        && dialect.id() == "linuxcnc-tcp"
        && request.machine.rotaries().is_empty()
    {
        blend_tolerance_mm(budget, options.blend_tolerance_mm.unwrap_or(0.01))
    } else {
        0.0
    };
    let native: std::collections::BTreeSet<_> =
        if options.native_splines && dialect.supports_xy_cubic_splines() {
            request
                .lowered
                .splines
                .iter()
                .map(|s| (s.op, s.source.span, s.source.index))
                .collect()
        } else {
            Default::default()
        };
    let line = |motion: &TcpMove| {
        blend_candidate(motion)
            && !native.contains(&(motion.op, motion.source.span, motion.source.index))
            && motion.from != motion.to
    };
    let mut blends = Vec::new();
    let mut tool = None;
    let items = &request.lowered.items;
    for (i, item) in items.iter().enumerate() {
        match item {
            LoweredItem::Move(motion) => {
                // The first move after a tool change runs in exact path.
                let changed = tool.replace(motion.tool) != Some(motion.tool);
                let op = &request.lowered.ops[motion.op].0;
                let allowance = options
                    .operation_blend_caps_mm
                    .get(op)
                    .copied()
                    .unwrap_or(blend_mm)
                    .min(blend_mm);
                let continues = matches!(items.get(i + 1), Some(LoweredItem::Move(next))
                    if next.op == motion.op
                        && next.tool == motion.tool
                        && next.from == motion.to
                        && line(next));
                blends.push(
                    if allowance > 0.0
                        && !changed
                        && !options.exact_operations.contains(op)
                        && line(motion)
                        && continues
                    {
                        allowance
                    } else {
                        0.0
                    },
                );
            }
            LoweredItem::Cycle(cycle) => {
                tool = cycle.expanded.last().map(|motion| motion.tool).or(tool);
                blends.extend(cycle.expanded.iter().map(|_| 0.0));
            }
            LoweredItem::Reposition(reposition) => {
                tool = reposition
                    .expanded
                    .last()
                    .map(|motion| motion.tool)
                    .or(tool);
                blends.extend(reposition.expanded.iter().map(|_| 0.0));
            }
            LoweredItem::Event(_) => {}
        }
    }
    blends
}

/// Check an edited program against the original lowered intent and line layout.
///
/// Retain the original number of physical lines when testing or editing blocks.
/// Posting always checks the unedited text through the same verification path.
pub fn verify_text(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    text: &str,
) -> Result<Checks, Error> {
    let moves = emit::program_moves(request.lowered);
    let whole = emit::Stretch {
        items: (0, request.lowered.items.len()),
        first: true,
        last: true,
    };
    let (mut plan, _) = emit::emit(request, dialect, options, None, &moves, whole, None)?;
    let _ = feed_limit::apply(request, &mut plan, options.feed_limit, None, true)?;
    readback::verify(request, &plan, text, whole, &Default::default()).map(|(readback, _)| {
        let mut checks = readback.checks;
        checks.axis_departure = readback::join_axis_departures([readback.axis]);
        checks
    })
}

fn xyz(j: Joints) -> Point {
    [j[0], j[1], j[2]]
}

fn abc(j: Joints) -> Point {
    [j[3], j[4], j[5]]
}

fn joints([x, y, z]: Point, [a, b, c]: Point) -> Joints {
    [x, y, z, a, b, c]
}

#[derive(Clone, Copy)]
struct Frame(Transform);

impl Frame {
    fn work_vector(self, p: Point) -> Point {
        std::array::from_fn(|i| {
            chipwise_kinematics::dot([self.0[i * 4], self.0[i * 4 + 1], self.0[i * 4 + 2]], p)
        })
    }

    fn work_point(self, p: Point) -> Point {
        chipwise_kinematics::add(self.work_vector(p), [self.0[3], self.0[7], self.0[11]])
    }

    fn part_vector(self, p: Point) -> Point {
        std::array::from_fn(|i| {
            chipwise_kinematics::dot([self.0[i], self.0[i + 4], self.0[i + 8]], p)
        })
    }

    fn part_point(self, p: Point) -> Point {
        self.part_vector(chipwise_kinematics::sub(
            p,
            [self.0[3], self.0[7], self.0[11]],
        ))
    }
}
