use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[repr(u8)]
pub enum WorkOffset {
    G54 = 1,
    G55,
    G56,
    G57,
    G58,
    G59,
    #[serde(rename = "G59.1")]
    G59_1,
    #[serde(rename = "G59.2")]
    G59_2,
    #[serde(rename = "G59.3")]
    G59_3,
}

impl WorkOffset {
    pub const CODES: [&str; 9] = [
        "G54", "G55", "G56", "G57", "G58", "G59", "G59.1", "G59.2", "G59.3",
    ];

    pub fn number(self) -> u8 {
        self as u8
    }

    pub fn code(self) -> &'static str {
        Self::CODES[usize::from(self.number() - 1)]
    }

    pub fn from_number(number: u8) -> Option<Self> {
        [
            Self::G54,
            Self::G55,
            Self::G56,
            Self::G57,
            Self::G58,
            Self::G59,
            Self::G59_1,
            Self::G59_2,
            Self::G59_3,
        ]
        .get(usize::from(number.checked_sub(1)?))
        .copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostCoolant {
    Flood,
    Mist,
    Air,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChangePolicy {
    #[default]
    Machine,
    Preloaded,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathMode {
    #[default]
    Blend,
    Exact,
}

pub(crate) const DEFAULT_BLEND_TOLERANCE_MM: f64 = 0.01;

/// User-facing post settings; safe height and retract feed into planning.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PostOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<WorkOffset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coolant: Option<PostCoolant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_output: Option<u32>,
    pub air_via_m7: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe_z_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retract_mm: Option<f64>,
    pub tool_change_policy: ToolChangePolicy,
    /// Retract Z to LinuxCNC's stored G28 position before each M6.
    pub g28: bool,
    pub units: String,
    #[serde(rename = "pathMode", alias = "path_mode")]
    pub path_mode: PathMode,
    /// LinuxCNC G64 P tolerance in mm, including for inch programs.
    #[serde(rename = "blendTolerance", alias = "blend_tolerance")]
    pub blend_tolerance: f64,
    /// LinuxCNC G64 Q tolerance in mm. Zero disables the naive CAM detector.
    #[serde(rename = "naiveCamTolerance", alias = "naive_cam_tolerance")]
    pub naive_cam_tolerance: f64,
    pub line_numbers: bool,
    pub comments: bool,
    /// Tool records formatted by the caller for inert NC comments.
    #[serde(skip)]
    pub tool_comments: BTreeMap<u32, String>,
    /// Setup identification stays in CAM output when optional prose is off.
    #[serde(skip)]
    pub setup_comments: Vec<String>,
    /// Optional projection of the program's planned evidence into UI labels.
    #[serde(skip)]
    pub evidence_comments: Option<Vec<String>>,
    /// Inert operation labels keyed by native operation identity.
    #[serde(skip)]
    pub operation_comments: BTreeMap<String, String>,
}

impl Default for PostOptions {
    fn default() -> Self {
        Self {
            program_number: None,
            program_name: None,
            work_offset: None,
            coolant: None,
            air_output: None,
            air_via_m7: false,
            safe_z_mm: None,
            retract_mm: None,
            tool_change_policy: ToolChangePolicy::Machine,
            g28: true,
            units: "mm".into(),
            path_mode: PathMode::Blend,
            blend_tolerance: DEFAULT_BLEND_TOLERANCE_MM,
            naive_cam_tolerance: DEFAULT_BLEND_TOLERANCE_MM,
            line_numbers: false,
            comments: true,
            tool_comments: BTreeMap::new(),
            setup_comments: Vec::new(),
            evidence_comments: None,
            operation_comments: BTreeMap::new(),
        }
    }
}

impl PostOptions {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.units.as_str(), "mm" | "inch") {
            return Err("post units must be mm or inch".into());
        }
        if !(0. < self.blend_tolerance && self.blend_tolerance <= 1e6) {
            return Err("blendTolerance must be positive and at most 1000000 mm".into());
        }
        if !(0. ..=1e6).contains(&self.naive_cam_tolerance) {
            return Err("naiveCamTolerance must be between 0 and 1000000 mm".into());
        }
        if self
            .safe_z_mm
            .is_some_and(|value| !value.is_finite() || value.abs() > 1e6)
        {
            return Err(
                "safe_z_mm must be a finite work-coordinate height within ±1000000 mm".into(),
            );
        }
        if self
            .retract_mm
            .is_some_and(|value| !value.is_finite() || !(0. ..=1e6).contains(&value))
        {
            return Err("retract_mm must be between 0 and 1000000 mm above the stock".into());
        }
        if self.program_number == Some(0) {
            return Err("program_number must be positive".into());
        }
        if self.air_output.is_some_and(|pin| pin >= 64) {
            return Err("air_output must be a LinuxCNC output number from 0 to 63".into());
        }
        if self.air_via_m7 && self.air_output.is_some() {
            return Err("select only one air mapping: air_via_m7 or air_output".into());
        }
        if self.coolant == Some(PostCoolant::Air) && !self.air_via_m7 && self.air_output.is_none() {
            return Err("air coolant requires air_via_m7 or a LinuxCNC air_output pin".into());
        }
        if self
            .program_name
            .as_ref()
            .is_some_and(|name| name.trim().is_empty() || name.chars().count() > 100)
        {
            return Err("program_name must contain between 1 and 100 characters".into());
        }
        Ok(())
    }
}
