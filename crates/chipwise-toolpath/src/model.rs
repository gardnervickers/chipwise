use crate::CubicSpline;
use crate::geometry::{Aabb3, Curve3, Point3, Unit3, Vec3};
use chipwise_geom::tolerance::ToleranceUse;
use serde::{Deserialize, Serialize};

/// Stable, dimensionless operation identifier. Validation requires a nonempty string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OpId(pub String);

/// Stable, dimensionless tool identifier. Validation requires a nonempty string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolId(pub String);

/// One operation and tool, with tip positions in part-frame millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Toolpath {
    /// Operation that owns the motion.
    pub op: OpId,
    /// Tool used throughout the operation.
    pub tool: ToolId,
    /// Motion and machine events in execution order.
    pub spans: Vec<Span>,
    /// Maximum deviation measured at each stage, in millimetres.
    pub tolerance: ToleranceUse,
}

/// A stretch of part-frame tip motion in millimetres, or a machine event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Span {
    /// Fixed orientation and analytic tip motion.
    ConstantAxis {
        /// Part-frame unit direction from tip to spindle.
        axis: Unit3,
        /// Ordered curves, which may lie in any part-frame plane.
        moves: Vec<Move>,
    },
    /// One regular clamped cubic tip curve in part-frame millimetres.
    /// A single pose axis applies to the entire span. Orientation changes
    /// require another span with an explicit transition.
    Spline {
        /// Part-frame unit direction from tip to spindle.
        axis: Unit3,
        /// Cubic over the tool-tip positions, independent of feed.
        curve: CubicSpline,
        /// Machining intent throughout the spline.
        kind: MoveKind,
        /// Tool-tip speed relative to the part.
        feed: Feed,
        /// Pass, face and compensation metadata. Wear transitions require linear leads.
        tag: MoveTag,
    },
    /// Poses sampling a path with interpolated tool orientation.
    Simultaneous {
        /// Ordered part-frame tip positions and directions.
        samples: Vec<PoseSample>,
        /// Intended interpolation between samples.
        rule: InterpRule,
    },
    /// Ordered holes at a fixed orientation, with common cycle parameters.
    Cycle {
        /// Part-frame unit direction from tip to spindle.
        axis: Unit3,
        /// Cycle parameters shared by the holes.
        cycle: HoleCycle,
        /// Part-frame holes, in execution order.
        holes: Vec<HoleTarget>,
    },
    /// A clearance request resolved into checked machine motion during lowering.
    Reposition {
        /// Starting part-frame pose.
        from: Pose,
        /// Destination part-frame pose.
        to: Pose,
        /// Part-frame geometry on which to seek clearance.
        via: Clearance,
        /// Why the move requires clearance.
        reason: RepositionReason,
    },
    /// Controller state change or pause that contributes no tip pose.
    Event(MachineEvent),
}

/// Analytic tool-tip motion in part-frame millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    /// Line, arc or helix traced by the tip. An explicit [AxialRise]
    /// uses this line's endpoints with the two-stage law below.
    pub curve: Curve3,
    /// Machining intent.
    pub kind: MoveKind,
    /// Tool-tip feed relative to the part.
    pub feed: Feed,
    /// Pass, part-face and compensation metadata.
    pub tag: MoveTag,
}

/// A sample of the part-frame tip position in millimetres and tool direction.
/// Kind, feed and tag describe the segment arriving from the preceding sample.
/// Sample zero carries those of the first segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoseSample {
    /// Part-frame tool-tip position in millimetres.
    pub tip: Point3,
    /// Part-frame unit direction from tip to spindle.
    pub axis: Unit3,
    /// Machining intent of the segment.
    pub kind: MoveKind,
    /// Tool-tip feed relative to the part.
    pub feed: Feed,
    /// Contact on the part surface, when available.
    pub contact: Option<Contact>,
    /// Pass, part-face and compensation metadata.
    pub tag: MoveTag,
}

/// Interpolation of tip position in millimetres and tool-axis angle in radians,
/// both in the part frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum InterpRule {
    /// The tip follows the chord. The axis takes the shortest spherical path
    /// between directions at constant angular rate. Antipodal directions
    /// require an intermediate sample to express a unique rotation.
    TipLinearAxisSlerp,
}

/// Tool position and direction in the part frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    /// Tool-tip position in millimetres.
    pub tip: Point3,
    /// Unit direction from tip to spindle.
    pub axis: Unit3,
}

/// Dimensionless intent for a segment of part-frame motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MoveKind {
    /// Whole-assembly clearance intent, at rapid or a programmed traverse feed.
    Rapid,
    /// Fed entry to or exit from a cut.
    Lead,
    /// Fed entry into the part along the tool axis.
    Plunge,
    /// Fed entry with both lateral travel and depth change.
    Ramp,
    /// Fed material-removal pass.
    Cut,
    /// Transition between cuts.
    Link,
    /// Withdrawal to clearance.
    Retract,
}

impl MoveKind {
    /// Whether the intent is cutting. Leads, plunges, ramps and cuts qualify.
    pub const fn is_cutting(self) -> bool {
        matches!(self, Self::Lead | Self::Plunge | Self::Ramp | Self::Cut)
    }
}

/// Commanded speed of the tool tip relative to the part.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Feed {
    /// Use the machine rapid rate.
    Rapid,
    /// Tool-tip speed relative to the part in mm/min, as with a TCP F word.
    PerMinute(f64),
    /// Tool-tip travel in millimetres per spindle revolution.
    PerRevolution(f64),
}

/// Dimensionless provenance and cutter compensation for part-frame motion.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveTag {
    /// Operation-local pass identifier, when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<u32>,
    /// Part face identifiers in strictly increasing order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source: Vec<u32>,
    /// Cutter compensation requested of the controller.
    #[serde(default, skip_serializing_if = "CompensationSide::is_off")]
    pub compensation: CompensationSide,
    /// Controller wear compensation transition executed on this lead move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear: Option<CompensationChange>,
    /// Chip evacuation or a drill return along earlier plunge stations.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chip_clearance: bool,
    /// Exact axial travel followed by a checked high-station join.
    /// Only for uncompensated, fixed-axis linear feed retracts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axial_rise: Option<Box<AxialRise>>,
    /// The linker checked this linear rapid against the fixed scene and the
    /// whole assembly sweep against in-process stock with execution margin.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rapid_clearance_certified: bool,
}

/// Positive feed along the locked spindle axis followed by a straight
/// join to the stored high station. The join accommodates coordinate
/// representation only. It must be clear of stock in its entirety.
/// This is a motion law, never evidence of clearance. A post may approximate
/// it within its own error budget. Check the resulting commands independently.
///
/// Bind the defining poses bit for bit so that editing either
/// endpoint or the direction invalidates the command, including on import.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxialRise {
    from: Point3,
    axis: Vec3,
    to: Point3,
}

impl PartialEq for AxialRise {
    fn eq(&self, other: &Self) -> bool {
        let bits = |p: Point3| p.to_array().map(f64::to_bits);
        bits(self.from) == bits(other.from)
            && bits(self.axis) == bits(other.axis)
            && bits(self.to) == bits(other.to)
    }
}
impl Eq for AxialRise {}

impl AxialRise {
    /// Construct from a producer's axial command and rounded high station.
    /// The axial distance is the positive projection onto the spindle.
    /// A lateral travel must use an ordinary line.
    pub fn new(from: Point3, to: Point3, axis: Unit3) -> Option<Self> {
        let n = axis.get();
        let delta = to - from;
        let signed = delta.dot(n) / n.length_squared();
        let limit = 64. * f64::EPSILON * from.abs().max(to.abs()).max_element().max(1.);
        if !from.is_finite()
            || !to.is_finite()
            || !signed.is_finite()
            || signed <= 0.
            || (delta - n * signed).length() > limit
        {
            return None;
        }
        Some(Self { from, axis: n, to })
    }

    /// Outward bound in mm on the join and deviation of the axis
    /// segment from the stored chord, including projection arithmetic.
    /// Construction limits the computed residual to 64 eps times the
    /// coordinate scale. This also covers subtraction, normalization of
    /// the unit axis and the three-term projection on the same scale.
    pub fn join_bound_mm(&self) -> f64 {
        let scale = self.from.abs().max(self.to.abs()).max_element().max(1.);
        (128. * f64::EPSILON * scale).next_up()
    }

    /// Validate the complete command and recover its rise in mm. The
    /// nominal axis segment starts at the line origin, ends after this
    /// distance along the unit direction, then joins the line destination.
    pub fn distance(&self, motion: &Move, axis: Unit3) -> Option<f64> {
        let Curve3::Line { from, to } = motion.curve else {
            return None;
        };
        if motion.kind != MoveKind::Retract
            || !matches!(motion.feed, Feed::PerMinute(f) if f.is_finite() && f>0.)
            || motion.tag.compensation != CompensationSide::Off
            || motion.tag.wear.is_some()
            || motion.tag.chip_clearance
            || motion.tag.rapid_clearance_certified
            || Self::new(from, to, axis)? != *self
        {
            return None;
        }
        Some((to - from).dot(axis.get()) / axis.get().length())
    }
}

/// Maximum absolute radial wear correction supported by checked contour leads, in mm.
pub const MAX_WEAR_RADIUS_MM: f64 = 0.1;

/// Controller wear compensation commanded on a fixed-axis linear lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompensationChange {
    /// Start compensation to the left of travel as viewed from the spindle.
    Left,
    /// Start compensation to the right of travel as viewed from the spindle.
    Right,
    /// Cancel compensation on the exit lead.
    Off,
}

/// Cutter compensation side relative to part-frame travel, seen from the
/// spindle looking toward the tool tip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CompensationSide {
    /// Cutter compensation off (G40).
    #[default]
    Off,
    /// Left of travel (G41).
    Left,
    /// Right of travel (G42).
    Right,
}

impl CompensationSide {
    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// Contact on a part surface in the right-handed part frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    /// Surface point in millimetres.
    pub point: Point3,
    /// Outward unit surface normal.
    pub normal: Unit3,
}

/// Axial stations required for a drill's return to follow the same
/// controller words as the plunge. Depth is positive into the hole, zero
/// at R. Build one list for the whole hole, before expanding the pecks.
pub struct DrillStations(Vec<f64>);

impl DrillStations {
    /// A principal work axis already moves along one word and may use a
    /// canned cycle. Otherwise independently rounded XYZ destinations
    /// need not be collinear. Keep R, all re-entry depths and feed changes
    /// on every crossing, including the plunge which first cuts each one.
    /// This chooses a subdivision only. Always check the decoded path.
    pub fn new(
        axis: Unit3,
        work_from_part: [f64; 16],
        feed_starts: impl IntoIterator<Item = f64>,
    ) -> Self {
        let n = axis.get().to_array();
        let work: [f64; 3] = std::array::from_fn(|i| {
            let m = &work_from_part[i * 4..];
            chipwise_geom::array::dot([m[0], m[1], m[2]], n)
        });
        let [x, y, z] = work.map(f64::abs);
        if chipwise_trig::hypot(x.min(y), z.min(x.max(y))) <= 1e-10 {
            return Self(Vec::new());
        }
        let mut stops = vec![0.];
        stops.extend(feed_starts);
        stops.sort_unstable_by(f64::total_cmp);
        stops.dedup();
        Self(stops)
    }

    /// Identify an expanded return inside the hole for independent
    /// replay. A withdrawal above R gets no credit from this tag.
    pub fn returns_in_bore(&self, kind: MoveKind, depth: f64) -> bool {
        !self.0.is_empty() && kind == MoveKind::Retract && depth >= 0.
    }

    /// In travel order, excluding the start and including the destination.
    /// The caller limits total emitted legs, including repeated returns.
    pub fn to(&self, from: f64, to: f64) -> impl Iterator<Item = f64> + '_ {
        let lo = self.0.partition_point(|d| *d <= from.min(to));
        let hi = self.0.partition_point(|d| *d < from.max(to));
        (lo..hi)
            .map(move |i| self.0[if from < to { i } else { hi - 1 - (i - lo) }])
            .chain(std::iter::once(to))
    }
}

/// Shared parameters for a fixed part-frame tool axis and one or more holes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoleCycle {
    /// Controller-independent type of cycle.
    pub kind: CycleKind,
    /// Fed tool-tip speed in mm/min or travel in mm/rev.
    pub feed: Feed,
    /// Bottom dwell in seconds. Required for dwell drilling and dwell boring,
    /// optional for fine boring.
    pub dwell_s: Option<f64>,
    /// Axial depth increment in millimetres for peck and chip-break drilling.
    pub peck: Option<f64>,
    /// Axial rapid reentry distance above the last peck, in millimetres.
    pub reentry: Option<f64>,
    /// Axial lift after a chip-breaking peck, in millimetres.
    pub lift: Option<f64>,
    /// Fine-bore displacement away from the cutting edge, in millimetres.
    pub shift: Option<f64>,
    /// Fine-bore cutting edge azimuth in radians, positive about the tool axis.
    /// Zero is part +X projected into the hole plane. Use projected part +Y
    /// when the absolute dot product of +X with the tool axis exceeds 0.99.
    /// The tip shifts opposite the cutting edge.
    pub shift_angle: Option<f64>,
    /// Rigid-tap pitch in millimetres per revolution.
    pub pitch: Option<f64>,
}

impl HoleCycle {
    pub(crate) fn fine_bore_shift(&self, axis: Unit3) -> Option<Vec3> {
        if self.kind != CycleKind::FineBore {
            return None;
        }
        let distance = self.shift.filter(|d| d.is_finite() && *d > 0.0)?;
        let angle = self.shift_angle.filter(|a| a.is_finite())?;
        let (x, y) = fine_bore_basis(axis);
        let (sin, cos) = angle.sin_cos();
        Some(-(x * cos + y * sin) * distance)
    }
}

/// Dimensionless hole-cycle intent, expressed along a part-frame tool axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CycleKind {
    /// Feed to depth and rapid out (G81).
    Drill,
    /// Feed to depth, dwell, then rapid out (G82).
    Dwell,
    /// Drill in pecks with a rapid return to the R plane (G83).
    Peck,
    /// Drill in pecks separated by a short lift (G73).
    ChipBreak,
    /// Feed in and feed out to the R plane (G85).
    Bore,
    /// Feed in, dwell and feed out to the R plane (G89).
    BoreDwell,
    /// Feed in, stop the spindle, rapid out and restart (G86).
    BoreStop,
    /// Feed in, orient the spindle, shift away from the edge and withdraw (G76).
    FineBore,
    /// Spindle-synchronized downstroke and reverse upstroke.
    RigidTap,
}

/// An individual hole along the span's part-frame tool axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoleTarget {
    /// Tip point on the hole axis at the R plane, in part-frame millimetres.
    pub top: Point3,
    /// Positive distance in millimetres from the top to final tip along `-axis`.
    pub depth: f64,
    /// Return level in millimetres above the top along `+axis` (G98 initial level).
    /// Zero is a return to the R plane.
    pub retract: f64,
}

impl HoleTarget {
    pub(crate) fn return_pose(&self, axis: Unit3) -> Pose {
        Pose {
            tip: self.top + axis.get() * self.retract,
            axis,
        }
    }
}

/// Clearance surface in part-frame millimetres, supplied to the linker and
/// resolved to machine motion by lowering.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Clearance {
    /// Infinite plane.
    Plane {
        /// Point on the plane in millimetres.
        point: Point3,
        /// Unit normal pointing to the clearance side.
        normal: Unit3,
    },
    /// Infinite circular cylinder, with clearance outside it.
    Cylinder {
        /// Point on the cylinder axis in millimetres.
        point: Point3,
        /// Unit direction of the cylinder axis.
        axis: Unit3,
        /// Positive radius in millimetres.
        radius: f64,
    },
    /// Sphere, with clearance outside it.
    Sphere {
        /// Sphere center in millimetres.
        center: Point3,
        /// Positive radius in millimetres.
        radius: f64,
    },
}

/// Dimensionless reason for a clearance request between part-frame poses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RepositionReason {
    /// Reach the first work pose.
    Start,
    /// Leave the last work pose safely.
    End,
    /// Move between passes.
    BetweenPasses,
    /// Change tool orientation with clearance.
    OrientationChange,
    /// Reach or leave a tool change.
    ToolChange,
    /// Unwind limited rotary travel.
    Rewind,
    /// A clearance request outside the named reasons.
    Other,
}

/// Machine command at the current tip pose. Speeds are in rpm and times in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MachineEvent {
    /// Select the tool for this operation.
    ToolChange {
        /// Tool identifier, equal to the toolpath's tool.
        tool: ToolId,
        /// Controller tool number.
        number: u32,
        /// Controller tool-length register number.
        length_register: u32,
    },
    /// Run the spindle at the requested speed and direction.
    Spindle {
        /// Positive spindle speed in revolutions per minute.
        rpm: f64,
        /// Rotation direction as seen from the spindle toward the tip.
        direction: SpindleDirection,
    },
    /// Stop spindle rotation.
    SpindleStop,
    /// Select coolant delivery.
    Coolant(CoolantMode),
    /// Pause at the current pose.
    Dwell {
        /// Duration in seconds.
        seconds: f64,
    },
    /// Program stop, optionally conditional on the controller's optional-stop switch.
    Stop {
        /// Whether to stop only when optional stops are enabled.
        optional: bool,
    },
    /// Label a section of the program without changing controller state.
    Comment(String),
}

/// Dimensionless spindle rotation direction, seen from the spindle toward the tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SpindleDirection {
    /// Clockwise.
    Cw,
    /// Counterclockwise.
    Ccw,
}

/// Dimensionless machine coolant delivery mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CoolantMode {
    /// Turn coolant off.
    Off,
    /// Flood coolant.
    Flood,
    /// Mist coolant.
    Mist,
    /// Coolant through the tool.
    ThroughTool,
    /// Air blast.
    Air,
}

impl Span {
    /// First part-frame pose in the span. A cycle starts at the first hole's
    /// return level. Events and empty spans have no pose.
    pub fn start_pose(&self) -> Option<Pose> {
        match self {
            Self::ConstantAxis { axis, moves } => moves.first().map(|motion| Pose {
                tip: motion.curve.start(),
                axis: *axis,
            }),
            Self::Spline { axis, curve, .. } => Some(Pose {
                tip: curve.start(),
                axis: *axis,
            }),
            Self::Simultaneous { samples, .. } => samples.first().map(PoseSample::pose),
            Self::Cycle { axis, holes, .. } => holes.first().map(|hole| hole.return_pose(*axis)),
            Self::Reposition { from, .. } => Some(*from),
            Self::Event(_) => None,
        }
    }

    /// Last part-frame pose in the span. A cycle ends at the last hole's
    /// return level. Events and empty spans have no pose.
    pub fn end_pose(&self) -> Option<Pose> {
        match self {
            Self::ConstantAxis { axis, moves } => moves.last().map(|motion| Pose {
                tip: motion.curve.end(),
                axis: *axis,
            }),
            Self::Spline { axis, curve, .. } => Some(Pose {
                tip: curve.end(),
                axis: *axis,
            }),
            Self::Simultaneous { samples, .. } => samples.last().map(PoseSample::pose),
            Self::Cycle { axis, holes, .. } => holes.last().map(|hole| hole.return_pose(*axis)),
            Self::Reposition { to, .. } => Some(*to),
            Self::Event(_) => None,
        }
    }
}

impl PoseSample {
    fn pose(&self) -> Pose {
        Pose {
            tip: self.tip,
            axis: self.axis,
        }
    }
}

impl Toolpath {
    /// Whether the operation commands a controller wear correction.
    pub fn uses_wear_compensation(&self) -> bool {
        self.spans.iter().any(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| {
                matches!(
                    motion.tag.wear,
                    Some(CompensationChange::Left | CompensationChange::Right)
                )
            }),
            _ => false,
        })
    }

    /// First specified part-frame pose in execution order, if any.
    pub fn start_pose(&self) -> Option<Pose> {
        self.spans.iter().find_map(Span::start_pose)
    }

    /// Last specified part-frame pose in execution order, if any.
    pub fn end_pose(&self) -> Option<Pose> {
        self.spans.iter().rev().find_map(Span::end_pose)
    }

    /// Nominal cutting length in part-frame millimetres. Counts analytic
    /// cutting curves, chords arriving at cutting samples, and one depth
    /// per hole. Cycle peck overlap and withdrawals are excluded.
    pub fn cutting_length(&self) -> f64 {
        self.spans
            .iter()
            .map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves
                    .iter()
                    .filter(|motion| motion.kind.is_cutting())
                    .map(|motion| motion.curve.length())
                    .sum(),
                Span::Spline { curve, kind, .. } => {
                    if kind.is_cutting() {
                        curve.length()
                    } else {
                        0.0
                    }
                }
                Span::Simultaneous { samples, .. } => samples
                    .windows(2)
                    .filter(|pair| pair[1].kind.is_cutting())
                    .map(|pair| {
                        let delta = pair[1].tip - pair[0].tip;
                        delta.x.hypot(delta.y).hypot(delta.z)
                    })
                    .sum(),
                Span::Cycle { holes, .. } => holes.iter().map(|hole| hole.depth).sum(),
                Span::Reposition { .. } | Span::Event(_) => 0.0,
            })
            .sum()
    }

    /// Bounds of the specified tool-tip path in part-frame millimetres.
    /// Includes cycle depths, return levels and fine-bore shifts. For a
    /// reposition only the endpoints are specified. Bounds of circular
    /// curves and splines may be conservative. A path with no tip poses gives an empty box.
    pub fn bounds(&self) -> Aabb3 {
        let mut bounds = Aabb3::empty();
        for span in &self.spans {
            match span {
                Span::ConstantAxis { moves, .. } => {
                    for motion in moves {
                        let mut envelope = motion.curve.bounds();
                        if let Some(rise) = &motion.tag.axial_rise {
                            envelope = envelope.expanded(rise.join_bound_mm());
                        }
                        bounds = bounds.union(&envelope);
                    }
                }
                Span::Spline { curve, .. } => bounds = bounds.union(&curve.bounds()),
                Span::Simultaneous { samples, .. } => {
                    for sample in samples {
                        bounds.include_point(sample.tip);
                    }
                }
                Span::Cycle { axis, cycle, holes } => {
                    let shift = cycle.fine_bore_shift(*axis);
                    for hole in holes {
                        let bottom = hole.top - axis.get() * hole.depth;
                        bounds.include_point(bottom);
                        bounds.include_point(hole.return_pose(*axis).tip);
                        if let Some(shift) = shift {
                            bounds.include_point(bottom + shift);
                            bounds.include_point(hole.top + shift);
                        }
                    }
                }
                Span::Reposition { from, to, .. } => {
                    bounds.include_point(from.tip);
                    bounds.include_point(to.tip);
                }
                Span::Event(_) => {}
            }
        }
        bounds
    }
}

pub(crate) fn fine_bore_basis(axis: Unit3) -> (Vec3, Vec3) {
    let axis = axis.get().normalize();
    let reference = if axis.x.abs() > 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let x = (reference - axis * axis.dot(reference)).normalize();
    (x, axis.cross(x))
}
