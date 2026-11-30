//! Postprocessor interface for checked CAM programs.

use camlib::motion::{Event, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};

mod numbers;
mod options;

pub use linuxcnc::{LinuxCncPrecision, verification_source as linuxcnc_verification_source};
pub use options::{PathMode, PostCoolant, PostOptions, ToolChangePolicy, WorkOffset};

/// Machine limits shared by the planner and post. Travel, when supplied, is
/// nominal tool-tip span in each axis.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Machine {
    pub decimals: usize,
    #[serde(default = "millimetres")]
    pub output_units: String,
    pub max_feed_mm_min: f64,
    pub max_spindle_rpm: f64,
    #[serde(default)]
    pub min_spindle_rpm: f64,
    pub travel_mm: Option<Vec3>,
    #[serde(default = "enabled")]
    pub tool_changes: bool,
    #[serde(default = "enabled")]
    pub flood: bool,
    #[serde(default = "enabled")]
    pub mist: bool,
    #[serde(default)]
    pub planes: Vec<String>,
    #[serde(default = "enabled")]
    pub arcs: bool,
    #[serde(default = "enabled")]
    pub helices: bool,
    pub max_sweep_rad: Option<f64>,
    pub max_tool_number: Option<u32>,
    pub max_length_register: Option<u32>,
    /// A synchronized spindle with encoder and LinuxCNC G33.1 configured.
    #[serde(default)]
    pub rigid_tapping: bool,
    /// The controller permits the selected post's floating-holder tapping cycle.
    #[serde(default = "enabled")]
    pub floating_tapping: bool,
    #[serde(default = "default_tolerance")]
    pub tolerance_mm: f64,
}

fn enabled() -> bool {
    true
}

fn millimetres() -> String {
    "mm".into()
}

fn default_tolerance() -> f64 {
    0.01
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            decimals: 4,
            output_units: millimetres(),
            max_feed_mm_min: 5000.,
            max_spindle_rpm: 24000.,
            min_spindle_rpm: 0.,
            travel_mm: None,
            tool_changes: true,
            flood: true,
            mist: true,
            planes: Vec::new(),
            arcs: true,
            helices: true,
            max_sweep_rad: None,
            max_tool_number: None,
            max_length_register: None,
            rigid_tapping: false,
            floating_tapping: true,
            tolerance_mm: default_tolerance(),
        }
    }
}

impl Machine {
    pub fn validate(&self) -> Result<(), String> {
        if !self.max_feed_mm_min.is_finite()
            || self.max_feed_mm_min <= 0.
            || !self.max_spindle_rpm.is_finite()
            || self.max_spindle_rpm <= 0.
        {
            return Err("machine feed and spindle limits must be finite and positive".into());
        }
        if !self.min_spindle_rpm.is_finite()
            || !(0. ..=self.max_spindle_rpm).contains(&self.min_spindle_rpm)
        {
            return Err("invalid minimum running spindle speed".into());
        }
        if !(2..=9).contains(&self.decimals)
            || !self.tolerance_mm.is_finite()
            || !(1e-9..=0.1).contains(&self.tolerance_mm)
        {
            return Err("unsupported post decimal precision or readback tolerance".into());
        }
        if self.output_units != "mm" {
            return Err("post units must be mm".into());
        }
        if self
            .planes
            .iter()
            .any(|plane| !matches!(plane.as_str(), "xy" | "xz" | "yz"))
        {
            return Err("unsupported circular plane".into());
        }
        if self
            .max_sweep_rad
            .is_some_and(|sweep| !sweep.is_finite() || sweep <= 0.)
        {
            return Err("maximum arc sweep must be finite and positive".into());
        }
        if self.max_tool_number == Some(0) || self.max_length_register == Some(0) {
            return Err("T/H limits must be positive".into());
        }
        if self
            .travel_mm
            .is_some_and(|travel| travel.iter().any(|n| !n.is_finite() || *n <= 0.))
        {
            return Err("axis travel spans must be finite and positive".into());
        }
        Ok(())
    }
}

/// A setup's ordered machine events after geometric planning and simulation.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Program {
    pub initial_position_mm: Vec3,
    pub machine: Machine,
    /// Passive human-readable metadata for this planned setup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_comments: Vec<String>,
    pub events: Vec<Event>,
    pub operations: Vec<OperationRange>,
    /// Native force-scheduled operations use LinuxCNC exact path control.
    /// Only the planner installs this runtime policy after evaluating the operation.
    #[serde(skip)]
    pub force_limited: std::collections::HashSet<String>,
    /// Every motion here establishes stock for a force schedule in a later setup.
    #[serde(skip)]
    pub force_stock_prefix: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operation_names: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_comments: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OperationRange {
    pub id: String,
    /// Number of motions completed before this operation.
    pub start: u64,
    /// Number of motions completed through this operation.
    pub end: u64,
}

#[derive(Debug, Serialize)]
pub struct PostedProgram {
    pub text: String,
    pub warnings: Vec<String>,
    pub checks: PostChecks,
    /// Physical line range for each planned motion, including lowered arcs.
    #[serde(skip)]
    pub motion_lines: Vec<MotionLines>,
    /// Physical source line for the operation's display comment, when enabled.
    #[serde(skip)]
    pub operation_lines: std::collections::BTreeMap<String, usize>,
    #[serde(skip)]
    pub tool_changes: Vec<ToolChangeLine>,
    pub tool_assignments: Vec<PostedToolAssignment>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostedToolAssignment {
    pub number: u32,
    pub length_register: u32,
    pub before_motion: usize,
    pub changes_tool: bool,
}

#[derive(Debug)]
pub struct MotionLines {
    pub first: usize,
    pub last: usize,
    /// Every block is linear and its formatted coordinates leave the position unchanged.
    pub stationary: bool,
}

#[derive(Debug)]
pub struct ToolChangeLine {
    pub line: usize,
    pub before_motion: usize,
    pub number: u32,
    /// One-based physical line of the controller-managed G28 retract.
    pub retract_line: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct PostChecks {
    pub motions: u64,
    pub readback_blocks: u64,
    pub verified_segments: usize,
    pub linearized_arcs: u64,
    pub tolerance_mm: f64,
    pub nominal_span_mm: Vec3,
}

#[derive(Debug, Serialize)]
pub struct PostError {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub message: String,
}

impl From<String> for PostError {
    fn from(message: String) -> Self {
        Self {
            operation: None,
            message,
        }
    }
}

impl fmt::Display for PostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(operation) = &self.operation {
            write!(f, "{operation}: ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for PostError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TappingMode {
    Rigid,
    FloatingHolder,
}

pub trait Postprocessor: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn file_extension(&self) -> &'static str;
    fn options_schema(&self) -> Value;
    fn supports_tapping(&self, _mode: TappingMode) -> bool {
        false
    }
    fn tapping_mode(&self, machine: &Machine) -> Option<TappingMode> {
        let mode = if machine.rigid_tapping {
            TappingMode::Rigid
        } else if machine.floating_tapping {
            TappingMode::FloatingHolder
        } else {
            return None;
        };
        self.supports_tapping(mode).then_some(mode)
    }
    fn post(&self, program: &Program, options: &PostOptions) -> Result<PostedProgram, PostError>;
}

macro_rules! posts {
    ($($module:ident::$post:ident),+ $(,)?) => {
        $(mod $module;)+

        pub fn registry() -> Vec<Box<dyn Postprocessor>> {
            vec![$(Box::new($module::$post)),+]
        }
    };
}

posts! {
    linuxcnc::LinuxCnc,
}

pub fn lookup(id: &str) -> Option<Box<dyn Postprocessor>> {
    registry().into_iter().find(|post| post.id() == id)
}
