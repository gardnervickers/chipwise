//! Lower canonical part-frame motion to explicit TCP commands.
#![warn(missing_docs)]

use chipwise_contact::{
    ContactBackend,
    clearance::{BodyAssembly, SceneObstacle},
};

use crate::{
    MachineBodyChecker, MachineCollision, MachineGeometry, machine_clearance::stock_obstacle,
};

use std::{
    collections::BTreeMap,
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

pub use chipwise_geom as geometry;
pub use chipwise_toolpath as toolpath;
pub use chipwise_toolpath::{Feed, MachineEvent, MoveKind};

use chipwise_geom::{
    Aabb3, Curve3, Point3, Unit3, Vec3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{
    Clearance, CubicSpline, HoleCycle, HoleTarget, Move, MoveTag, OpId, Pose, PoseSample,
    RepositionReason, Span, ToolId, Toolpath, ValidateOptions,
};
use serde::{Deserialize, Serialize};

use crate::{Admissible, Error, Joints, Kinematics, MachineModel, Setup, straight::LinearWords};

#[path = "lower_continuations.rs"]
mod continuations;
#[path = "lower_finding.rs"]
mod finding;
#[path = "lower_links.rs"]
mod links;
#[path = "lower_motion.rs"]
mod motion;
pub use motion::arc_chords;
#[path = "lower_operation.rs"]
mod operation;
pub use operation::{Carried, OperationLowering, OperationSpan, OperationStore};

#[path = "lower_select.rs"]
mod select;
#[path = "lower_timing.rs"]
pub mod timing;
use select::{Arrival, Node, State};

/// Options for one lowering job. Per-operation rewind policy overrides the default.
#[derive(Debug, Clone)]
pub struct LowerOptions {
    /// Planning tolerance and stage shares in millimetres.
    pub tolerance: ToleranceBudget,
    /// Cutter contact radius or axis lever in mm.
    pub axis_lever: f64,
    /// Optional per-tool lever in mm, by canonical tool ID.
    pub tool_axis_levers: BTreeMap<String, f64>,
    /// Radius in radians of the cone in which to hold the swivel joint.
    pub pole_cone_rad: f64,
    /// Allow retract and unwind when no physically continuous winding fits.
    pub allow_rewind: bool,
    /// Per-operation overrides keyed by canonical operation ID.
    pub rewind_by_op: BTreeMap<String, bool>,
    /// Optional physical rotary assignments for fixed-index operation paths.
    /// A leading reposition may start at the preceding operation's index.
    pub indexed_rotaries: BTreeMap<String, Joints>,
    /// Send pinned rotaries to their windings exactly as given. Otherwise
    /// a continuous rotary that does not prefer to unwind first tries the
    /// nearest equivalent and can use another turn for a checked continuation.
    pub exact_index_windings: bool,
    /// Initial withdrawal in mm for generated reposition clearance.
    pub rewind_distance_mm: f64,
    /// Minimum work-coordinate Z for XYZ entry at startup and M6, and for
    /// the final withdrawal before program end.
    /// The caller bounds the entire setup below this plane. The controller
    /// must allow a vertical move from its M6 arrival position to the plane.
    pub xyz_entry_clearance_z: Option<f64>,
    /// Machine-aligned work Z above the stock and fixtures at every table
    /// angle. For table-only rotary machines with an unknown M6 position.
    pub table_clearance_z: Option<f64>,
    /// Bounds of the setup's stock and obstacles, which a posted rapid
    /// clears along its tool axis. `None` when the setup was not bounded.
    pub setup_envelope: Option<SetupEnvelope>,
    /// Operations whose posted rapids across the tool axis require a linker
    /// certificate below their clearance, keyed by canonical operation ID,
    /// each with the level it asked for, if any. See [Self::rapid_floors].
    /// Used by post readback.
    pub rapid_clearance_by_op: BTreeMap<String, Option<Floor>>,
    /// Radius in mm covering every clearance-checked material point about the
    /// tip, including the holder. Zero describes a point tool.
    pub clearance_radius_mm: f64,
}

/// A part-frame plane a tool tip stays on or above: the points `p` with
/// `normal · p >= height`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floor {
    /// Unit normal, toward the clear side.
    pub normal: Unit3,
    /// Least height along the normal from the part origin, in mm.
    pub height: f64,
}

impl Floor {
    /// How far `tip` is below the plane, in mm. Negative above it.
    pub fn deficit(&self, tip: Point3) -> f64 {
        self.height - self.normal.get().dot(tip)
    }
}

/// Part-frame bounds of a setup's stock and obstacles. They are fixed to
/// the part, so they bound the setup at every table angle.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupEnvelope {
    /// Box around the stock.
    pub stock: Aabb3,
    /// A round bar that also encloses the stock: the ends of its axis and
    /// its radius in mm.
    pub bar: Option<(Point3, Point3, f64)>,
    /// Hull of each obstacle, with the distance in mm to keep from it.
    pub obstacles: Vec<(Hull, f64)>,
}

/// Points whose convex hull holds a body, so that along every direction
/// the body reaches no higher than they do. Where the body's own points
/// are known they do not depend on how the part frame is turned, as the
/// corners of a part-frame box around it do.
#[derive(Debug, Clone)]
pub struct Hull {
    points: std::sync::Arc<[Point3]>,
    last: std::sync::Arc<std::sync::Mutex<Option<(Unit3, f64)>>>,
}

impl PartialEq for Hull {
    fn eq(&self, other: &Self) -> bool {
        self.points == other.points
    }
}

impl Hull {
    /// The hull of `points`, or `None` when there are none.
    pub fn new(points: Vec<Point3>) -> Option<Self> {
        (!points.is_empty()).then(|| Self {
            points: points.into(),
            last: Default::default(),
        })
    }

    /// All generating points, including interior vertices.
    pub fn points(&self) -> &[Point3] {
        &self.points
    }

    /// Greatest height from the part origin. Consecutive locked-axis rapid
    /// checks share a direction. A nearby axis can have a different extreme.
    pub fn support(&self, axis: Unit3) -> f64 {
        let mut last = self.last.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((_, height)) = last.filter(|(previous, _)| *previous == axis) {
            return height;
        }
        let height = self
            .points
            .iter()
            .map(|point| axis.get().dot(*point))
            .fold(f64::NEG_INFINITY, f64::max);
        *last = Some((axis, height));
        height
    }
}

impl From<Aabb3> for Hull {
    /// The box's eight corners.
    fn from(bounds: Aabb3) -> Self {
        Self {
            last: Default::default(),
            points: (0..8)
                .map(|corner| {
                    Point3::from_array(std::array::from_fn(|i| {
                        if corner & (1 << i) == 0 {
                            bounds.min[i]
                        } else {
                            bounds.max[i]
                        }
                    }))
                })
                .collect(),
        }
    }
}

impl SetupEnvelope {
    /// The greatest height of the setup along `axis` from the part origin,
    /// in mm, with each obstacle's distance.
    pub fn top(&self, axis: Unit3) -> f64 {
        let direction = axis.get();
        let boxed = direction.dot(Vec3::select(
            direction.cmplt(Vec3::ZERO),
            self.stock.min,
            self.stock.max,
        ));
        let stock = self
            .bar
            .and_then(|(start, end, radius)| {
                let along = Unit3::new(end - start)?.get();
                let axis = axis.get();
                Some(axis.dot(start).max(axis.dot(end)) + radius * axis.cross(along).length())
            })
            .map_or(boxed, |bar| bar.min(boxed));
        self.obstacles.iter().fold(stock, |top, (hull, margin)| {
            top.max(hull.support(axis) + margin)
        })
    }
}

impl LowerOptions {
    /// The planes under `operation`'s posted rapids while its tool lies
    /// along the part-frame `axis` with the rotaries still: the setup's top
    /// along that axis plus the withdrawal distance, and the level the
    /// operation asked for. A rapid that crosses the axis with its tip below
    /// either needs the linker's certificate. None for an operation whose
    /// rapids are not held to a clearance.
    ///
    /// With the rotaries still the tool moves over the part as on a
    /// fixed-axis machine, whatever turned the part or the tool there, and
    /// these planes are the fixed-axis clearance in that pose: on a
    /// fixed-axis machine they are the work Z of [Self::xyz_rapid_floor].
    pub fn rapid_floors(&self, operation: &str, axis: Unit3) -> impl Iterator<Item = Floor> {
        let held = self.rapid_clearance_by_op.get(operation);
        let setup = held
            .and(self.setup_envelope.as_ref())
            .map(|envelope| Floor {
                normal: axis,
                height: envelope.top(axis) + self.rewind_distance_mm,
            });
        setup.into_iter().chain(held.copied().flatten())
    }

    /// Work Z of [Self::rapid_floors] in a fixed-axis setup, whose tool lies
    /// along the work frame's Z. A plane across another direction has no
    /// such height, and is cleared at none.
    pub fn xyz_rapid_floor(&self, setup: &Setup, operation: &str) -> Option<f64> {
        let [x, y, z, offset] = setup.work_from_part[8..12].try_into().ok()?;
        let axis = Unit3::new(Vec3::new(x, y, z))?;
        self.rapid_floors(operation, axis)
            .map(|floor| {
                if floor.normal.get().dot(axis.get()) >= 1.0 - 1e-12 {
                    floor.height + offset
                } else {
                    f64::INFINITY
                }
            })
            .reduce(f64::max)
    }
}

impl Default for LowerOptions {
    fn default() -> Self {
        Self {
            tolerance: ToleranceBudget::finishing(),
            axis_lever: 1.0,
            tool_axis_levers: BTreeMap::new(),
            pole_cone_rad: 1.0_f64.to_radians(),
            allow_rewind: true,
            rewind_by_op: BTreeMap::new(),
            indexed_rotaries: BTreeMap::new(),
            exact_index_windings: false,
            rewind_distance_mm: 10.0,
            xyz_entry_clearance_z: None,
            table_clearance_z: None,
            setup_envelope: None,
            rapid_clearance_by_op: BTreeMap::new(),
            clearance_radius_mm: 0.0,
        }
    }
}

/// Progress reported per operation and lowering stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LowerStage {
    /// Canonical input validation.
    Validate,
    /// Admissibility and winding graph selection.
    Select,
    /// Refinement, timing and item emission.
    Emit,
}

/// Optional cancellation and progress callbacks for a long lowering job.
#[derive(Default)]
pub struct LowerControl<'a> {
    /// Set this flag to abort and discard the partial result.
    pub cancel: Option<&'a AtomicBool>,
    /// Called with the operation index, phase and phase fraction in `[0, 1]`.
    pub progress: Option<&'a dyn Fn(usize, LowerStage, f64)>,
}

impl LowerControl<'_> {
    fn check(&self) -> Result<(), LoweringError> {
        if self.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(LoweringError::Canceled);
        }
        Ok(())
    }

    fn report(&self, op: usize, stage: LowerStage, fraction: f64) -> Result<(), LoweringError> {
        self.check()?;
        if let Some(report) = self.progress {
            report(op, stage, fraction);
        }
        self.check()
    }
}

/// Part-frame clearance for the assembly during repositioning. Workpieces,
/// stock and table-mounted fixtures are stationary in this reference frame.
pub trait PoseClearance: Send + Sync {
    /// Conservative signed margin in mm at a part-frame pose.
    fn pose_margin(&self, tip: Point3, axis: Unit3) -> f64;
    /// Optionally certify a straight translation at a constant axis, including
    /// both endpoints. A false result leaves the motion to the usual checks.
    fn translation_is_clear(&self, _from: Point3, _to: Point3, _axis: Unit3) -> bool {
        false
    }
    /// Optionally certify a turn of the tool about the line through
    /// `center` along `direction`, starting at the pose `tip`, `axis`: a
    /// rigid rotation about that line, during which no material point of
    /// the assembly leaves the rotated pose by more than `travel` mm. A
    /// false result leaves the turn to the usual checks.
    fn rotation_is_clear(
        &self,
        _center: Point3,
        _direction: Unit3,
        _tip: Point3,
        _axis: Unit3,
        _travel: f64,
    ) -> bool {
        false
    }
    /// Certify each adjacent pair using its supplied material travel bound
    /// in mm. Return the index of the first unproved interval.
    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize>;
    /// Supply the active assembly and carried obstacles for moving machine geometry.
    fn machine_geometry(&self, _tool: &str) -> Option<MachineGeometry<'_>> {
        None
    }
    /// Substitute an operation's incoming stock and active tool assembly.
    fn for_operation(&self, _operation: &str) -> Option<&dyn PoseClearance> {
        None
    }
}

/// Source location in an operation's canonical part-frame motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    /// Operation table index.
    pub op: usize,
    /// Canonical operation identifier.
    pub op_id: OpId,
    /// Zero-based span.
    pub span: u32,
    /// Zero-based move, sample or hole.
    pub index: u32,
    /// Part-frame tip in millimetres.
    pub tip: Point3,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "operation {:?}, span {}, sample {} at [{}, {}, {}] mm",
            self.op_id.0, self.span, self.index, self.tip.x, self.tip.y, self.tip.z
        )
    }
}

/// A localized lowering failure.
#[derive(Debug)]
pub enum LoweringError {
    /// The caller canceled lowering.
    Canceled,
    /// Mounting or machine kinematics is invalid.
    Kinematics(Error),
    /// An option or setup reference is invalid.
    InvalidOptions(&'static str),
    /// The canonical validation contract failed.
    InvalidToolpath {
        /// Operation table index.
        op: usize,
        /// First canonical validation error.
        error: Box<chipwise_toolpath::ValidationError>,
    },
    /// The orientation has no inverse inside the rotary travel.
    UnreachableOrientation {
        /// Source location.
        at: Location,
    },
    /// A continuous assignment exhausted its physical rotary windings.
    WindingExhausted {
        /// First unreachable transition.
        at: Location,
    },
    /// Holding the swivel inside the pole cone would exceed tolerance.
    Singular {
        /// Source location.
        at: Location,
    },
    /// The intended interpolation cannot be reproduced in the allocated share.
    OrientationTolerance {
        /// Source location.
        at: Location,
    },
    /// Analytic curve tessellation exceeded its allowance or work limit.
    Tessellation {
        /// Source location.
        at: Location,
    },
    /// The requested or raised reposition could not be certified.
    RepositionBlocked {
        /// Source location.
        at: Location,
    },
    /// Machine body motion failed its clearance check.
    MachineCollision {
        /// Source location and part-frame tip at the witness.
        at: Location,
        /// Body names and witness.
        collision: MachineCollision,
        /// Whether this was the last attempted clearance reposition.
        reposition: bool,
    },
    /// The active assembly could not be prepared for machine clearance.
    MachineGeometry(String),
    /// A fixed-index operation changed orientation without a canonical boundary.
    MissingIndexReposition {
        /// Start of the operation that requires the boundary.
        at: Location,
    },
    /// A carriage sample is outside physical travel.
    TravelExceeded {
        /// Source location and actual part-frame witness.
        at: Location,
        /// Address of the offending joint.
        joint: &'static str,
        /// Physical position in mm (linear) or degrees (rotary).
        position: f64,
    },
    /// A move could not be timed using the supplied machine/feed information.
    Timing {
        /// Source location.
        at: Location,
        /// Reason for the timing failure.
        message: &'static str,
    },
    /// Lookahead stopped without a checked trajectory. Preserve the first
    /// physical failure, including its source and any collision witness.
    ContinuationLimit {
        /// What blocked the preferred trajectory.
        witness: Box<LoweringError>,
    },
    /// The requested motion exceeds a bounded internal work limit.
    WorkLimit {
        /// Source location.
        at: Location,
    },
}

impl fmt::Display for LoweringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => f.write_str("Lowering was canceled"),
            Self::Kinematics(error) => error.fmt(f),
            Self::InvalidOptions(msg) => f.write_str(msg),
            Self::InvalidToolpath { op, error } => write!(f, "Invalid toolpath {op} ({error})"),
            Self::UnreachableOrientation { at } => write!(f, "Unreachable tool direction at {at}"),
            Self::WindingExhausted { at } => {
                write!(f, "Continuous rotary travel exhausted at {at}")
            }
            Self::Singular { at } => write!(f, "Cannot hold the swivel within tolerance at {at}"),
            Self::OrientationTolerance { at } => {
                write!(f, "Cannot meet orientation tolerance at {at}")
            }
            Self::Tessellation { at } => {
                write!(f, "Cannot tessellate curve within tolerance at {at}")
            }
            Self::RepositionBlocked { at } => write!(f, "Reposition is blocked at {at}"),
            Self::MachineCollision {
                at,
                collision,
                reposition,
            } => {
                if *reposition {
                    write!(f, "Reposition is blocked at {at}. {collision}")
                } else {
                    write!(f, "{collision} at {at}")
                }
            }
            Self::MachineGeometry(error) => {
                write!(f, "Cannot prepare machine clearance geometry: {error}")
            }
            Self::MissingIndexReposition { at } => write!(f, "Missing index reposition at {at}"),
            Self::TravelExceeded {
                at,
                joint,
                position,
            } => write!(f, "Joint {joint} exceeds travel at {position} ({at})"),
            Self::Timing { at, message } => write!(f, "{message} at {at}"),
            Self::ContinuationLimit { witness } => write!(
                f,
                "Rotary search limit reached. First route failed. {witness}"
            ),
            Self::WorkLimit { at } => write!(f, "Lowering work limit exceeded at {at}"),
        }
    }
}

impl std::error::Error for LoweringError {}

/// Original canonical move or arriving pose sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Zero-based span in the operation.
    pub span: u32,
    /// Zero-based move, sample or hole in that span.
    pub index: u32,
}

/// TCP controller motion primitive.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TcpMotion {
    /// Straight coordinated rapid.
    Rapid,
    /// Straight fed move.
    Linear,
    /// Right-handed circular or helical move with linear rise along the normal.
    Arc {
        /// Center in the TCP program frame and starting plane.
        center: [f64; 3],
        /// Unit normal in the TCP program frame.
        normal: [f64; 3],
        /// Positive right-handed angular sweep in radians.
        sweep: f64,
    },
}

/// Additional facts recorded during lowering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveFlags {
    /// At least one joint rate extended the programmed duration.
    pub rate_limited: bool,
    /// Pole handling held a rotary at its incoming physical angle.
    pub singular_hold: bool,
    /// Part of an explicit rewind.
    pub rewind: bool,
    /// The canonical move was divided into several controller moves.
    pub subdivided: bool,
    /// The final XYZ lift added for setup shutdown, beyond the toolpath's retract.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub setup_withdrawal: bool,
}

/// One coordinated TCP command with canonical provenance and calculated timing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TcpMove {
    /// Controller interpolation.
    pub motion: TcpMotion,
    /// Original canonical motion intent.
    pub semantic: MoveKind,
    /// Start. XYZ is part-frame tip mm; installed rotary values are physical degrees.
    pub from: Joints,
    /// End in the same coordinates as [Self::from].
    pub to: Joints,
    /// Unmodified canonical tip feed.
    pub feed: Feed,
    /// Active spindle speed for per-revolution feed.
    pub spindle_rpm: Option<f64>,
    /// Start time on the achievable program timeline, including preceding dwells.
    pub start_s: f64,
    /// Velocity-only duration in seconds, used to audit and encode feed limits.
    pub duration_s: f64,
    /// Exact-stop duration in seconds, when the block has shared timing evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub achievable_duration_s: Option<f64>,
    /// Index into [Lowered::tools].
    pub tool: usize,
    /// Index into [Lowered::ops].
    pub op: usize,
    /// Canonical arrival. A straight command can also carry earlier moves.
    pub source: Source,
    /// End fractions of preceding moves joined to this straight command,
    /// in source order. Only a joined command allocates storage.
    #[serde(default, skip_serializing_if = "<[f64]>::is_empty")]
    pub stations: Box<[f64]>,
    /// Canonical provenance and compensation metadata, when supplied.
    pub tag: Option<MoveTag>,
    /// Lowering decision flags.
    pub flags: MoveFlags,
}

impl TcpMove {
    /// Commanded tip speed relative to the part, in mm/min. A rapid has
    /// no cutting feed and a per-revolution command needs spindle speed.
    pub fn tip_feed_mm_min(&self) -> Option<f64> {
        match self.feed {
            Feed::PerMinute(feed) => Some(feed),
            Feed::PerRevolution(feed) => Some(feed * self.spindle_rpm?),
            Feed::Rapid => None,
        }
    }

    /// Exact-stop duration in seconds, with a velocity-only fallback for older data.
    pub fn achievable_duration_s(&self) -> f64 {
        self.achievable_duration_s.unwrap_or(self.duration_s)
    }

    /// Every canonical move this command runs, in order: the moves joined
    /// ahead of its source in a straight run, then the source.
    pub fn sources(&self) -> impl Iterator<Item = Source> {
        let Source { span, index } = self.source;
        (index.saturating_sub(self.stations.len() as u32)..=index)
            .map(move |index| Source { span, index })
    }

    /// The source at a fraction of this command. At a shared station the
    /// move arriving there owns the witness.
    pub fn source_at(&self, fraction: f64) -> Source {
        let earlier = self.stations.partition_point(|&end| end < fraction);
        Source {
            span: self.source.span,
            index: self
                .source
                .index
                .saturating_sub((self.stations.len() - earlier) as u32),
        }
    }

    /// Canonical sources and their intervals on this command, in order.
    /// A subdivided source covers the whole of each command carrying it.
    pub fn source_intervals(&self) -> impl Iterator<Item = (Source, [f64; 2])> + '_ {
        let ends = self.stations.iter().copied().chain([1.0]);
        self.sources().zip(ends).scan(0.0, |start, (source, end)| {
            let interval = [*start, end];
            *start = end;
            Some((source, interval))
        })
    }
}

/// Fixed-rotary cycle with the original canned intent and expanded sim moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoweredCycle {
    /// Fixed angles in XYZABC slots. XYZ is zero.
    pub rotaries: Joints,
    /// Tool axis in the TCP program frame.
    pub axis: Unit3,
    /// Canonical cycle parameters.
    pub cycle: HoleCycle,
    /// Hole targets in TCP program coordinates.
    pub holes: Vec<HoleTarget>,
    /// Cycle source span, with index zero.
    pub source: Source,
    /// Expanded travel, cutting and withdrawal moves in order.
    pub expanded: Vec<TcpMove>,
}

/// A cleared TCP retract, parked rotation, transfer and approach.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoweredReposition {
    /// Original reason or lowering-generated rewind.
    pub reason: RepositionReason,
    /// Clearance surface used for the axial rays, including raising.
    pub via: Clearance,
    /// Expanded motions in execution order.
    pub expanded: Vec<TcpMove>,
}

/// Analytic intent for a contiguous run of checked fallback moves with a
/// shared operation and source. The fallback remains the normal motion stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoweredSpline {
    /// Index in the lowered operation table.
    pub op: usize,
    /// Canonical source. The item index of a spline is zero.
    pub source: Source,
    /// Exact spline in TCP program coordinates, like the move endpoints.
    pub curve: CubicSpline,
    /// Allocated maximum distance from spline to fallback chords in mm.
    pub chord_tolerance_mm: f64,
    /// The exact curve joins the incoming tip and its full control hull fits
    /// the known carriage limits with post rounding reserve at fixed orientation.
    /// If machine bodies are configured, the exact curve also passed clearance.
    #[serde(default)]
    pub native_travel_checked: bool,
}

/// One ordered entry in the lowered program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LoweredItem {
    /// Individual TCP move.
    Move(TcpMove),
    /// Source canned-cycle intent.
    Cycle(LoweredCycle),
    /// Expanded reposition with its reason.
    Reposition(LoweredReposition),
    /// Canonical machine event in execution order.
    Event(MachineEvent),
}

/// Tool reference and the setup's optional gauge length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoweredTool {
    /// Canonical tool identifier.
    pub id: ToolId,
    /// Distance from gauge point to tip in mm.
    pub gauge_length: Option<f64>,
}

/// A non-fatal lowering diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoweringFinding {
    /// A work offset or tool gauge length was absent, so absolute travel was skipped.
    LinearTravelSkipped {
        /// Operation table index.
        op: usize,
    },
}

/// Scope of cross-operation lookahead. Successful lowering is a checked
/// witness, never a claim of global optimality.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ContinuationReport {
    /// Additional operation extensions including failed and cached ones.
    pub extra_operations: usize,
    /// At least one extension was omitted or unresolved by a work limit.
    pub limited: bool,
    /// At least one operation uses a different terminal state than its
    /// preferred local solution. Its motion depends on the suffix.
    pub changed: bool,
}

/// Complete ordered TCP program and its verification data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lowered {
    /// Motion and events in execution order.
    pub items: Vec<LoweredItem>,
    /// Analytic intent for spline runs. Consumers may always use the checked chords.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splines: Vec<LoweredSpline>,
    /// Tools in first-use order.
    pub tools: Vec<LoweredTool>,
    /// Operations in input order.
    pub ops: Vec<OpId>,
    /// Sum of all achievable motion and programmed dwell durations in seconds.
    pub total_time_s: f64,
    /// Maximum certified angular deviation, in radians.
    pub max_orientation_deviation_rad: f64,
    /// Maximum per-tool lever times angular deviation, in mm.
    pub max_orientation_deviation_mm: f64,
    /// Maximum curve-to-chord bound for emitted tessellation in mm.
    pub max_tessellation_deviation_mm: f64,
    /// Maximum absolute commanded angle in degrees by installed rotary address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub max_winding_deg: BTreeMap<String, f64>,
    /// Non-fatal diagnostics in execution order.
    pub findings: Vec<LoweringFinding>,
    /// Each operation's items and the state it was lowered from, in order,
    /// when it was lowered one operation at a time.
    #[serde(skip)]
    pub spans: Vec<OperationSpan>,
    /// Search evidence for this invocation, separate from emitted motion.
    #[serde(skip)]
    pub continuation: ContinuationReport,
}

impl Lowered {
    /// Iterate over individual and expanded moves in execution order.
    pub fn moves(&self) -> impl Iterator<Item = &TcpMove> {
        self.items.iter().flat_map(|item| match item {
            LoweredItem::Move(motion) => std::slice::from_ref(motion),
            LoweredItem::Cycle(cycle) => &cycle.expanded,
            LoweredItem::Reposition(reposition) => &reposition.expanded,
            LoweredItem::Event(_) => &[],
        })
    }
}

/// Lower canonical toolpaths to TCP commands using a machine and mounting.
pub fn lower(
    toolpaths: &[Toolpath],
    machine: &MachineModel,
    setup: &Setup,
    options: &LowerOptions,
    clearance: Option<&dyn PoseClearance>,
) -> Result<Lowered, LoweringError> {
    lower_with_control(
        toolpaths,
        machine,
        setup,
        options,
        clearance,
        &LowerControl::default(),
    )
}

/// Lower toolpaths with cancellation polling and per-stage progress reporting.
pub fn lower_with_control(
    toolpaths: &[Toolpath],
    machine: &MachineModel,
    setup: &Setup,
    options: &LowerOptions,
    clearance: Option<&dyn PoseClearance>,
    control: &LowerControl<'_>,
) -> Result<Lowered, LoweringError> {
    lower_reusing(toolpaths, machine, setup, options, clearance, control, None)
}

/// Lower each operation from the state the one before it left. An
/// operation found in `store` for the same entry state is not lowered
/// again; the result is the same with or without a store.
pub fn lower_reusing(
    toolpaths: &[Toolpath],
    machine: &MachineModel,
    setup: &Setup,
    options: &LowerOptions,
    clearance: Option<&dyn PoseClearance>,
    control: &LowerControl<'_>,
    store: Option<&dyn OperationStore>,
) -> Result<Lowered, LoweringError> {
    control.check()?;
    let nonnegative = |v: f64| v.is_finite() && v >= 0.0;
    if options.table_clearance_z.is_some_and(|z| {
        !z.is_finite()
            || machine.rotaries().is_empty()
            || machine
                .rotaries()
                .iter()
                .any(|axis| axis.side != chipwise_tools::RotarySide::Table)
            || setup.start_joints.is_some()
            || clearance.is_none()
    }) {
        return Err(LoweringError::InvalidOptions(
            "Table clearance requires a rotary table with clearance checking and an unspecified initial position",
        ));
    }
    if options.xyz_entry_clearance_z.is_some_and(|z| {
        !z.is_finite()
            || !machine.rotaries().is_empty()
            || setup.start_joints.is_some()
            || clearance.is_none()
    }) {
        return Err(LoweringError::InvalidOptions(
            "XYZ entry clearance requires a fixed-axis setup with clearance checking and an unspecified initial position",
        ));
    }
    if !nonnegative(options.axis_lever)
        || !options.tool_axis_levers.values().copied().all(nonnegative)
        || !nonnegative(options.pole_cone_rad)
        || options.pole_cone_rad >= std::f64::consts::FRAC_PI_2
        || !options.rewind_distance_mm.is_finite()
        || options.rewind_distance_mm <= 0.0
        || !nonnegative(options.clearance_radius_mm)
        || !setup.gauge_lengths.values().copied().all(nonnegative)
        || !setup.work_offset.into_iter().flatten().all(f64::is_finite)
        || !setup.start_joints.into_iter().flatten().all(f64::is_finite)
    {
        return Err(LoweringError::InvalidOptions(
            "Invalid lowering options or setup reference",
        ));
    }
    for rotary in machine.rotaries() {
        if setup
            .start_joints
            .is_some_and(|j| !rotary.travel.contains(j[rotary.name.index()]))
        {
            return Err(LoweringError::InvalidOptions(
                "The setup starts outside rotary travel",
            ));
        }
    }
    let kin = machine
        .kinematics(setup)
        .map_err(LoweringError::Kinematics)?;
    let timing_frame =
        crate::math::Frame::new(setup.work_from_part).map_err(LoweringError::Kinematics)?;
    let timing_kin = machine
        .kinematics(&Setup {
            work_from_part: crate::IDENTITY,
            ..setup.clone()
        })
        .map_err(LoweringError::Kinematics)?;
    let principal = machine
        .principal_kinematics(setup)
        .map_err(LoweringError::Kinematics)?;
    let admissible = Admissible::for_machine(machine, setup);
    let env = Env {
        machine,
        setup,
        options,
        clearance,
        control,
        kin: kin.as_ref(),
        timing_kin: timing_kin.as_ref(),
        timing_frame,
        principal: principal.as_ref(),
        admissible: &admissible,
    };
    let initial = Carried {
        current: setup.start_joints.map(|mut joints| {
            for (i, value) in joints.iter_mut().enumerate().skip(3) {
                if !machine.rotaries().iter().any(|axis| axis.name.index() == i) {
                    *value = 0.0;
                }
            }
            State::initial(joints, kin.as_ref())
        }),
        spindle: None,
        positioned_tool: None,
        started: false,
        park_after: false,
    };
    let (mut result, carried) = env.schedule(toolpaths, initial, store)?;
    let current = carried.current;
    result.max_winding_deg = machine
        .rotaries()
        .iter()
        .map(|axis| {
            let index = axis.name.index();
            let initial = setup.start_joints.map_or(0.0, |joints| joints[index].abs());
            let final_angle = current
                .as_ref()
                .map_or(0.0, |state| state.joints[index].abs());
            let max = result
                .moves()
                .fold(initial.max(final_angle), |max, movement| {
                    max.max(movement.from[index].abs())
                        .max(movement.to[index].abs())
                });
            (axis.name.as_str().to_ascii_uppercase(), max)
        })
        .collect();
    Ok(result)
}

/// The setup-wide inputs of [lower_reusing], shared by every operation.
struct Env<'a> {
    machine: &'a MachineModel,
    setup: &'a Setup,
    options: &'a LowerOptions,
    clearance: Option<&'a dyn PoseClearance>,
    control: &'a LowerControl<'a>,
    kin: &'a dyn Kinematics,
    timing_kin: &'a dyn Kinematics,
    timing_frame: crate::math::Frame,
    principal: &'a dyn Kinematics,
    admissible: &'a Admissible,
}

impl<'a> Env<'a> {
    /// Lower one operation as the only entry of its own tables, on its own
    /// clock, from the state `carried` in. `op` only reports progress.
    fn operation(
        &self,
        path: &Toolpath,
        carried: &Carried,
        op: usize,
        machine_checkers: &mut [Option<MachineBodyChecker<'a>>; 2],
        skipped: &[Joints],
    ) -> Result<OperationLowering, LoweringError> {
        let control = self.control;
        let options = self.options;
        control.report(op, LowerStage::Validate, 0.0)?;
        let validation = ValidateOptions {
            budget: options.tolerance,
            ..ValidateOptions::default()
        };
        if let Err(errors) = path.validate(&validation) {
            if let Some(error) = errors.into_iter().next() {
                return Err(LoweringError::InvalidToolpath {
                    op: 0,
                    error: Box::new(error),
                });
            }
        }
        control.report(op, LowerStage::Validate, 1.0)?;
        let mut search = select::Search::new(skipped);
        let mut witness = None;
        let pinned = options.indexed_rotaries.contains_key(&path.op.0);
        let can_retry = !self.machine.rotaries().is_empty();
        loop {
            control.check()?;
            match self.attempt(path, carried, op, machine_checkers, &mut search) {
                // A selected edge may fail inside a refined chord or during
                // a transfer. Discard its partial output and try the next
                // connected solution from exactly the same incoming state.
                Err(
                    error @ (LoweringError::MachineCollision { .. }
                    | LoweringError::TravelExceeded { .. }
                    | LoweringError::RepositionBlocked { .. }),
                ) if can_retry && !search.selected.is_empty() => {
                    if pinned && !search.more {
                        return Err(witness.unwrap_or(error));
                    }
                    if !search.reject(pinned) {
                        return Err(LoweringError::ContinuationLimit {
                            witness: Box::new(witness.unwrap_or(error)),
                        });
                    }
                    witness.get_or_insert(error);
                }
                // Exclusions can exhaust the graph. Report the actual
                // physical obstruction instead of a synthetic winding error.
                Err(
                    error @ (LoweringError::WindingExhausted { .. }
                    | LoweringError::Singular { .. }
                    | LoweringError::RepositionBlocked { .. }),
                ) if search.selected.is_empty() => return Err(witness.unwrap_or(error)),
                outcome => return outcome,
            }
        }
    }

    fn attempt(
        &self,
        path: &Toolpath,
        carried: &Carried,
        op: usize,
        machine_checkers: &mut [Option<MachineBodyChecker<'a>>; 2],
        search: &mut select::Search,
    ) -> Result<OperationLowering, LoweringError> {
        let Env {
            machine,
            setup,
            options,
            clearance,
            control,
            ..
        } = *self;
        let gauge = setup.gauge_lengths.get(&path.tool.0).copied();
        let mut result = Lowered {
            tools: vec![LoweredTool {
                id: path.tool.clone(),
                gauge_length: gauge,
            }],
            ops: vec![path.op.clone()],
            ..Lowered::default()
        };
        let tool = 0;
        let offset = setup.work_offset.filter(|_| gauge.is_some());
        let (nodes, actions) = actions(path, 0)?;
        if offset.is_none() && !nodes.is_empty() {
            result
                .findings
                .push(LoweringFinding::LinearTravelSkipped { op: 0 });
        }
        let clearance =
            clearance.map(|provider| provider.for_operation(&path.op.0).unwrap_or(provider));
        let has_machine_bodies = !machine.bodies().is_empty();
        let geometry = has_machine_bodies
            .then(|| clearance.and_then(|provider| provider.machine_geometry(&path.tool.0)))
            .flatten();
        let backend = geometry
            .as_ref()
            .map_or_else(ContactBackend::default, |geometry| geometry.scene.backend());
        let machine_checker = if has_machine_bodies {
            let slot = &mut machine_checkers[match backend {
                ContactBackend::Scalar => 0,
                ContactBackend::Simd => 1,
            }];
            if slot.is_none() {
                *slot = Some(
                    MachineBodyChecker::with_backend(machine, setup, backend)
                        .map_err(LoweringError::Kinematics)?,
                );
            }
            slot.as_ref()
        } else {
            None
        };
        let assembly = geometry
            .as_ref()
            .map(|geometry| BodyAssembly::with_backend(geometry.assembly, backend))
            .transpose()
            .map_err(|error| LoweringError::MachineGeometry(error.to_string()))?;
        let obstacles = geometry.as_ref().map_or_else(Vec::new, |geometry| {
            geometry
                .scene
                .obstacles()
                .chain(geometry.stock.map(stock_obstacle))
                .collect()
        });
        let current = carried.current.clone();
        // Whether this operation's tool stands where it last moved, and
        // whether a tool change has made every tool's position unknown.
        let mut positioned = carried.positioned_tool.as_ref() == Some(&path.tool);
        let mut changed = false;
        let mut context = Context {
            result: &mut result,
            machine,
            setup,
            options,
            clearance,
            machine_checker,
            assembly: assembly.as_ref(),
            obstacles: &obstacles,
            kin: self.kin,
            timing_kin: self.timing_kin,
            timing_frame: self.timing_frame,
            principal: self.principal,
            admissible: self.admissible,
            tool,
            op: 0,
            report_op: op,
            started: carried.started,
            gauge: gauge.unwrap_or(0.0),
            offset,
            spindle: carried.spindle,
            // Chords share the tessellation stage with what made the path.
            tessellation_left: options.tolerance.share(ToleranceStage::Tessellation)
                - path.tolerance.used(ToleranceStage::Tessellation),
            control,
            lever: options
                .tool_axis_levers
                .get(&path.tool.0)
                .copied()
                .unwrap_or(options.axis_lever),
        };
        let allow_rewind = options
            .rewind_by_op
            .get(&path.op.0)
            .copied()
            .unwrap_or(options.allow_rewind);
        control.report(op, LowerStage::Select, 0.0)?;
        search.selected = match options.indexed_rotaries.get(&path.op.0) {
            Some(&index) => select::pinned(&context, &nodes, current.as_ref(), index, search)?,
            None => select::select(&context, &nodes, current.as_ref(), allow_rewind, search)?,
        };
        control.report(op, LowerStage::Select, 1.0)?;
        control.report(op, LowerStage::Emit, 0.0)?;
        let joined = context.joined(path, &nodes, &search.selected, gauge);
        let mut commands = search.selected.iter();
        let first = commands.next();
        let mut prior: Option<State> = None;
        // A straight run awaiting its last move: the state and tip it
        // starts from, and its first arrival node.
        let mut run: Option<(State, Point3, usize)> = None;
        let action_count = actions.len();
        for (index, action) in actions.into_iter().enumerate() {
            if index > 0 && index % 256 == 0 {
                control.report(op, LowerStage::Emit, index as f64 / action_count as f64)?;
            }
            if let Action::Event(event) = action {
                context.event(event)?;
                if matches!(event, MachineEvent::ToolChange { .. }) {
                    positioned = false;
                    changed = true;
                }
                continue;
            }
            let entry_clearance = options
                .xyz_entry_clearance_z
                .or(options.table_clearance_z)
                .filter(|_| !positioned);
            if prior.is_none() {
                if let Some(entry) = first {
                    context.record_axis(&entry.state);
                    if let Some(previous) = current
                        .as_ref()
                        .filter(|state| entry_clearance.is_none() && !state.matches(&entry.state))
                    {
                        let via = context.start_clearance(previous, &entry.state);
                        let reason = if context.changes_winding(previous, &entry.state) {
                            RepositionReason::Rewind
                        } else {
                            RepositionReason::Start
                        };
                        context.reposition(
                            previous,
                            &entry.state,
                            via,
                            reason,
                            Feed::Rapid,
                            &nodes[0].at,
                        )?;
                    }
                    prior = Some(entry.state.clone());
                }
            }
            let Some((start, end)) = prior.as_ref().zip(commands.next()) else {
                continue;
            };
            search.node = end.node;
            let at = &nodes[end.node].at;
            if let Some(z) = entry_clearance {
                // The connecting span starts at the previous tool's last tip.
                // M6 has already withdrawn that tool. Index the new one at
                // the tool-change position, then approach the destination.
                if options.table_clearance_z.is_some()
                    && matches!(
                        action,
                        Action::Reposition(_, RepositionReason::OrientationChange)
                    )
                    && current.as_ref().is_some_and(|state| state.matches(start))
                {
                    context.record_axis(&end.state);
                    prior = Some(end.state.clone());
                    continue;
                }
                context.vertical_clearance(start, z, at, true)?;
            }
            positioned = true;
            context.record_axis(&end.state);
            match action {
                Action::Fixed(movement) => {
                    if joined.get(end.node + 1) == Some(&true) {
                        // The next move carries this one on in one command.
                        if run.is_none() {
                            run = Some((start.clone(), movement.curve.start(), end.node));
                        }
                    } else if let Some((from, origin, opening)) = run.take() {
                        let curve = Curve3::Line {
                            from: origin,
                            to: movement.curve.end(),
                        };
                        context.fixed(
                            &from,
                            &end.state,
                            movement,
                            curve,
                            &nodes[opening..end.node],
                            at,
                        )?;
                    } else {
                        context.fixed(start, &end.state, movement, movement.curve, &[], at)?;
                    }
                }
                Action::Spline(curve, kind, feed, tag) => {
                    context.spline(start, &end.state, curve, kind, feed, tag, at)?
                }
                Action::Simultaneous(sample) => {
                    let start = if let Some(rewound) = &end.rewind {
                        let via = context.generated_clearance(start.pose, rewound.pose);
                        context.reposition(
                            start,
                            rewound,
                            via,
                            RepositionReason::Rewind,
                            sample.feed,
                            at,
                        )?;
                        rewound
                    } else {
                        start
                    };
                    context.simultaneous(start, &end.state, sample, at)?
                }
                Action::Cycle(axis, cycle, holes) => {
                    context.cycle(start, axis, cycle, holes, at)?
                }
                Action::Reposition(via, reason) => {
                    let reason = if context.changes_winding(start, &end.state) {
                        RepositionReason::Rewind
                    } else {
                        reason
                    };
                    context.reposition(start, &end.state, via, reason, Feed::Rapid, at)?
                }
                Action::Event(_) => {}
            }
            prior = Some(end.state.clone());
        }
        if let (Some(state), Some(node), Some(z)) = (
            &prior,
            nodes.last(),
            options
                .table_clearance_z
                .or(options.xyz_entry_clearance_z)
                .filter(|_| carried.park_after),
        ) {
            context.vertical_clearance(state, z, &node.at, false)?;
        }
        control.report(op, LowerStage::Emit, 1.0)?;
        let spindle = context.spindle;
        let (interruptions, costly) = if machine.rotaries().is_empty() {
            (0, false)
        } else {
            let interruptions = search
                .selected
                .iter()
                .filter(|visit| visit.rewind.is_some())
                .count();
            (
                interruptions,
                interruptions != 0 || result.has_long_turn(machine),
            )
        };
        Ok(OperationLowering {
            interruptions,
            costly,
            more: search.more,
            lowered: result,
            exit: Carried {
                current: prior.or(current),
                spindle,
                positioned_tool: if positioned {
                    Some(path.tool.clone())
                } else if changed {
                    None
                } else {
                    carried.positioned_tool.clone()
                },
                started: true,
                park_after: false,
            },
        })
    }
}

struct Context<'a> {
    result: &'a mut Lowered,
    /// The tessellation share in millimetres this path has not used, for
    /// chording arcs and splines the controller cannot run as they are.
    tessellation_left: f64,
    control: &'a LowerControl<'a>,
    machine: &'a MachineModel,
    setup: &'a Setup,
    options: &'a LowerOptions,
    clearance: Option<&'a dyn PoseClearance>,
    machine_checker: Option<&'a MachineBodyChecker<'a>>,
    assembly: Option<&'a BodyAssembly>,
    obstacles: &'a [SceneObstacle<'a>],
    kin: &'a dyn Kinematics,
    timing_kin: &'a dyn Kinematics,
    timing_frame: crate::math::Frame,
    principal: &'a dyn Kinematics,
    admissible: &'a Admissible,
    tool: usize,
    op: usize,
    /// The operation's index in the whole program, for progress only.
    report_op: usize,
    /// An operation came before this one.
    started: bool,
    gauge: f64,
    offset: Option<[f64; 3]>,
    spindle: Option<f64>,
    lever: f64,
}

impl Context<'_> {
    fn angular_share(&self) -> f64 {
        let share = self.options.tolerance.share(ToleranceStage::Orientation);
        if self.lever == 0.0 {
            share
        } else {
            share / self.lever
        }
    }

    fn orientation(&self, joints: Joints) -> Option<Unit3> {
        Unit3::new(Vec3::from_array(self.kin.forward(joints).axis))
    }

    fn record_axis(&mut self, state: &State) {
        if let Some(actual) = self.orientation(state.joints) {
            let error = actual.angle_to(&state.pose.axis);
            self.result.max_orientation_deviation_rad =
                self.result.max_orientation_deviation_rad.max(error);
            self.result.max_orientation_deviation_mm = self
                .result
                .max_orientation_deviation_mm
                .max(error * self.lever);
        }
    }

    fn event(&mut self, event: &MachineEvent) -> Result<(), LoweringError> {
        match event {
            MachineEvent::Spindle { rpm, .. } => self.spindle = Some(*rpm),
            MachineEvent::SpindleStop => self.spindle = None,
            MachineEvent::Dwell { seconds } => {
                self.result.total_time_s += seconds;
                if !self.result.total_time_s.is_finite() {
                    return Err(LoweringError::InvalidOptions("Program time overflow"));
                }
            }
            _ => {}
        }
        self.result.items.push(LoweredItem::Event(event.clone()));
        Ok(())
    }

    /// For each node, whether the fixed move arriving there carries on the
    /// straight command of the move before it ([LinearWords::runs]). The
    /// words a post states along a span are known only while every rotary
    /// stays where the span's first move finds it, and with the gauge
    /// length a pivot needs. Any other span keeps all its stations.
    fn joined(
        &self,
        path: &Toolpath,
        nodes: &[Node],
        selected: &[select::Visit],
        gauge: Option<f64>,
    ) -> Vec<bool> {
        let mut joined = vec![false; nodes.len()];
        let mut node = 1;
        while node < nodes.len() {
            let span = path.spans.get(nodes[node].at.span as usize);
            let Some(Span::ConstantAxis { axis, moves }) = span else {
                node += 1;
                continue;
            };
            // The span's moves arrive at consecutive nodes.
            let end = node + moves.len();
            let Some(arrivals) = selected.get(node..end) else {
                break;
            };
            let held = selected[node - 1].state.joints;
            let still = arrivals
                .iter()
                .all(|visit| visit.state.joints[3..] == held[3..]);
            let words = LinearWords::held(
                self.timing_frame,
                self.timing_kin,
                held,
                gauge,
                self.options.tolerance,
            )
            .filter(|_| still && moves.len() > 1);
            if let Some(words) = words {
                joined[node..end].fill(true);
                for start in words.runs(axis.get(), moves) {
                    joined[node + start] = false;
                }
            }
            node = end;
        }
        joined
    }
}

enum Action<'a> {
    Fixed(&'a Move),
    Spline(CubicSpline, MoveKind, Feed, &'a MoveTag),
    Simultaneous(&'a PoseSample),
    Cycle(Unit3, &'a HoleCycle, &'a [HoleTarget]),
    Reposition(Clearance, RepositionReason),
    Event(&'a MachineEvent),
}

fn actions(path: &Toolpath, op: usize) -> Result<(Vec<Node>, Vec<Action<'_>>), LoweringError> {
    let mut nodes = Vec::new();
    let mut actions = Vec::new();
    let mut started = false;
    for (span_index, span) in path.spans.iter().enumerate() {
        let mut push = |pose: Pose, index: usize, arrival, kind, pass| {
            let overflow = |_| LoweringError::InvalidOptions("Canonical source index exceeds u32");
            let at = Location {
                op,
                op_id: path.op.clone(),
                span: u32::try_from(span_index).map_err(overflow)?,
                index: u32::try_from(index).map_err(overflow)?,
                tip: pose.tip,
            };
            nodes.push(Node {
                pose,
                at,
                arrival,
                kind,
                pass,
            });
            Ok(())
        };
        // Events preceding the first geometric span are still emitted before motion.
        if !started {
            if let Some(pose) = span.start_pose() {
                push(pose, 0, Arrival::Entry, None, None)?;
                started = true;
            }
        }
        match span {
            Span::ConstantAxis { axis, moves } => {
                for (index, movement) in moves.iter().enumerate() {
                    push(
                        Pose {
                            tip: movement.curve.end(),
                            axis: *axis,
                        },
                        index,
                        Arrival::Fixed,
                        Some(movement.kind),
                        movement.tag.pass,
                    )?;
                    actions.push(Action::Fixed(movement));
                }
            }
            Span::Spline {
                axis,
                curve,
                kind,
                feed,
                tag,
            } => {
                push(
                    Pose {
                        tip: curve.end(),
                        axis: *axis,
                    },
                    0,
                    Arrival::Fixed,
                    Some(*kind),
                    tag.pass,
                )?;
                actions.push(Action::Spline(*curve, *kind, *feed, tag));
            }
            Span::Simultaneous { samples, .. } => {
                for (index, sample) in samples.iter().enumerate().skip(1) {
                    push(
                        Pose {
                            tip: sample.tip,
                            axis: sample.axis,
                        },
                        index,
                        Arrival::Simultaneous(sample.kind),
                        Some(sample.kind),
                        sample.tag.pass,
                    )?;
                    actions.push(Action::Simultaneous(sample));
                }
            }
            Span::Cycle { axis, cycle, holes } => {
                if let Some(pose) = span.end_pose() {
                    push(pose, 0, Arrival::Fixed, None, None)?;
                    actions.push(Action::Cycle(*axis, cycle, holes));
                }
            }
            Span::Reposition {
                to, via, reason, ..
            } => {
                push(*to, 0, Arrival::Reposition(*via), None, None)?;
                actions.push(Action::Reposition(*via, *reason));
            }
            Span::Event(event) => actions.push(Action::Event(event)),
        }
    }
    Ok((nodes, actions))
}
