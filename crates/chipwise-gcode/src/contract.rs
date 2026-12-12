//! Versioned JSON types shared by the library and CLI.

use serde::{Deserialize, Deserializer, Serialize, de};
use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::ArcPath;

pub const REPORT_SCHEMA: &str = "chipwise.gcode-report/1";
pub const PLANNED_SCHEMA: &str = "chipwise.planned-motions/1";
pub const LIMITS_SCHEMA: &str = "chipwise.machine-limits/1";
pub const MACHINE_SCHEMA: &str = "chipwise.machine-config/1";
pub const TOLERANCES_SCHEMA: &str = "chipwise.gcode-tolerances/1";

pub type Xyz = [f64; 3];

macro_rules! schema_field {
    ($read:ident, $schema:ident) => {
        fn $read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
            let supplied = String::deserialize(deserializer)?;
            if supplied == $schema {
                Ok(supplied)
            } else {
                Err(de::Error::custom(format!(
                    "expected schema {}, got {supplied}",
                    $schema
                )))
            }
        }
    };
}

schema_field!(machine_schema, MACHINE_SCHEMA);
schema_field!(limits_schema, LIMITS_SCHEMA);
schema_field!(planned_schema, PLANNED_SCHEMA);
schema_field!(report_schema, REPORT_SCHEMA);
schema_field!(tolerances_schema, TOLERANCES_SCHEMA);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MachineConfig {
    #[serde(deserialize_with = "machine_schema")]
    pub schema: String,
    pub work_offsets: BTreeMap<String, Xyz>,
    pub tools: BTreeMap<u32, Tool>,
    /// Signed cutter diameter changes in millimetres, keyed by G41/G42 D.
    /// A missing entry is zero wear. Nominal tool diameters are kept in tools.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub wear_diameters_mm: BTreeMap<u32, f64>,
    pub g28: Xyz,
    pub g30: Xyz,
    pub rapid_rate_mm_min: f64,
    pub block_delete: bool,
    pub initial_machine_xyz: Xyz,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotary_a: Option<RotaryAxis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotary_b: Option<RotaryAxis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotary_c: Option<RotaryAxis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp: Option<TcpCodes>,
    /// Controller-defined TCP remaps, in engage/disengage order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp_m: Option<[u16; 2]>,
    /// Permit stationary-rotary canned cycles in TCP mode.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tcp_cycles: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_tool: Option<u32>,
    /// Assumed machine positions at the end of controller-managed M6s,
    /// keyed by the one-based physical line containing M6.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_change_xyz_by_line: BTreeMap<usize, Xyz>,
    /// In nominal CAM readback these specific G28 Z retracts belong to the
    /// controller-managed tool-change route, whose endpoint is modeled at M6.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub tool_change_retract_lines: BTreeSet<usize>,
    /// In-process CAM replay supplies the lowered intent of each physical
    /// line, starting at line 1. With this evidence, comments cannot change
    /// cutting or wear semantics. Include it in stretch keys, but never
    /// accept an override from an external machine profile.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub motion_intent: Option<Vec<Option<MoveSemantic>>>,
}

impl Default for MachineConfig {
    fn default() -> Self {
        Self {
            schema: MACHINE_SCHEMA.into(),
            work_offsets: BTreeMap::new(),
            tools: BTreeMap::new(),
            wear_diameters_mm: BTreeMap::new(),
            g28: [0.0; 3],
            g30: [0.0; 3],
            rapid_rate_mm_min: 3000.0,
            block_delete: false,
            initial_machine_xyz: [0.0; 3],
            rotary_a: None,
            rotary_b: None,
            rotary_c: None,
            tcp: None,
            tcp_m: None,
            tcp_cycles: false,
            initial_tool: None,
            tool_change_xyz_by_line: BTreeMap::new(),
            tool_change_retract_lines: BTreeSet::new(),
            motion_intent: None,
        }
    }
}

impl MachineConfig {
    pub fn rotary_axes(&self) -> [Option<&RotaryAxis>; 3] {
        [
            self.rotary_a.as_ref(),
            self.rotary_b.as_ref(),
            self.rotary_c.as_ref(),
        ]
    }

    pub(crate) fn validation_error(&self) -> Option<String> {
        if self.schema != MACHINE_SCHEMA {
            return Some(format!("Expected machine schema {MACHINE_SCHEMA}."));
        }
        if !self.rapid_rate_mm_min.is_finite() || self.rapid_rate_mm_min <= 0.0 {
            return Some("Machine rapid rate must be finite and positive.".into());
        }
        if let Some([on, off]) = self.tcp_m
            && (on == off
                || ![on, off]
                    .into_iter()
                    .all(|code| (100..=999).contains(&code)))
        {
            return Some("TCP remaps need distinct M100 through M999 codes.".into());
        }
        let coordinates = self
            .work_offsets
            .values()
            .chain(self.tool_change_xyz_by_line.values())
            .chain([&self.g28, &self.g30, &self.initial_machine_xyz]);
        if !coordinates
            .flatten()
            .all(|coordinate| coordinate.is_finite())
        {
            return Some("Machine positions and work offsets must be finite.".into());
        }
        for name in self.work_offsets.keys() {
            if !valid_work_offset(name) {
                return Some(format!("{name} is not a supported work offset."));
            }
        }
        for (axis, name) in self.rotary_axes().into_iter().zip(['A', 'B', 'C']) {
            let Some(a) = axis else { continue };
            if !a.initial_deg.is_finite()
                || !a.rapid_rate_deg_min.is_finite()
                || a.rapid_rate_deg_min <= 0.0
                || [a.g28, a.g30]
                    .into_iter()
                    .flatten()
                    .any(|angle| !angle.is_finite())
                || a.work_offsets
                    .iter()
                    .any(|(name, value)| !valid_work_offset(name) || !value.is_finite())
            {
                return Some(format!(
                    "{name} needs finite positions, valid WCS names and a positive rapid rate."
                ));
            }
        }
        for (number, tool) in &self.tools {
            if !tool.length_mm.is_finite()
                || !tool.diameter_mm.is_finite()
                || tool.diameter_mm < 0.0
            {
                return Some(format!(
                    "Tool {number} needs a finite length and nonnegative diameter."
                ));
            }
        }
        for (register, diameter) in &self.wear_diameters_mm {
            if *register == 0 || !diameter.is_finite() {
                return Some(
                    "Wear registers need positive tool numbers and finite diameter changes.".into(),
                );
            }
        }
        if self.initial_tool.is_some_and(|tool| {
            tool == 0 || (!self.tools.is_empty() && !self.tools.contains_key(&tool))
        }) {
            return Some("The initial tool must be a known positive tool number.".into());
        }
        if self.tool_change_xyz_by_line.contains_key(&0) {
            return Some("Tool-change positions must name one-based source lines.".into());
        }
        if self.tool_change_retract_lines.contains(&0) {
            return Some("Tool-change retracts must name one-based source lines.".into());
        }
        None
    }
}

/// Modal TCP G words encoded as tenths (G43.4 is 434).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TcpCodes {
    pub on: Vec<u16>,
    pub off: Vec<u16>,
}

impl Default for TcpCodes {
    fn default() -> Self {
        Self {
            on: vec![434, 435],
            off: vec![490],
        }
    }
}

fn valid_work_offset(name: &str) -> bool {
    matches!(
        name,
        "G54" | "G55" | "G56" | "G57" | "G58" | "G59" | "G59.1" | "G59.2" | "G59.3"
    )
}

/// A rotary axis with degree units in either G20 or G21.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RotaryAxis {
    pub initial_deg: f64,
    pub rapid_rate_deg_min: f64,
    /// Addresses wrap modulo 360; each turn is read as its sign and the
    /// shorter way agree.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wrapped: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub work_offsets: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g28: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g30: Option<f64>,
}

impl Default for RotaryAxis {
    fn default() -> Self {
        Self {
            initial_deg: 0.0,
            rapid_rate_deg_min: 360.0,
            wrapped: false,
            work_offsets: BTreeMap::new(),
            g28: None,
            g30: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub length_mm: f64,
    pub diameter_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    #[serde(deserialize_with = "limits_schema")]
    pub schema: String,
    pub travel_min: Option<Xyz>,
    pub travel_max: Option<Xyz>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a_min_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a_max_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b_min_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b_max_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_min_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_max_deg: Option<f64>,
    pub rpm_min: Option<f64>,
    pub rpm_max: Option<f64>,
    pub max_feed_mm_min: Option<f64>,
    pub max_plunge_feed_mm_min: Option<f64>,
    pub allowed_tools: Option<Vec<u32>>,
    pub require_coolant_while_cutting: bool,
    pub safe_z_mm: Option<f64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            schema: LIMITS_SCHEMA.into(),
            travel_min: None,
            travel_max: None,
            a_min_deg: None,
            a_max_deg: None,
            b_min_deg: None,
            b_max_deg: None,
            c_min_deg: None,
            c_max_deg: None,
            rpm_min: None,
            rpm_max: None,
            max_feed_mm_min: None,
            max_plunge_feed_mm_min: None,
            allowed_tools: None,
            require_coolant_while_cutting: false,
            safe_z_mm: None,
        }
    }
}

impl Limits {
    pub fn rotary_bounds(&self) -> [(Option<f64>, Option<f64>); 3] {
        [
            (self.a_min_deg, self.a_max_deg),
            (self.b_min_deg, self.b_max_deg),
            (self.c_min_deg, self.c_max_deg),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tolerances {
    #[serde(deserialize_with = "tolerances_schema")]
    pub schema: String,
    pub position_mm: f64,
    #[serde(skip_serializing_if = "is_default_rotary_tolerance")]
    pub rotary_deg: f64,
    pub chord_mm: f64,
    pub feed_percent: f64,
    pub rpm_percent: f64,
    pub safe_z_mm: Option<f64>,
}

impl Default for Tolerances {
    fn default() -> Self {
        Self {
            schema: TOLERANCES_SCHEMA.into(),
            position_mm: 0.01,
            rotary_deg: 0.01,
            chord_mm: 0.05,
            feed_percent: 1.0,
            rpm_percent: 1.0,
            safe_z_mm: None,
        }
    }
}

fn is_default_rotary_tolerance(value: &f64) -> bool {
    *value == 0.01
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InterpretedProgram {
    pub segments: Vec<Segment>,
    pub events: Vec<Event>,
    pub diagnostics: Vec<Finding>,
    pub totals: Totals,
    pub program_ended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: SegmentKind,
    pub start_work: Xyz,
    pub end_work: Xyz,
    pub start_machine: Xyz,
    pub end_machine: Xyz,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start_a: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub end_a: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start_machine_a: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub end_machine_a: f64,
    #[serde(default, skip_serializing_if = "is_zero_bc")]
    pub start_bc: [f64; 2],
    #[serde(default, skip_serializing_if = "is_zero_bc")]
    pub end_bc: [f64; 2],
    #[serde(default, skip_serializing_if = "is_zero_bc")]
    pub start_machine_bc: [f64; 2],
    #[serde(default, skip_serializing_if = "is_zero_bc")]
    pub end_machine_bc: [f64; 2],
    /// TCP work endpoints and arc centers are in the part frame. TCP machine
    /// XYZ values are nominal offset bookkeeping until resolved by kinematics.
    #[serde(default, skip_serializing_if = "Interpolation::is_joint")]
    pub interpolation: Interpolation,
    /// Normalized G43.5 IJK tool axis in the part frame, when programmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_axis: Option<Xyz>,
    /// Optional CAM annotation supplied by a source comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<MoveSemantic>,
    /// G41/G42/G40 transition on this move, including when wear is zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compensation: Option<CutterCompensation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc: Option<Arc>,
    /// Cubic requested by a G5 feed block, in millimetres in the work frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spline: Option<Cubic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed_mm_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_deg_min: Option<f64>,
    /// The commanded G93 F word in reciprocal minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_time: Option<f64>,
    /// G95 feed in mm/rev, or deg/rev for a pure rotary block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_per_rev: Option<f64>,
    pub spindle_rpm: f64,
    pub spindle_direction: SpindleDirection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_length_offset: Option<ToolLengthOffset>,
    pub work_offset: String,
    pub coolant: Coolant,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_motion: Option<CycleMotion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dwell_seconds: Option<f64>,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn is_zero_bc(value: &[f64; 2]) -> bool {
    *value == [0.0; 2]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interpolation {
    #[default]
    Joint,
    Tcp,
}

impl Interpolation {
    pub fn is_joint(&self) -> bool {
        *self == Self::Joint
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveSemantic {
    Rapid,
    Lead,
    Plunge,
    Ramp,
    Cut,
    Link,
    Retract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "side", rename_all = "snake_case")]
pub enum CutterCompensation {
    Left { register: u32 },
    Right { register: u32 },
    Off,
}

impl MoveSemantic {
    pub fn is_non_cutting(self) -> bool {
        matches!(self, Self::Rapid | Self::Link | Self::Retract)
    }
}

impl Segment {
    /// Minimum and maximum work-coordinate Z along an interpreted move, in mm.
    ///
    /// Panics if a non-XY arc lacks valid work-coordinate geometry.
    pub fn work_z_range(&self) -> (f64, f64) {
        const Z: usize = 2;
        if let Some(spline) = &self.spline {
            let ((min, _), (max, _)) = spline.range(Z);
            return (min, max);
        }
        if let Some(arc) = &self.arc
            && arc.plane != Plane::Xy
        {
            let path = ArcPath::new(
                self.start_work,
                self.end_work,
                arc.center_work,
                arc.plane,
                arc.sweep_radians.is_sign_negative(),
                arc.turns,
            )
            .expect("interpreted arc must have valid work-coordinate geometry");
            let bounds = path.bounds();
            return (bounds.min[Z][Z], bounds.max[Z][Z]);
        }
        // Z is linear for straight moves and axial on XY arcs, including helices.
        let start = self.start_work[Z];
        let end = self.end_work[Z];
        (start.min(end), start.max(end))
    }

    pub fn start_rotary(&self) -> Xyz {
        [self.start_a, self.start_bc[0], self.start_bc[1]]
    }

    pub fn end_rotary(&self) -> Xyz {
        [self.end_a, self.end_bc[0], self.end_bc[1]]
    }

    pub fn start_machine_rotary(&self) -> Xyz {
        [
            self.start_machine_a,
            self.start_machine_bc[0],
            self.start_machine_bc[1],
        ]
    }

    pub fn end_machine_rotary(&self) -> Xyz {
        [
            self.end_machine_a,
            self.end_machine_bc[0],
            self.end_machine_bc[1],
        ]
    }

    pub fn is_rapid(&self) -> bool {
        self.kind == SegmentKind::Rapid || self.cycle_motion == Some(CycleMotion::Rapid)
    }

    pub fn is_feed(&self) -> bool {
        matches!(
            self.kind,
            SegmentKind::Feed | SegmentKind::ArcCw | SegmentKind::ArcCcw
        ) || self.cycle_motion == Some(CycleMotion::Feed)
    }

    pub fn is_dwell(&self) -> bool {
        self.kind == SegmentKind::Dwell || self.cycle_motion == Some(CycleMotion::Dwell)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    Rapid,
    Feed,
    ArcCw,
    ArcCcw,
    Dwell,
    #[serde(rename = "cycle-derived")]
    CycleDerived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleMotion {
    Rapid,
    Feed,
    Dwell,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arc {
    pub center_work: Xyz,
    pub center_machine: Xyz,
    pub plane: Plane,
    pub turns: u32,
    /// Total sweep, including extra turns, negative for G2 and positive for G3.
    pub sweep_radians: f64,
}

/// A clamped, unit-weight cubic B-spline with one knot interval (cubic Bézier).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cubic {
    /// Start, first and second interior controls, and end.
    pub controls_work: [Xyz; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plane {
    Xy,
    Zx,
    Yz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArcDirection {
    Cw,
    Ccw,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpindleDirection {
    #[default]
    Off,
    Cw,
    Ccw,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coolant {
    pub mist: bool,
    pub flood: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolLengthOffset {
    pub h: u32,
    pub length_mm: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub kind: EventKind,
    pub line: usize,
    pub before_segment: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_rpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_direction: Option<SpindleDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coolant: Option<Coolant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_length_offset: Option<ToolLengthOffset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_tolerance_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub naive_cam_tolerance_mm: Option<f64>,
}

impl Event {
    /// Cartesian displacement allowance of the explicit path-control command.
    /// Infinity denotes G64 without a usable P bound. Positive Q also spends
    /// tolerance on replacing a run of near-collinear feed lines.
    pub fn blend_deviation_mm(&self) -> f64 {
        if self.kind != EventKind::PathControl || self.code.as_deref() != Some("G64") {
            return 0.0;
        }
        match self.path_tolerance_mm {
            Some(path) if path > 0.0 => path + self.naive_cam_tolerance_mm.unwrap_or(path),
            _ => f64::INFINITY,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    #[default]
    Message,
    ToolChange,
    SpindleChange,
    CoolantChange,
    WorkOffsetChange,
    ToolLengthOffsetChange,
    TcpModeChange,
    ProgramStop,
    ProgramEnd,
    PathControl,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub by_tool: Vec<ToolTotals>,
    pub estimated_seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotary_a: Option<RotaryTotals>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotary_b: Option<RotaryTotals>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotary_c: Option<RotaryTotals>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RotaryTotals {
    pub start_machine_deg: f64,
    pub end_machine_deg: f64,
    pub net_turns: f64,
    pub travel_deg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolTotals {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<u32>,
    pub rapid_mm: f64,
    pub feed_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xyz: Option<Xyz>,
    pub message: String,
}

fn default_work_offset() -> String {
    "G54".into()
}

fn one_turn() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedProgram {
    #[serde(deserialize_with = "planned_schema")]
    pub schema: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_work: Option<Xyz>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_a: Option<f64>,
    #[serde(default, skip_serializing_if = "is_zero_bc")]
    pub start_bc: [f64; 2],
    #[serde(default = "default_work_offset")]
    pub work_offset: String,
    pub motions: Vec<PlannedMotion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_changes: Vec<PlannedToolChange>,
}

impl Default for PlannedProgram {
    fn default() -> Self {
        Self {
            schema: PLANNED_SCHEMA.into(),
            start_work: None,
            start_a: None,
            start_bc: [0.; 2],
            work_offset: default_work_offset(),
            motions: Vec::new(),
            tool_changes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedMotion {
    pub kind: PlannedKind,
    /// Start XYZ in the current interpolation frame after a planned TCP toggle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Xyz>,
    pub end: Xyz,
    /// Unwrapped A endpoint in degrees, or an unchanged A value when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_bc: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Interpolation::is_joint")]
    pub interpolation: Interpolation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<Xyz>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<Plane>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<ArcDirection>,
    /// Commanded cubic for `PlannedKind::Spline`, in the plan's interpolation frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spline: Option<Cubic>,
    #[serde(default = "one_turn")]
    pub turns: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed_mm_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_deg_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverse_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_per_rev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<String>,
}

impl PlannedMotion {
    pub fn end_rotary(&self, start: Xyz) -> Xyz {
        let [b, c] = self.end_bc.unwrap_or([start[1], start[2]]);
        [self.end_a.unwrap_or(start[0]), b, c]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannedKind {
    Rapid,
    Feed,
    Arc,
    Spline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannedToolChange {
    pub before_motion: usize,
    pub tool: u32,
    /// Work position when the controller has completed its tool-change route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_after_work: Option<Xyz>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub matches: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_divergence: Option<Divergence>,
    pub max_deviation_mm: f64,
    pub unmatched_planned: usize,
    pub unmatched_interpreted: usize,
    pub operations: BTreeMap<String, OperationStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Divergence {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_motion: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xyz: Option<Xyz>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    Matched,
    Diverged,
    Unmatched,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    #[serde(deserialize_with = "report_schema")]
    pub schema: String,
    pub program: InterpretedProgram,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings: Option<Vec<Finding>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
}

impl Report {
    pub fn new(program: InterpretedProgram) -> Self {
        Self {
            schema: REPORT_SCHEMA.into(),
            program,
            findings: None,
            comparison: None,
        }
    }

    pub fn has_errors(&self) -> bool {
        self.findings
            .as_deref()
            .unwrap_or(&self.program.diagnostics)
            .iter()
            .any(|finding| finding.severity == Severity::Error)
            || self
                .comparison
                .as_ref()
                .is_some_and(|result| !result.matches)
    }
}
