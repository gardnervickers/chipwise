//! TCP dialect capabilities and controller-specific block rendering.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};

use chipwise_gcode::contract::Plane;
use chipwise_kinematics::MachineModel;
use chipwise_toolpath::{CoolantMode, CycleKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Serialization of the commanded tool orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Write physical, unwrapped rotary joint coordinates.
    #[default]
    Angles,
    /// Write a unit tool vector in the work frame and let the control choose joints.
    Vector,
}

/// Policy for a requested TCP feed above a configured joint velocity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedLimit {
    /// Keep the requested feed and record joint velocity warnings.
    Warn,
    /// Reduce the emitted feed to fit all joint velocity limits.
    #[default]
    Clamp,
}

/// An operation the controller's corner rounding was not checked for.
#[derive(Clone, Debug, PartialEq)]
pub struct UncheckedBlend {
    /// Canonical operation.
    pub operation: String,
    /// Start of the first move that could not be shown clear, in the part
    /// frame, when one was checked.
    pub at: Option<[f64; 3]>,
    /// Why, as a plain clause.
    pub reason: String,
}

/// Settings common to the built-in TCP dialects.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// Path control override. With no override the caller or dialect selects it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_mode: Option<crate::PathMode>,
    /// Upper bound for the budgeted LinuxCNC G64 P value, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blend_tolerance_mm: Option<f64>,
    /// Canonical operations requiring exact path, supplied by the CAM caller.
    #[serde(skip)]
    pub exact_operations: BTreeSet<String>,
    /// Additional per-operation blend caps from the CAM tolerance stack.
    #[serde(skip)]
    pub operation_blend_caps_mm: BTreeMap<String, f64>,
    /// Operations whose controller-rounded corners the CAM caller could not
    /// show clear of the part and stock, when the post sets no path mode.
    #[serde(skip)]
    pub unchecked_blends: Vec<UncheckedBlend>,
    /// Orientation encoding, when supported by the dialect.
    pub orientation: Orientation,
    /// Joint velocity policy for TCP blocks.
    pub feed_limit: FeedLimit,
    /// XYZ and IJK centre decimal places. The dialect supplies the default.
    pub linear_decimals: Option<usize>,
    /// Optional override for LinuxCNC's TCP-engage remap.
    pub tcp_on_m: Option<u16>,
    /// Optional override for LinuxCNC's TCP-disengage remap.
    pub tcp_off_m: Option<u16>,
    /// Request a controller-configured G28 Z tool-change retract.
    pub g28: bool,
    /// Allow native spline output where the dialect and setup support it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub native_splines: bool,
    /// The installed LinuxCNC controller maps M7 to air blast. Set by the job configuration.
    #[serde(skip)]
    pub air_via_m7: bool,
    /// Optional extension settings interpreted by an external dialect.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub controller: BTreeMap<String, Value>,
}

/// How the controller separates tool length from TCP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// The G word takes H itself. Its cancellation clears tool length.
    LengthG {
        /// G code encoded in tenths.
        on: u16,
        /// Cancellation G code encoded in tenths.
        off: u16,
    },
    /// G43 applies H before the remapped M-code engages TCP.
    SeparateM {
        /// TCP engage M-code.
        on: u16,
        /// TCP disengage M-code, followed by G49 at a tool change.
        off: u16,
    },
    /// The controller has no tool-centre-point control. The post applies
    /// the machine's kinematics itself and writes the linear axes in the
    /// machine-aligned work frame, with G43 for tool length. Only for a
    /// machine with one rotary.
    Pivot,
}

/// Degree distance used for a pure-angular G94 command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngularFeed {
    /// Feed in the ABC Euclidean coordinate system, in degrees per minute.
    Euclidean,
    /// The dialect cannot time a fed pure-angular command.
    Unsupported,
}

/// Capabilities and common blocks consumed by the TCP core.
#[derive(Clone, Copy, Debug)]
pub struct Descriptor {
    /// Legal rotary addresses, in uppercase.
    pub rotary_letters: &'static [u8],
    /// Maximum installed rotary count.
    pub max_rotaries: usize,
    /// Default XYZ decimal places.
    pub linear_decimals: usize,
    /// Minimum decimal places for physical angles.
    pub rotary_decimals: usize,
    /// Feed in mm or degrees per minute, including converted feeds.
    pub feed_decimals: usize,
    /// Accepts G95 feed per revolution on non-cycle motion.
    pub per_rev: bool,
    /// Pure rotary feed semantics.
    pub angular_feed: AngularFeed,
    /// Principal arc planes supported while TCP is active.
    pub tcp_arc_planes: &'static [Plane],
    /// Principal cycle planes supported while TCP is active.
    pub tcp_cycle_planes: &'static [Plane],
    /// Canned-cycle support, including for XYZ programs.
    pub cycles: &'static [CycleKind],
    /// Support for vertical G33.1 tapping with TCP inactive.
    pub synchronized_z_tap: bool,
    /// Maximum printed bytes per physical line.
    pub max_line_bytes: usize,
    /// Blocks after the program comments and before the work offset.
    pub start: &'static [&'static str],
    /// Terminal blocks after TCP cancellation.
    pub end: &'static [&'static str],
}

const PLANES: &[Plane] = &[Plane::Xy, Plane::Zx, Plane::Yz];
const CYCLES: &[CycleKind] = &[
    CycleKind::Drill,
    CycleKind::Dwell,
    CycleKind::Peck,
    CycleKind::ChipBreak,
    CycleKind::Bore,
    CycleKind::BoreDwell,
    CycleKind::RigidTap,
];
const ISO: Descriptor = Descriptor {
    rotary_letters: b"ABC",
    max_rotaries: 2,
    linear_decimals: 4,
    rotary_decimals: 4,
    feed_decimals: 6,
    per_rev: true,
    angular_feed: AngularFeed::Euclidean,
    tcp_arc_planes: PLANES,
    tcp_cycle_planes: PLANES,
    cycles: CYCLES,
    synchronized_z_tap: false,
    max_line_bytes: 240,
    start: &["G21 G90 G94 G17 G91.1 G40 G80 G97"],
    end: &["M2"],
};

/// A TCP dialect backed by the common RS274 readback grammar.
pub trait Dialect: Send + Sync {
    /// Stable programmatic identifier.
    fn id(&self) -> &'static str;
    /// Human-readable controller name.
    fn display_name(&self) -> &'static str;
    /// JSON Schema for the dialect options.
    fn options_schema(&self) -> Value;
    /// NC file extension, without a dot.
    fn file_extension(&self) -> &'static str {
        "ngc"
    }
    /// Capabilities and fixed blocks.
    fn descriptor(&self) -> Descriptor;
    /// Coolant block this dialect can emit and verify as an RS274 coolant event.
    fn coolant_code(&self, mode: CoolantMode, _options: &Options) -> Option<&'static str> {
        rs274_coolant_code(mode, CoolantMode::Mist)
    }
    /// Accepts LinuxCNC's guarded G41/G42 with a tool-number D register.
    fn supports_wear_compensation(&self) -> bool {
        false
    }
    /// Accepts LinuxCNC-style G5 cubic spline interpolation on fixed XYZ in G17.
    fn supports_xy_cubic_splines(&self) -> bool {
        false
    }
    /// Select and validate the controller's TCP switches.
    fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String>;
    /// The same controller's post without TCP, which does the pivot
    /// arithmetic itself. `None` for a post that is already one, or for a
    /// controller with no such post.
    fn without_tcp(&self) -> Option<&'static str> {
        None
    }
}

fn rs274_coolant_code(mode: CoolantMode, m7_mode: CoolantMode) -> Option<&'static str> {
    match mode {
        CoolantMode::Off => Some("M9"),
        CoolantMode::Flood => Some("M8"),
        _ if mode == m7_mode => Some("M7"),
        _ => None,
    }
}

struct Iso;
struct LinuxCnc;

fn schema(vector: bool, remap: bool) -> Value {
    let orientation = if vector {
        vec!["angles", "vector"]
    } else {
        vec!["angles"]
    };
    let mut schema = json!({
        "type": "object", "additionalProperties": false,
        "properties": {
            "orientation": {"enum": orientation, "default": "angles"},
            "feed_limit": {"enum": ["warn", "clamp"], "default": "clamp"},
            "linear_decimals": {"type": "integer", "minimum": 0, "maximum": 9, "default": 4},
            "g28": {"type": "boolean", "default": false}
        }
    });
    if remap {
        schema["properties"]["path_mode"] =
            json!({"enum": ["blend", "exact", "off"], "default": "off"});
        schema["properties"]["blend_tolerance_mm"] =
            json!({"type": "number", "exclusiveMinimum": 0, "maximum": 1000000, "default": 0.01});
        schema["properties"]["native_splines"] = json!({"type": "boolean", "default": false});
        for (key, code) in [("tcp_on_m", 428), ("tcp_off_m", 429)] {
            schema["properties"][key] =
                json!({"type": "integer", "minimum": 100, "maximum": 999, "default": code});
        }
    }
    schema
}

impl Dialect for Iso {
    fn id(&self) -> &'static str {
        "iso-tcp"
    }
    fn display_name(&self) -> &'static str {
        "Generic ISO"
    }
    fn options_schema(&self) -> Value {
        schema(true, false)
    }
    fn descriptor(&self) -> Descriptor {
        ISO
    }
    fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
        if !options.controller.is_empty() {
            return Err("ISO TCP does not define additional controller options".into());
        }
        if options.tcp_on_m.is_some() || options.tcp_off_m.is_some() {
            return Err("ISO TCP expects G-code switches".into());
        }
        // The profile names the tool-length word that engages TCP: G43.4
        // or another controller's, such as G234. G43.5 is the vector form.
        if !machine.has_tcp() {
            return Err(no_tcp(machine, "ISO"));
        }
        let (on, off) = machine.tcp().block_codes()?;
        let on = match options.orientation {
            Orientation::Angles => on.into_iter().find(|&code| code != 435),
            Orientation::Vector => on.into_iter().find(|&code| code == 435),
        };
        let Some(on) = on else {
            let word = match options.orientation {
                Orientation::Angles => "a TCP word such as G43.4 or G234",
                Orientation::Vector => "G43.5",
            };
            return Err(format!("Profile must declare {word} and G49 for ISO TCP"));
        };
        if !off.contains(&490) {
            return Err("Profile must declare G49 to cancel ISO TCP".into());
        }
        Ok(Switch::LengthG { on, off: 490 })
    }
    fn without_tcp(&self) -> Option<&'static str> {
        Some(IsoPivot.id())
    }
}

impl Dialect for LinuxCnc {
    fn id(&self) -> &'static str {
        "linuxcnc-tcp"
    }
    fn display_name(&self) -> &'static str {
        "LinuxCNC"
    }
    fn options_schema(&self) -> Value {
        schema(false, true)
    }
    fn descriptor(&self) -> Descriptor {
        Descriptor {
            cycles: &CYCLES[..6],
            synchronized_z_tap: true,
            ..ISO
        }
    }
    fn supports_wear_compensation(&self) -> bool {
        true
    }
    fn coolant_code(&self, mode: CoolantMode, options: &Options) -> Option<&'static str> {
        let m7_mode = if options.air_via_m7 {
            CoolantMode::Air
        } else {
            CoolantMode::Mist
        };
        rs274_coolant_code(mode, m7_mode)
    }
    fn supports_xy_cubic_splines(&self) -> bool {
        true
    }
    fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
        if !options.controller.is_empty() {
            return Err("LinuxCNC TCP does not define additional controller options".into());
        }
        if options.orientation != Orientation::Angles {
            return Err("LinuxCNC switchkins requires rotary angles".into());
        }
        if !machine.has_tcp() {
            return Err(no_tcp(machine, "LinuxCNC"));
        }
        let codes = machine.tcp();
        let profile_code = |words: &[String]| {
            words.iter().find_map(|word| {
                word.strip_prefix(['M', 'm'])
                    .and_then(|number| number.parse::<u16>().ok())
            })
        };
        let on = options
            .tcp_on_m
            .or_else(|| profile_code(&codes.on))
            .unwrap_or(428);
        let off = options
            .tcp_off_m
            .or_else(|| profile_code(&codes.off))
            .unwrap_or(429);
        if on == off
            || ![on, off]
                .into_iter()
                .all(|code| (100..=999).contains(&code))
        {
            return Err("TCP remaps must be distinct M100 through M999 codes".into());
        }
        Ok(Switch::SeparateM { on, off })
    }
    fn without_tcp(&self) -> Option<&'static str> {
        Some(LinuxCncPivot.id())
    }
}

/// LinuxCNC with identity kinematics (`trivkins`) and unwrapped rotary
/// coordinates. The post does the pivot arithmetic the controller does not.
struct LinuxCncPivot;

impl Dialect for LinuxCncPivot {
    fn id(&self) -> &'static str {
        "linuxcnc-pivot"
    }
    fn display_name(&self) -> &'static str {
        "LinuxCNC without TCP (pivot math)"
    }
    fn options_schema(&self) -> Value {
        schema(false, false)
    }
    fn descriptor(&self) -> Descriptor {
        LinuxCnc.descriptor()
    }
    fn supports_wear_compensation(&self) -> bool {
        true
    }
    fn coolant_code(&self, mode: CoolantMode, options: &Options) -> Option<&'static str> {
        LinuxCnc.coolant_code(mode, options)
    }
    fn supports_xy_cubic_splines(&self) -> bool {
        true
    }
    fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
        pivot_switch(machine, options, "LinuxCNC")
    }
}

/// Generic ISO with identity kinematics: the post does the pivot
/// arithmetic, writes unwrapped rotary angles and times turning blocks in
/// inverse time, and applies tool length with G43.
struct IsoPivot;

impl Dialect for IsoPivot {
    fn id(&self) -> &'static str {
        "iso-pivot"
    }
    fn display_name(&self) -> &'static str {
        "Generic ISO without TCP (pivot math)"
    }
    fn options_schema(&self) -> Value {
        schema(false, false)
    }
    fn descriptor(&self) -> Descriptor {
        ISO
    }
    fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
        pivot_switch(machine, options, "ISO")
    }
}

/// Refusal of a TCP post on a profile that declares no TCP. Only a machine
/// with one rotary has a pivot post to use instead.
fn no_tcp(machine: &MachineModel, controller: &str) -> String {
    if machine.rotaries().len() > 1 {
        format!("This machine profile declares no TCP. {FIVE_AXIS_NEEDS_TCP}")
    } else {
        format!("This machine profile declares no TCP. Use the {controller} pivot post")
    }
}

const FIVE_AXIS_NEEDS_TCP: &str =
    "Five-axis work posts only with TCP. Pivot math is for a single rotary axis";

/// Validate a pivot post's machine and options. Pivot math bridges a
/// fourth axis whose controller has no TCP. A machine with two rotaries
/// posts with TCP only.
fn pivot_switch(
    machine: &MachineModel,
    options: &Options,
    controller: &str,
) -> Result<Switch, String> {
    if machine.rotaries().len() > 1 {
        return Err(FIVE_AXIS_NEEDS_TCP.into());
    }
    if !options.controller.is_empty() {
        return Err(format!(
            "The {controller} pivot post does not define additional controller options"
        ));
    }
    if options.orientation != Orientation::Angles {
        return Err("The pivot post writes rotary angles".into());
    }
    if options.tcp_on_m.is_some() || options.tcp_off_m.is_some() {
        return Err("The pivot post does not switch TCP".into());
    }
    Ok(Switch::Pivot)
}

/// Discover the built-in posts.
pub fn registry() -> Vec<Box<dyn Dialect>> {
    vec![
        Box::new(Iso),
        Box::new(IsoPivot),
        Box::new(LinuxCnc),
        Box::new(LinuxCncPivot),
    ]
}

/// The pivot post to run in place of `dialect` on `machine`: the same
/// controller's post without TCP, when the machine has one rotary and its
/// profile declares no TCP. `None` keeps `dialect`, which then still
/// refuses a machine without TCP if it needs one. That includes every
/// machine with two rotaries, which posts with TCP only.
pub fn pivot_for(dialect: &dyn Dialect, machine: &MachineModel) -> Option<Box<dyn Dialect>> {
    if machine.has_tcp() || machine.rotaries().len() != 1 {
        return None;
    }
    dialect.without_tcp().and_then(lookup)
}

/// `options` as a pivot post run in place of a TCP post takes them: the
/// TCP switch and the controller's own options belong to the TCP post.
pub fn pivot_options(options: &Options) -> Options {
    let mut options = options.clone();
    options.tcp_on_m = None;
    options.tcp_off_m = None;
    options.controller.clear();
    options
}

/// Resolve a TCP post by stable dialect ID.
pub fn lookup(id: &str) -> Option<Box<dyn Dialect>> {
    let id = if id == "linuxcnc" { "linuxcnc-tcp" } else { id };
    registry().into_iter().find(|dialect| dialect.id() == id)
}
