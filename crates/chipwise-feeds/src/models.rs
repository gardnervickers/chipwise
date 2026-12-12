use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const ROUGHING_DEFLECTION_SCALE: f64 = 4.0;
pub const ROUGHING_DEFLECTION_WARNING_SCALE: f64 = 2.0;

fn one() -> f64 {
    1.0
}
fn helix() -> f64 {
    30.0
}
fn default_deflection() -> f64 {
    0.0254
}
fn default_family() -> String {
    "flat_endmill".into()
}
fn default_status() -> String {
    "draft".into()
}
fn flat() -> String {
    "flat".into()
}
fn normal() -> String {
    "normal".into()
}
fn limit() -> String {
    "limit".into()
}
fn restarts() -> usize {
    48
}
fn initialization_tries() -> usize {
    64
}
fn chip_exponent() -> f64 {
    0.25
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Range {
    pub minimum: f64,
    pub maximum: f64,
}
impl<'de> Deserialize<'de> for Range {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            minimum: f64,
            maximum: f64,
        }
        let fields = Fields::deserialize(deserializer)?;
        Self::new(fields.minimum, fields.maximum).map_err(serde::de::Error::custom)
    }
}

impl Range {
    pub fn new(minimum: f64, maximum: f64) -> Result<Self, FeedsError> {
        if minimum > maximum {
            return Err(FeedsError::new(format!(
                "invalid range: {minimum} > {maximum}"
            )));
        }
        Ok(Self { minimum, maximum })
    }
    pub const fn fixed(value: f64) -> Self {
        Self {
            minimum: value,
            maximum: value,
        }
    }
    pub fn span(self) -> f64 {
        self.maximum - self.minimum
    }
    pub fn midpoint(self) -> f64 {
        (self.minimum + self.maximum) / 2.0
    }
    pub fn is_fixed(self) -> bool {
        self.span() <= 1e-12
    }
    pub fn contains(self, value: f64) -> bool {
        self.minimum <= value && value <= self.maximum
    }
    pub fn scaled(self, scale: f64) -> Self {
        Self {
            minimum: self.minimum * scale,
            maximum: self.maximum * scale,
        }
    }
    pub fn validate_positive(self, name: &str) -> Result<(), FeedsError> {
        if !self.minimum.is_finite()
            || !self.maximum.is_finite()
            || self.minimum <= 0.0
            || self.maximum <= 0.0
        {
            return Err(FeedsError::new(format!(
                "{name} bounds must be finite and positive"
            )));
        }
        if self.minimum > self.maximum {
            return Err(FeedsError::new(format!("{name} minimum exceeds maximum")));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpindleRange {
    pub name: String,
    pub min_rpm: f64,
    pub max_rpm: f64,
    pub peak_torque_rpm: f64,
    #[serde(default)]
    pub spindle_power_kw: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MachineProfile {
    pub name: String,
    pub min_rpm: f64,
    pub max_rpm: f64,
    pub peak_torque_rpm: f64,
    pub max_feed_mm_min: f64,
    pub spindle_power_kw: f64,
    #[serde(default)]
    pub description: String,
    #[serde(default = "one")]
    pub power_scale: f64,
    #[serde(default = "one")]
    pub torque_scale: f64,
    #[serde(default = "one")]
    pub surface_speed_scale: f64,
    #[serde(default = "one")]
    pub chipload_scale: f64,
    #[serde(default)]
    pub max_thrust_n: Option<f64>,
    #[serde(default)]
    pub speed_ranges: Vec<SpindleRange>,
    #[serde(default)]
    pub max_accel_mm_s2: Option<f64>,
    #[serde(default, deserialize_with = "energy_factors")]
    pub energy_factors: Vec<(String, f64)>,
    #[serde(default)]
    pub holder_compliance_um_per_n: f64,
}

// CAM forwards the material map from the machine YAML. Resolved Python
// snapshots and native serialization carry the ordered pairs directly.
fn energy_factors<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(String, f64)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Factors {
        Pairs(Vec<(String, f64)>),
        Map(BTreeMap<String, f64>),
    }
    Ok(match Factors::deserialize(deserializer)? {
        Factors::Pairs(pairs) => pairs,
        Factors::Map(map) => map.into_iter().collect(),
    })
}

impl MachineProfile {
    pub fn energy_factor(&self, material: &str) -> f64 {
        self.energy_factors
            .iter()
            .rev()
            .find(|(name, _)| name == material)
            .map(|(_, factor)| *factor)
            .unwrap_or(1.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolMaterialOverride {
    #[serde(default)]
    pub surface_speed_m_min: Option<Range>,
    #[serde(default)]
    pub chipload_mm: Option<Range>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolMaterialAdjustment {
    #[serde(default = "one")]
    pub surface_speed_scale: f64,
    #[serde(default = "one")]
    pub chipload_scale: f64,
}
impl Default for ToolMaterialAdjustment {
    fn default() -> Self {
        Self {
            surface_speed_scale: 1.0,
            chipload_scale: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolFamilyProfile {
    pub name: String,
    #[serde(default = "flat")]
    pub geometry: String,
    #[serde(default)]
    pub ballnose: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub material_adjustments: BTreeMap<String, ToolMaterialAdjustment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeometrySource {
    pub source: String,
    pub basis: String,
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolProfile {
    pub name: String,
    pub tool_material: String,
    pub diameter_mm: f64,
    pub flutes: i32,
    pub stickout_mm: f64,
    #[serde(default)]
    pub flute_length_mm: Option<f64>,
    #[serde(default = "helix")]
    pub helix_angle_deg: f64,
    #[serde(default)]
    pub modulus_gpa: Option<f64>,
    #[serde(default)]
    pub ballnose: bool,
    #[serde(default = "default_deflection")]
    pub max_deflection_mm: f64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tool_id: Option<String>,
    #[serde(default)]
    pub tool_number: Option<i32>,
    #[serde(default = "default_family")]
    pub family: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub product_url: String,
    #[serde(default)]
    pub coating: String,
    #[serde(default)]
    pub source_label: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub material_adjustments: BTreeMap<String, ToolMaterialAdjustment>,
    #[serde(default)]
    pub material_overrides: BTreeMap<String, ToolMaterialOverride>,
    #[serde(default)]
    pub corner_radius_mm: Option<f64>,
    #[serde(default)]
    pub tip_diameter_mm: Option<f64>,
    #[serde(default)]
    pub included_angle_deg: Option<f64>,
    #[serde(default)]
    pub geometry_sources: BTreeMap<String, GeometrySource>,
    #[serde(default)]
    pub shank_diameter_mm: Option<f64>,
    #[serde(default)]
    pub shoulder_length_mm: Option<f64>,
}
impl ToolProfile {
    pub fn validate_geometry(&self) -> Result<(), FeedsError> {
        for (name, value) in [
            ("corner_radius_mm", self.corner_radius_mm),
            ("tip_diameter_mm", self.tip_diameter_mm),
            ("included_angle_deg", self.included_angle_deg),
            ("shank_diameter_mm", self.shank_diameter_mm),
            ("shoulder_length_mm", self.shoulder_length_mm),
        ] {
            if value.is_some_and(|value| !value.is_finite() || value < 0.0) {
                return Err(FeedsError::new(format!(
                    "{name} must be finite and nonnegative"
                )));
            }
        }
        if self
            .corner_radius_mm
            .is_some_and(|value| value > self.diameter_mm / 2.0)
        {
            return Err(FeedsError::new("corner radius exceeds cutter radius"));
        }
        if self
            .tip_diameter_mm
            .is_some_and(|value| value > self.diameter_mm)
        {
            return Err(FeedsError::new("tip diameter exceeds cutter diameter"));
        }
        if self
            .included_angle_deg
            .is_some_and(|value| !(0.0 < value && value < 180.0))
        {
            return Err(FeedsError::new(
                "included angle must be between 0 and 180 degrees",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolingRecommendation {
    pub surface_speed_m_min: Range,
    pub chipload_ratio: Range,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialProfile {
    pub name: String,
    pub unit_power_kw_per_cm3_min: f64,
    pub tooling: BTreeMap<String, ToolingRecommendation>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "chip_exponent")]
    pub chip_thickness_exponent: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrategyProfile {
    pub name: String,
    #[serde(default)]
    pub adaptive: bool,
    #[serde(default = "one")]
    pub surface_speed_scale: f64,
    #[serde(default = "one")]
    pub chipload_scale: f64,
    #[serde(default = "one")]
    pub plunge_rate_scale: f64,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub deflection_scale: Option<f64>,
    #[serde(default)]
    pub deflection_policy: Option<String>,
    #[serde(default)]
    pub radial_chip_thinning: Option<bool>,
}
impl StrategyProfile {
    pub fn resolved_deflection_policy(&self) -> &str {
        self.deflection_policy
            .as_deref()
            .unwrap_or(if self.name.contains("finishing") {
                "limit"
            } else {
                "report"
            })
    }
    pub fn resolved_deflection_scale(&self) -> f64 {
        self.deflection_scale
            .unwrap_or(if self.resolved_deflection_policy() == "report" {
                ROUGHING_DEFLECTION_SCALE
            } else {
                1.0
            })
    }
    pub fn resolved_radial_chip_thinning(&self) -> bool {
        self.radial_chip_thinning
            .unwrap_or(self.adaptive || self.name.contains("finishing"))
    }
}

/// Storage/input provenance is a declaration, not manufacturer verification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueOrigin {
    User,
    Tool,
    Automatic,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueProvenance {
    pub origin: ValueOrigin,
    pub basis: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub unit: Option<String>,
}

/// Owned normalized profile data. No resolver, path or process-global fallback.
/// In particular, `family` is required even if a family with that name is built in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileSnapshot {
    pub machine: MachineProfile,
    pub tool: ToolProfile,
    pub material: MaterialProfile,
    pub family: ToolFamilyProfile,
    #[serde(default)]
    pub strategy: Option<StrategyProfile>,
    #[serde(default)]
    pub provenance: BTreeMap<String, ValueProvenance>,
}
impl ProfileSnapshot {
    /// Validate the normalized JSON boundary, including properties previously
    /// checked by Python's file loaders rather than by its numeric engine.
    pub fn validate(&self) -> Result<(), FeedsError> {
        self.tool.validate_geometry()?;
        for (name, value) in [
            ("tool.diameter_mm", self.tool.diameter_mm),
            ("tool.flutes", self.tool.flutes as f64),
            ("tool.stickout_mm", self.tool.stickout_mm),
            ("tool.max_deflection_mm", self.tool.max_deflection_mm),
            ("machine.min_rpm", self.machine.min_rpm),
            ("machine.max_rpm", self.machine.max_rpm),
            ("machine.peak_torque_rpm", self.machine.peak_torque_rpm),
            ("machine.max_feed_mm_min", self.machine.max_feed_mm_min),
            ("machine.spindle_power_kw", self.machine.spindle_power_kw),
            ("machine.power_scale", self.machine.power_scale),
            ("machine.torque_scale", self.machine.torque_scale),
            (
                "material.unit_power_kw_per_cm3_min",
                self.material.unit_power_kw_per_cm3_min,
            ),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(FeedsError::new(format!(
                    "{name} must be finite and positive"
                )));
            }
        }
        for (name, value) in [
            ("tool.modulus_gpa", self.tool.modulus_gpa),
            ("tool.flute_length_mm", self.tool.flute_length_mm),
        ] {
            if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
                return Err(FeedsError::new(format!(
                    "{name} must be finite and positive"
                )));
            }
        }
        if !self.tool.helix_angle_deg.is_finite()
            || !(0.0..90.0).contains(&self.tool.helix_angle_deg)
        {
            return Err(FeedsError::new(
                "tool.helix_angle_deg must be finite and in [0, 90)",
            ));
        }
        if self.family.name != self.tool.family {
            return Err(FeedsError::new(
                "family snapshot does not match tool.family",
            ));
        }
        if !["flat", "ball", "bullnose", "chamfer", "drill", "face"]
            .contains(&self.family.geometry.as_str())
        {
            return Err(FeedsError::new(format!(
                "unsupported tool geometry: {}",
                self.family.geometry
            )));
        }
        if self.machine.min_rpm > self.machine.max_rpm {
            return Err(FeedsError::new("machine.min_rpm exceeds machine.max_rpm"));
        }
        for (name, value) in [
            (
                "machine.surface_speed_scale",
                Some(self.machine.surface_speed_scale),
            ),
            ("machine.chipload_scale", Some(self.machine.chipload_scale)),
            ("machine.max_thrust_n", self.machine.max_thrust_n),
            ("machine.max_accel_mm_s2", self.machine.max_accel_mm_s2),
        ] {
            if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
                return Err(FeedsError::new(format!(
                    "{name} must be finite and positive"
                )));
            }
        }
        if !self.machine.holder_compliance_um_per_n.is_finite()
            || self.machine.holder_compliance_um_per_n < 0.0
        {
            return Err(FeedsError::new(
                "machine.holder_compliance_um_per_n must be finite and nonnegative",
            ));
        }
        for (name, factor) in &self.machine.energy_factors {
            if !factor.is_finite() || *factor <= 0.0 {
                return Err(FeedsError::new(format!(
                    "machine energy factor for {name} must be finite and positive"
                )));
            }
        }
        for range in &self.machine.speed_ranges {
            for (name, value) in [
                ("min_rpm", Some(range.min_rpm)),
                ("max_rpm", Some(range.max_rpm)),
                ("peak_torque_rpm", Some(range.peak_torque_rpm)),
                ("spindle_power_kw", range.spindle_power_kw),
            ] {
                if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
                    return Err(FeedsError::new(format!(
                        "spindle range {} {name} must be finite and positive",
                        range.name
                    )));
                }
            }
            if range.min_rpm > range.max_rpm {
                return Err(FeedsError::new(format!(
                    "spindle range {} minimum exceeds maximum",
                    range.name
                )));
            }
        }
        if !self.material.chip_thickness_exponent.is_finite()
            || self.material.chip_thickness_exponent < 0.0
        {
            return Err(FeedsError::new(
                "material.chip_thickness_exponent must be finite and nonnegative",
            ));
        }
        for (name, tooling) in &self.material.tooling {
            tooling
                .surface_speed_m_min
                .validate_positive(&format!("material.tooling.{name}.surface_speed_m_min"))?;
            tooling
                .chipload_ratio
                .validate_positive(&format!("material.tooling.{name}.chipload_ratio"))?;
        }
        for (scope, adjustments) in [
            ("family", &self.family.material_adjustments),
            ("tool", &self.tool.material_adjustments),
        ] {
            for (name, adjustment) in adjustments {
                for (field, value) in [
                    ("surface_speed_scale", adjustment.surface_speed_scale),
                    ("chipload_scale", adjustment.chipload_scale),
                ] {
                    if !value.is_finite() || value <= 0.0 {
                        return Err(FeedsError::new(format!("{scope}.material_adjustments.{name}.{field} must be finite and positive")));
                    }
                }
            }
        }
        for (name, overrides) in &self.tool.material_overrides {
            if let Some(range) = overrides.surface_speed_m_min {
                range.validate_positive(&format!(
                    "tool.material_overrides.{name}.surface_speed_m_min"
                ))?;
            }
            if let Some(range) = overrides.chipload_mm {
                range.validate_positive(&format!("tool.material_overrides.{name}.chipload_mm"))?;
            }
        }
        if let Some(strategy) = &self.strategy {
            for (name, value) in [
                ("surface_speed_scale", strategy.surface_speed_scale),
                ("chipload_scale", strategy.chipload_scale),
                ("plunge_rate_scale", strategy.plunge_rate_scale),
            ] {
                if !value.is_finite() || value <= 0.0 {
                    return Err(FeedsError::new(format!(
                        "strategy.{name} must be finite and positive"
                    )));
                }
            }
            if strategy
                .deflection_scale
                .is_some_and(|value| !value.is_finite() || value <= 0.0)
            {
                return Err(FeedsError::new(
                    "strategy.deflection_scale must be finite and positive",
                ));
            }
            if strategy
                .deflection_policy
                .as_deref()
                .is_some_and(|value| value != "limit" && value != "report")
            {
                return Err(FeedsError::new(
                    "strategy.deflection_policy must be limit or report",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutConstraints {
    pub doc_mm: Range,
    pub woc_mm: Range,
    pub surface_speed_m_min: Range,
    pub chipload_mm: Range,
    #[serde(default)]
    pub adaptive: bool,
    #[serde(default = "one")]
    pub plunge_rate_scale: f64,
    #[serde(default)]
    pub max_deflection_mm: Option<f64>,
    #[serde(default)]
    pub radial_chip_thinning: Option<bool>,
    /// Require the modeled maximum chip thickness to meet the chipload range minimum.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enforce_min_chip_thickness: bool,
    #[serde(default)]
    pub max_cutting_force_n: Option<f64>,
    #[serde(default)]
    pub max_cusp_height_mm: Option<f64>,
    #[serde(default)]
    pub min_relative_tool_life: Option<f64>,
    #[serde(default = "limit")]
    pub deflection_policy: String,
    #[serde(default)]
    pub max_bending_stress_mpa: Option<f64>,
    #[serde(default)]
    pub pilot_diameter_mm: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecommendationRequest {
    #[serde(flatten)]
    pub profiles: ProfileSnapshot,
    pub constraints: CutConstraints,
    #[serde(default = "restarts")]
    pub restarts: usize,
    #[serde(default = "initialization_tries")]
    pub initialization_tries: usize,
    /// Python integer-seeded MT19937 search stream, versioned separately from physics.
    #[serde(default)]
    pub seed: i64,
    #[serde(default = "normal")]
    pub workholding_mode: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutPoint {
    pub surface_speed_m_min: f64,
    pub chipload_mm: f64,
    pub woc_mm: f64,
    pub doc_mm: f64,
}
impl CutPoint {
    pub(crate) fn values(self) -> [f64; 4] {
        [
            self.surface_speed_m_min,
            self.chipload_mm,
            self.woc_mm,
            self.doc_mm,
        ]
    }
    pub(crate) fn from_values(values: [f64; 4]) -> Self {
        Self {
            surface_speed_m_min: values[0],
            chipload_mm: values[1],
            woc_mm: values[2],
            doc_mm: values[3],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeedDiagnostics {
    pub feed_per_revolution_mm: f64,
    pub feed_per_tooth_mm: Option<f64>,
    pub radial_chip_thinning_enabled: bool,
    pub radial_feed_multiplier: f64,
    pub axial_feed_multiplier: f64,
    pub max_chip_thickness_mm: Option<f64>,
    pub mean_chip_thickness_mm: Option<f64>,
}
/// A calculated condition the user can act on, as numbers. `text` is the
/// sentence the result also lists in its `warnings`, worded for people;
/// adapters decide from the code and numbers, never from the sentence. Every
/// other warning says how a number was worked out or gives advice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cause {
    // Only while assembling a native result. Never an identifier in CAM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warning_index: Option<usize>,
    pub code: CauseCode,
    /// What the cut does, in `unit`.
    pub observed: f64,
    /// The bound `observed` is held against, in `unit`.
    pub limit: f64,
    pub unit: CauseUnit,
    /// The spindle's top speed, for a cause the spindle sets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_max_rpm: Option<f64>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CauseCode {
    /// The thickest chip (`observed`) is thinner than the chipload range
    /// starts (`limit`): the edge rubs.
    #[serde(rename = "feeds.thin_chip")]
    ThinChip,
    /// The tool bends (`observed`) more than `ROUGHING_DEFLECTION_WARNING_SCALE`
    /// times its own limit (`limit`).
    #[serde(rename = "feeds.deflection")]
    Deflection,
    /// At its top speed the spindle reaches `observed`, below the material's
    /// lowest cutting speed `limit`.
    #[serde(rename = "feeds.spindle_top_speed")]
    SpindleTopSpeed,
    /// No cut fits at the speeds the spindle reaches, from `limit` up, so the
    /// speed may drop to `observed`, where the spindle has more torque.
    #[serde(rename = "feeds.spindle_slowed")]
    SpindleSlowed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CauseUnit {
    #[serde(rename = "mm")]
    Millimetre,
    #[serde(rename = "m/min")]
    MetrePerMinute,
}

impl Cause {
    /// Identity within a given tool and operation, independent of the
    /// wording or position in a warning list.
    pub fn same_measurement(&self, other: &Self) -> bool {
        self.code == other.code
            && self.observed == other.observed
            && self.limit == other.limit
            && self.unit == other.unit
            && self.spindle_max_rpm == other.spindle_max_rpm
    }

    /// Only a cap below the entire requested interval prevents reaching
    /// the intended speed. Clipping its upper end alone is ordinary advice.
    pub(crate) fn spindle_limit(rpm: f64, maximum: f64, minimum: f64) -> Option<Self> {
        (maximum < minimum).then(|| Self::new(
            CauseCode::SpindleTopSpeed, maximum, minimum, Some(rpm),
            format!("Spindle maximum {rpm:.0} rpm limits cutting speed to {maximum:.1} m/min, below the profile minimum of {minimum:.1} m/min."),
        ))
    }

    pub(crate) fn new(
        code: CauseCode,
        observed: f64,
        limit: f64,
        spindle_max_rpm: Option<f64>,
        text: String,
    ) -> Self {
        let unit = match code {
            CauseCode::ThinChip | CauseCode::Deflection => CauseUnit::Millimetre,
            CauseCode::SpindleTopSpeed | CauseCode::SpindleSlowed => CauseUnit::MetrePerMinute,
        };
        Self {
            warning_index: None,
            code,
            observed,
            limit,
            unit,
            spindle_max_rpm,
            text,
        }
    }

    /// Keep the position of this message when also emitting it for consumers
    /// of the flat warning list. Advice may use exactly the same words.
    pub(crate) fn emit(mut self, warnings: &mut Vec<String>, causes: &mut Vec<Self>) {
        self.warning_index = Some(warnings.len());
        warnings.push(self.text.clone());
        causes.push(self);
    }

    pub(crate) fn append(warnings: &mut Vec<String>, causes: &mut Vec<Self>, cut: &CutResult) {
        let offset = warnings.len();
        warnings.extend_from_slice(&cut.warnings);
        causes.extend(cut.causes.iter().cloned().map(|mut cause| {
            cause.warning_index = cause.warning_index.map(|index| offset + index);
            cause
        }));
    }

    /// Drop the local position when carrying a cause outside its warning list.
    pub fn standalone(mut self) -> Self {
        self.warning_index = None;
        self
    }

    /// Advice from the native result, in its original order.
    pub fn others(warnings: &[String], causes: &[Cause]) -> Vec<String> {
        warnings
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                !causes
                    .iter()
                    .any(|cause| cause.warning_index == Some(*index))
            })
            .map(|(_, text)| text.clone())
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutResult {
    pub rpm: f64,
    pub feed_mm_min: f64,
    pub plunge_mm_min: f64,
    pub doc_mm: f64,
    pub woc_mm: f64,
    pub surface_speed_m_min: f64,
    pub chipload_mm: f64,
    pub adjusted_chipload_mm: f64,
    pub mrr_cm3_min: f64,
    pub power_kw: f64,
    pub torque_nm: f64,
    pub available_torque_nm: f64,
    pub cutting_force_n: f64,
    pub deflection_mm: f64,
    pub effective_diameter_mm: f64,
    pub tool_engagement_angle_deg: f64,
    pub axial_chip_thinning_factor: f64,
    pub radial_chip_thinning_factor: f64,
    pub feed_correction_factor: f64,
    pub valid: bool,
    pub violations: BTreeMap<String, f64>,
    pub constraint_utilization: BTreeMap<String, f64>,
    pub limiting_constraints: Vec<String>,
    pub score: f64,
    pub feed_diagnostics: Option<FeedDiagnostics>,
    pub peak_cutting_force_n: f64,
    pub bending_stress_mpa: f64,
    pub specific_cutting_energy_kw_per_cm3_min: f64,
    pub thrust_force_n: Option<f64>,
    pub warnings: Vec<String>,
    /// The warnings the user can act on, as numbers. Adapters in this
    /// process read them; the native protocol keeps its frozen fields.
    #[serde(skip_serializing)]
    pub causes: Vec<Cause>,
    pub spindle_range: Option<String>,
    pub surface_diagnostics: Option<serde_json::Value>,
    pub recommendation_diagnostics: Option<serde_json::Value>,
    pub workholding_diagnostics: Option<serde_json::Value>,
}

fn invalid_input_kind() -> String {
    "ValueError".into()
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeedsError {
    #[serde(rename = "type", default = "invalid_input_kind")]
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_attempt: Option<Box<CutResult>>,
}
impl FeedsError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            kind: invalid_input_kind(),
            message: message.into(),
            best_attempt: None,
        }
    }
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }
    pub fn no_valid_cut(message: impl Into<String>, best_attempt: Option<CutResult>) -> Self {
        let mut message = message.into();
        if let Some(ref best) = best_attempt {
            if !best.violations.is_empty() {
                message.push_str("; closest evaluated candidate violates: ");
                message.push_str(
                    &best
                        .violations
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                if best.violations.contains_key("torque_max") {
                    message.push_str(&format!(
                        " (torque {:.3} N m required, {:.3} N m available)",
                        best.torque_nm, best.available_torque_nm
                    ));
                }
            }
        }
        Self {
            kind: "NoValidCutError".into(),
            message,
            best_attempt: best_attempt.map(Box::new),
        }
    }
}
impl fmt::Display for FeedsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for FeedsError {}
