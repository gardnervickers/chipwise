use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{Coolant, Error, Holder, Issue, Result, Tool};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub min_rpm: f64,
    pub max_rpm: f64,
    pub peak_torque_rpm: f64,
    pub max_feed_mm_min: f64,
    pub spindle_power_kw: f64,
    #[serde(default = "one")]
    pub power_scale: f64,
    #[serde(default = "one")]
    pub torque_scale: f64,
    #[serde(default = "one")]
    pub surface_speed_scale: f64,
    #[serde(default = "one")]
    pub chipload_scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel: Option<Travel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rapid_mm_min: Option<f64>,
    /// Optional Cartesian path jerk for cycle-time estimates, in mm/s³.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_jerk_mm_s3: Option<f64>,
    /// The path tolerance the controller blends corners with when a program
    /// sets none, as configured at controller startup: LinuxCNC's
    /// `RS274NGC_STARTUP_CODE` `G64 P`, or `unbounded` for a bare `G64`.
    /// Absent means unknown, read as LinuxCNC's own default, a bare `G64`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller_blend: Option<ControllerBlend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear_motion: Option<LinearMotion>,
    /// Declared joint names in XYZABC order. Existing profiles infer this list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub axes: Vec<String>,
    /// Kinematic application order, table then head, innermost first per side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotaries: Vec<RotaryAxis>,
    /// Legacy single-rotary field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotary: Option<RotaryAxis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp: Option<TcpCodes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_changer: Option<ToolChanger>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_taper: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tool_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tool_diameter: Option<f64>,
    /// The widest shank the spindle's collet or holder takes, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_shank_diameter: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coolant: Vec<Coolant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller: Option<String>,
    #[serde(default, alias = "rigid_tap", alias = "rigidTap")]
    pub rigid_tapping: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_post: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work_offsets: Vec<String>,
    /// Preserve calculator-specific fields while sharing one profile parser.
    #[serde(flatten)]
    pub additional_fields: BTreeMap<String, serde_yaml::Value>,
}

fn one() -> f64 {
    1.0
}

/// How far a controller may round a corner between blocks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControllerBlend {
    /// At most this many mm from the programmed corner, like `G64 P`.
    Tolerance(f64),
    /// No path tolerance, like a bare `G64`: the controller rounds corners
    /// as far as speed requires.
    Unbounded(Unbounded),
}

/// The `unbounded` keyword of [ControllerBlend].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unbounded {
    Unbounded,
}

impl Machine {
    /// The controller's corner tolerance in mm, `None` when unbounded.
    pub fn controller_blend_mm(&self) -> Option<f64> {
        match self.controller_blend {
            Some(ControllerBlend::Tolerance(mm)) => Some(mm),
            Some(ControllerBlend::Unbounded(_)) | None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Travel {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Linear joint limits in machine carriage coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisMotion {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Millimeters per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_velocity: Option<f64>,
    /// Millimeters per second squared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_acceleration: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinearMotion {
    pub x: AxisMotion,
    pub y: AxisMotion,
    pub z: AxisMotion,
}

/// Physical rotation at zero angles. Limits and rates use degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryAxis {
    #[serde(default = "a_name")]
    pub name: String,
    #[serde(default = "x_axis")]
    pub axis: [f64; 3],
    /// Configured linear-axis direction. Omission preserves the legacy vector.
    #[serde(default, alias = "parallelTo", skip_serializing_if = "Option::is_none")]
    pub parallel_to: Option<LinearAxis>,
    #[serde(default, skip_serializing_if = "RotarySide::is_table")]
    pub moves: RotarySide,
    /// Table pivot in work coordinates or head pivot relative to the gauge point.
    #[serde(default)]
    pub center: [f64; 3],
    #[serde(default = "one")]
    pub sign: f64,
    #[serde(default)]
    pub wrapped: bool,
    pub min: f64,
    pub max: f64,
    /// The joint can make full revolutions independently of the controller address wrapping.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continuous: bool,
    /// Inclusive absolute unwrapped command limit, in degrees, for a continuous joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winding_limit_deg: Option<f64>,
    /// Prefer rotary commands closer to zero when selecting a winding.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prefer_unwound: bool,
    /// Degrees per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_velocity: Option<f64>,
    /// Degrees per second squared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_acceleration: Option<f64>,
}

fn a_name() -> String {
    "A".into()
}

fn x_axis() -> [f64; 3] {
    [1.0, 0.0, 0.0]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RotarySide {
    #[default]
    Table,
    Head,
}

impl RotarySide {
    fn is_table(&self) -> bool {
        *self == Self::Table
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinearAxis {
    #[serde(alias = "X")]
    X,
    #[serde(alias = "Y")]
    Y,
    #[serde(alias = "Z")]
    Z,
}

impl LinearAxis {
    pub const fn direction(self) -> [f64; 3] {
        match self {
            Self::X => [1., 0., 0.],
            Self::Y => [0., 1., 0.],
            Self::Z => [0., 0., 1.],
        }
    }
}

impl RotaryAxis {
    /// Configured positive direction. A legacy vector may have either sign.
    pub fn direction(&self) -> [f64; 3] {
        self.parallel_to.map_or(self.axis, LinearAxis::direction)
    }

    /// Configured linear axis or principal direction of a legacy vector.
    pub fn parallel_to(&self) -> LinearAxis {
        self.parallel_to.unwrap_or_else(|| {
            let [x, y, z] = self.axis.map(f64::abs);
            if x >= y && x >= z {
                LinearAxis::X
            } else if y >= z {
                LinearAxis::Y
            } else {
                LinearAxis::Z
            }
        })
    }
}

/// Profile-selected modal TCP words. An empty `tcp` object selects G43.4/G43.5
/// and G49. Other controller dialects can lower to this contract at readback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TcpCodes {
    pub on: Vec<String>,
    pub off: Vec<String>,
}

impl Default for TcpCodes {
    fn default() -> Self {
        Self {
            on: vec!["G43.4".into(), "G43.5".into()],
            off: vec!["G49".into()],
        }
    }
}

impl TcpCodes {
    /// Normalize G-code words to code tenths, for example G43.4 to 434.
    pub fn block_codes(&self) -> std::result::Result<(Vec<u16>, Vec<u16>), String> {
        fn code(word: &str) -> Option<u16> {
            let rest = word.strip_prefix(['g', 'G'])?;
            let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
            let fraction = fraction.trim_end_matches('0');
            if fraction.len() > 1
                || !whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let whole: u16 = whole.parse().ok()?;
            let fraction: u16 = if fraction.is_empty() {
                0
            } else {
                fraction.parse().ok()?
            };
            whole.checked_mul(10)?.checked_add(fraction)
        }
        let mut used = HashSet::new();
        let mut parse = |words: &[String]| {
            if words.is_empty() {
                return Err("TCP on and off each need a controller G-code word.".into());
            }
            words
                .iter()
                .map(|word| {
                    let value =
                        code(word).ok_or_else(|| format!("Unsupported TCP word {word:?}."))?;
                    used.insert(value)
                        .then_some(value)
                        .ok_or_else(|| format!("Duplicate TCP word {word:?}."))
                })
                .collect()
        };
        Ok((parse(&self.on)?, parse(&self.off)?))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolChanger {
    pub kind: ToolChangerKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_change_time_s: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChangerKind {
    Manual,
    Carousel,
    Umbrella,
    AtcArm,
    Rack,
}

impl Machine {
    pub fn from_yaml(yaml: &str) -> std::result::Result<Self, serde_yaml::Error> {
        let mut machine: Self = serde_yaml::from_str(yaml)?;
        for axis in machine.rotary.iter_mut().chain(&mut machine.rotaries) {
            axis.axis = axis.direction();
        }
        Ok(machine)
    }

    pub fn rotary_axes(&self) -> &[RotaryAxis] {
        if self.rotaries.is_empty() {
            self.rotary.as_slice()
        } else {
            &self.rotaries
        }
    }

    /// Joint names in address order, independently of rotary chain order.
    pub fn axis_names(&self) -> Vec<&str> {
        let mut names = vec!["X", "Y", "Z"];
        names.extend(self.rotary_axes().iter().map(|axis| axis.name.as_str()));
        names[3..].sort_unstable();
        names
    }

    pub fn validate_kinematic_layout(&self) -> std::result::Result<(), String> {
        if self.rotary.is_some() && !self.rotaries.is_empty() {
            return Err("Use either the rotary chain or the legacy rotary field.".into());
        }
        let mut heads = false;
        let mut names = HashSet::new();
        for axis in self.rotary_axes() {
            if !matches!(axis.name.as_str(), "A" | "B" | "C") || !names.insert(&axis.name) {
                return Err("Rotary axes need unique names A, B or C.".into());
            }
            if axis.moves == RotarySide::Table && heads {
                return Err(
                    "List table axes before head axes, innermost first on each side.".into(),
                );
            }
            heads |= axis.moves == RotarySide::Head;
        }
        if !self.axes.is_empty() && self.axes != self.axis_names() {
            return Err(
                "Axes must list X, Y, Z and every installed rotary in XYZABC order.".into(),
            );
        }
        if let Some(tcp) = &self.tcp {
            tcp.block_codes()?;
        }
        Ok(())
    }

    /// Speed range the machine and tool both allow, inclusive.
    pub fn rpm_window(&self, tool: &Tool) -> Option<(f64, f64)> {
        if !self.max_rpm.is_finite() || tool.max_rpm.is_some_and(|speed| !speed.is_finite()) {
            return None;
        }
        let upper = tool
            .max_rpm
            .map_or(self.max_rpm, |tool_max| self.max_rpm.min(tool_max));
        (self.min_rpm.is_finite() && self.min_rpm > 0.0 && upper >= self.min_rpm)
            .then_some((self.min_rpm, upper))
    }
}

/// Profiles embedded for callers that run without a source checkout.
pub fn bundled_machines() -> Result<Vec<Machine>> {
    let mut machines = [
        include_str!("../../../mymill_feeds/profiles/machines/bt30-carousel-vmc.yaml"),
        include_str!("../../../mymill_feeds/profiles/machines/compact-er11-router.yaml"),
        include_str!("../../../mymill_feeds/profiles/machines/generic-mill.yaml"),
        include_str!("../../../mymill_feeds/profiles/machines/generic-tcp-trunnion.yaml"),
        include_str!("../../../mymill_feeds/profiles/machines/pm728vt.yaml"),
        include_str!("../../../mymill_feeds/profiles/machines/tormach_770.yaml"),
    ]
    .into_iter()
    .map(Machine::from_yaml)
    .collect::<std::result::Result<Vec<_>, _>>()?;
    machines.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(machines)
}

pub fn load_machine(path: &Path) -> Result<Machine> {
    let yaml = fs::read_to_string(path)
        .map_err(|error| Error::Invalid(format!("Could not read {} ({error})", path.display())))?;
    Machine::from_yaml(&yaml).map_err(|error| {
        Error::Invalid(format!(
            "Invalid machine profile {} ({error})",
            path.display()
        ))
    })
}

/// Migrate the former generic LinuxCNC job and CLI profile ID.
pub fn canonical_machine_id(name: &str) -> &str {
    if name == "generic-vmc-linuxcnc" {
        "generic-mill"
    } else {
        name
    }
}

/// Load an explicit file or a profile by filename stem or profile name.
pub fn find_machine(name_or_path: &str, dir: &Path) -> Result<Machine> {
    let path = Path::new(name_or_path);
    if path.is_absolute() || path.components().count() > 1 || path.is_file() {
        return load_machine(path);
    }
    let name_or_path = canonical_machine_id(name_or_path);
    if is_yaml(path) {
        return load_machine(&dir.join(path));
    }
    for extension in ["yaml", "yml"] {
        let candidate = dir.join(format!("{name_or_path}.{extension}"));
        if candidate.is_file() {
            return load_machine(&candidate);
        }
    }
    load_machines(dir)?
        .into_iter()
        .find(|machine| machine.name == name_or_path)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "Machine profile '{name_or_path}' was not found in {}",
                dir.display()
            ))
        })
}

pub fn load_machines(dir: &Path) -> Result<Vec<Machine>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if is_yaml(&path) && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    let mut names = HashSet::new();
    let mut machines = Vec::with_capacity(paths.len());
    for path in paths {
        let machine = load_machine(&path)?;
        if !names.insert(machine.name.clone()) {
            return Err(Error::Invalid(format!(
                "More than one profile in {} has the name '{}'. Rename the duplicate profile at {}.",
                dir.display(),
                machine.name,
                path.display()
            )));
        }
        machines.push(machine);
    }
    machines.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(machines)
}

fn is_yaml(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("yaml" | "yml")
    )
}

pub fn validate_machine(machine: &Machine) -> Vec<Issue> {
    let mut issues = Vec::new();
    if machine.name.trim().is_empty() {
        issues.push(Issue::error(
            None,
            "name",
            "The machine profile needs a name.",
            "Enter a name that identifies the machine.",
        ));
    }
    for (field, label, value) in [
        ("min_rpm", "Minimum spindle speed", Some(machine.min_rpm)),
        ("max_rpm", "Maximum spindle speed", Some(machine.max_rpm)),
        (
            "peak_torque_rpm",
            "Peak torque speed",
            Some(machine.peak_torque_rpm),
        ),
        (
            "max_feed_mm_min",
            "Maximum cutting feed",
            Some(machine.max_feed_mm_min),
        ),
        (
            "spindle_power_kw",
            "Spindle power",
            Some(machine.spindle_power_kw),
        ),
        ("power_scale", "Power scale", Some(machine.power_scale)),
        ("torque_scale", "Torque scale", Some(machine.torque_scale)),
        (
            "surface_speed_scale",
            "Surface speed scale",
            Some(machine.surface_speed_scale),
        ),
        (
            "chipload_scale",
            "Chipload scale",
            Some(machine.chipload_scale),
        ),
        (
            "max_rapid_mm_min",
            "Maximum rapid feed",
            machine.max_rapid_mm_min,
        ),
        (
            "max_jerk_mm_s3",
            "Maximum Cartesian path jerk",
            machine.max_jerk_mm_s3,
        ),
        (
            "max_tool_length",
            "Maximum tool length",
            machine.max_tool_length,
        ),
        (
            "max_tool_diameter",
            "Maximum tool diameter",
            machine.max_tool_diameter,
        ),
        (
            "max_shank_diameter",
            "Maximum shank diameter",
            machine.max_shank_diameter,
        ),
    ] {
        check_positive(&mut issues, field, label, value);
    }
    if machine.min_rpm >= machine.max_rpm {
        issues.push(Issue::error(
            None,
            "max_rpm",
            "Maximum spindle speed must be higher than minimum spindle speed.",
            "Set both spindle limits from the machine's operating range.",
        ));
    }
    if let Some(travel) = machine.travel {
        for (field, label, value) in [
            ("travel.x", "X travel", travel.x),
            ("travel.y", "Y travel", travel.y),
            ("travel.z", "Z travel", travel.z),
        ] {
            check_positive(&mut issues, field, label, Some(value));
        }
    }
    if let Some(motion) = machine.linear_motion {
        for (key, axis) in [("x", motion.x), ("y", motion.y), ("z", motion.z)] {
            check_motion(
                &mut issues,
                &format!("linear_motion.{key}"),
                axis.min,
                axis.max,
                axis.max_velocity,
                axis.max_acceleration,
            );
        }
    }
    if let Err(message) = machine.validate_kinematic_layout() {
        issues.push(Issue::error(
            None,
            "axes",
            message,
            "Set the installed axes and controller words in the machine profile.",
        ));
    }
    for rotary in machine.rotary_axes() {
        check_motion(
            &mut issues,
            "rotary",
            Some(rotary.min),
            Some(rotary.max),
            rotary.max_velocity,
            rotary.max_acceleration,
        );
        let direction = rotary.direction();
        if direction.iter().any(|coordinate| !coordinate.is_finite())
            || direction.iter().all(|coordinate| *coordinate == 0.0)
        {
            issues.push(Issue::error(
                None,
                "rotary.axis",
                "The rotary axis direction must be finite and nonzero.",
                "Enter the rotary axis direction in work coordinates.",
            ));
        }
        if rotary
            .center
            .iter()
            .any(|coordinate| !coordinate.is_finite())
        {
            issues.push(Issue::error(
                None,
                "rotary.center",
                "The rotary center must contain finite coordinates.",
                "Enter a point on the rotary axis in work coordinates.",
            ));
        }
        if !matches!(rotary.sign, -1.0 | 1.0) {
            issues.push(Issue::error(
                None,
                "rotary.sign",
                "The rotary sign must be 1 or -1.",
                "Match the sign of a positive command to the direction of physical rotation.",
            ));
        }
    }
    if let Some(changer) = &machine.tool_changer {
        if changer.capacity == Some(0) {
            issues.push(Issue::error(
                None,
                "tool_changer.capacity",
                "Tool changer capacity must be at least one tool.",
                "Enter the number of tool positions.",
            ));
        }
        check_positive(
            &mut issues,
            "tool_changer.tool_change_time_s",
            "Tool change time",
            changer.tool_change_time_s,
        );
    }
    for (field, label, value) in [
        (
            "spindle_taper",
            "Spindle mounting interface",
            machine.spindle_taper.as_deref(),
        ),
        ("controller", "Controller", machine.controller.as_deref()),
        (
            "default_post",
            "Default post",
            machine.default_post.as_deref(),
        ),
    ] {
        if value.is_some_and(|value| value.trim().is_empty()) {
            issues.push(Issue::error(
                None,
                field,
                format!("{label} is blank."),
                "Enter the machine setting or omit this optional field.",
            ));
        }
    }
    issues
}

fn check_motion(
    issues: &mut Vec<Issue>,
    prefix: &str,
    min: Option<f64>,
    max: Option<f64>,
    velocity: Option<f64>,
    acceleration: Option<f64>,
) {
    if min.into_iter().chain(max).any(|value| !value.is_finite())
        || matches!((min, max), (Some(min), Some(max)) if min > max)
    {
        issues.push(Issue::error(
            None,
            &format!("{prefix}.limits"),
            "Joint travel limits must be finite and in increasing order.",
            "Enter the permitted coordinate range for this joint.",
        ));
    }
    check_positive(
        issues,
        &format!("{prefix}.max_velocity"),
        "Maximum joint velocity",
        velocity,
    );
    check_positive(
        issues,
        &format!("{prefix}.max_acceleration"),
        "Maximum joint acceleration",
        acceleration,
    );
}

fn check_positive(issues: &mut Vec<Issue>, field: &str, label: &str, value: Option<f64>) {
    if value.is_some_and(|value| value <= 0.0 || !value.is_finite()) {
        issues.push(Issue::error(
            None,
            field,
            format!("{label} must be a finite number greater than zero."),
            format!("Enter a positive value for {}.", label.to_ascii_lowercase()),
        ));
    }
}

/// Check a tool with its inline holder, if present.
pub fn tool_fits_machine(tool: &Tool, machine: &Machine) -> Vec<Issue> {
    tool_fits_machine_with_holder(tool, tool.inline_holder(), machine)
}

/// Check a tool with its resolved holder from the library.
pub fn tool_fits_machine_with_holder(
    tool: &Tool,
    holder: Option<&Holder>,
    machine: &Machine,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    let holder = holder.or_else(|| tool.inline_holder());
    let id = Some(tool.id.as_str());
    if let Some(spindle) = &machine.spindle_taper {
        match holder.and_then(|holder| holder.spindle_taper.as_deref()) {
            Some(taper) if taper_key(taper) != taper_key(spindle) => {
                issues.push(Issue::error(
                    id,
                    "holder.spindle_taper",
                    format!("The {taper} holder does not fit the machine's {spindle} spindle."),
                    format!("Select a holder with a {spindle} mounting interface."),
                ));
            }
            None => issues.push(Issue::warning(
                id,
                "holder.spindle_taper",
                format!("The holder mounting interface is unknown for the {spindle} spindle."),
                "Confirm the holder fits the spindle and record its mounting interface.",
            )),
            _ => {}
        }
    }

    if let Some(limit) = machine.max_tool_length {
        let assembly = tool.assembly_gauge_length(holder);
        let length = assembly
            .filter(|length| *length > limit)
            .map(|length| (length, "assembled gauge length"))
            .or_else(|| {
                tool.measured_stickout()
                    .filter(|length| *length > limit)
                    .map(|length| (length, "measured stickout"))
            });
        match length {
            Some((length, basis)) => issues.push(Issue::error(
                id,
                "max_tool_length",
                format!("The {basis} is {length:.3} mm and the machine allows up to {limit:.3} mm."),
                "Use a shorter tool or verify the installed gauge length.",
            )),
            _ if assembly.is_none() => issues.push(Issue::warning(
                id,
                "max_tool_length",
                "The installed gauge length is unknown.",
                format!("Measure the assembled tool and confirm its gauge length is at most {limit:.3} mm."),
            )),
            _ => {}
        }
    }

    if let Some(limit) = machine.max_shank_diameter {
        let shank = tool.geometry.shank_diameter.or(tool.geometry.diameter);
        if let Some(shank) = shank.filter(|shank| *shank > limit) {
            issues.push(Issue::error(
                id,
                "max_shank_diameter",
                format!("The shank is {shank:.3} mm and the spindle holds up to {limit:.3} mm."),
                "Select a tool with a narrower shank.",
            ));
        }
    }

    if let Some(limit) = machine.max_tool_diameter {
        let holder_diameters = holder
            .into_iter()
            .flat_map(|holder| &holder.segments)
            .flat_map(|segment| [segment.lower_diameter, segment.upper_diameter]);
        let diameter = [tool.geometry.diameter, tool.geometry.shank_diameter]
            .into_iter()
            .flatten()
            .chain(holder_diameters)
            .reduce(f64::max);
        match diameter {
            Some(diameter) if diameter > limit => issues.push(Issue::error(
                id,
                "max_tool_diameter",
                format!("The tool or holder is {diameter:.3} mm wide and the machine allows up to {limit:.3} mm."),
                "Select a narrower tool assembly.",
            )),
            _ if tool.geometry.diameter.is_none() => issues.push(Issue::warning(
                id,
                "max_tool_diameter",
                "The cutter diameter is unknown.",
                format!("Measure the cutter and confirm its diameter is at most {limit:.3} mm."),
            )),
            _ => {}
        }
    }

    if let Some(max_rpm) = tool.max_rpm {
        if max_rpm < machine.min_rpm {
            issues.push(Issue::error(
                id,
                "max_rpm",
                format!(
                    "The tool is rated for at most {max_rpm} rpm and the machine starts at {min_rpm} rpm.",
                    min_rpm = machine.min_rpm,
                ),
                "Select a tool rated for the spindle speed range or use a slower machine.",
            ));
        }
    }
    issues
}

fn taper_key(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .map(|character| character.to_ascii_uppercase())
        .collect()
}
