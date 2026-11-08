//! Explicit kinematic ramp ceilings and separately labeled engineering policies.
use crate::models::FeedsError;
use serde::{Deserialize, Serialize};

pub const SHALLOW_RAMP_MAX_ANGLE_DEG: f64 = 3.0;
pub const SHALLOW_RAMP_FEED_FRACTION: f64 = 0.5;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RampFeedInput {
    pub cutting_feed_ceiling_mm_min: f64,
    pub axial_feed_ceiling_mm_min: f64,
    pub ramp_angle_deg: f64,
    pub machine_feed_ceiling_mm_min: f64,
    #[serde(default)]
    pub tool_feed_ceiling_mm_min: Option<f64>,
    #[serde(default)]
    pub tool_max_ramp_angle_deg: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RampFeedResult {
    pub path_feed_mm_min: f64,
    pub axial_feed_mm_min: f64,
    pub ramp_angle_deg: f64,
    pub cutting_feed_ceiling_mm_min: f64,
    pub axial_feed_ceiling_mm_min: f64,
    pub machine_feed_ceiling_mm_min: f64,
    pub tool_feed_ceiling_mm_min: Option<f64>,
    pub tool_max_ramp_angle_deg: Option<f64>,
    pub limiting_factors: Vec<String>,
    pub cutting_feed_ratio: f64,
    pub tool_angle_limit_checked: bool,
    pub entry_load_validated: bool,
    pub basis: String,
    pub feed_reference: String,
    pub slotting_feed_reference_mm_min: Option<f64>,
    pub slotting_feed_fraction: Option<f64>,
    pub ramp_capability_confirmed: bool,
}
pub fn select_ramp_feed(input: &RampFeedInput) -> Result<RampFeedResult, FeedsError> {
    for (name, value) in [
        (
            "cutting_feed_ceiling_mm_min",
            Some(input.cutting_feed_ceiling_mm_min),
        ),
        (
            "axial_feed_ceiling_mm_min",
            Some(input.axial_feed_ceiling_mm_min),
        ),
        (
            "machine_feed_ceiling_mm_min",
            Some(input.machine_feed_ceiling_mm_min),
        ),
        ("tool_feed_ceiling_mm_min", input.tool_feed_ceiling_mm_min),
    ] {
        if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
            return Err(FeedsError::new(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    if !input.ramp_angle_deg.is_finite() || !(0.0..90.0).contains(&input.ramp_angle_deg) {
        return Err(FeedsError::new(
            "ramp_angle_deg must be finite and in [0, 90)",
        ));
    }
    if let Some(angle) = input.tool_max_ramp_angle_deg {
        if !angle.is_finite() || !(0.0 < angle && angle < 90.0) {
            return Err(FeedsError::new(
                "tool_max_ramp_angle_deg must be finite and in (0, 90)",
            ));
        }
        if input.ramp_angle_deg > angle {
            return Err(FeedsError::new(
                "ramp angle exceeds the supplied tool limit; reduce angle or pitch",
            ));
        }
    }
    // Preserve insertion order for all tied ceilings, matching the reference API.
    let mut ceilings = vec![
        ("cutting", input.cutting_feed_ceiling_mm_min),
        ("machine", input.machine_feed_ceiling_mm_min),
    ];
    if let Some(cap) = input.tool_feed_ceiling_mm_min {
        ceilings.push(("tool", cap));
    }
    let sine = input.ramp_angle_deg.to_radians().sin();
    if sine > 0.0 {
        ceilings.push(("axial", input.axial_feed_ceiling_mm_min / sine));
    }
    let feed = ceilings
        .iter()
        .map(|(_, cap)| *cap)
        .fold(f64::INFINITY, f64::min);
    Ok(RampFeedResult {
        path_feed_mm_min: feed,
        axial_feed_mm_min: feed * sine,
        ramp_angle_deg: input.ramp_angle_deg,
        cutting_feed_ceiling_mm_min: input.cutting_feed_ceiling_mm_min,
        axial_feed_ceiling_mm_min: input.axial_feed_ceiling_mm_min,
        machine_feed_ceiling_mm_min: input.machine_feed_ceiling_mm_min,
        tool_feed_ceiling_mm_min: input.tool_feed_ceiling_mm_min,
        tool_max_ramp_angle_deg: input.tool_max_ramp_angle_deg,
        limiting_factors: ceilings
            .iter()
            .filter(|(_, cap)| *cap == feed)
            .map(|(name, _)| (*name).into())
            .collect(),
        cutting_feed_ratio: feed / input.cutting_feed_ceiling_mm_min,
        tool_angle_limit_checked: input.tool_max_ramp_angle_deg.is_some(),
        entry_load_validated: false,
        basis: "kinematic_ceiling_selection".into(),
        feed_reference: "tool_center_3d".into(),
        slotting_feed_reference_mm_min: None,
        slotting_feed_fraction: None,
        ramp_capability_confirmed: false,
    })
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShallowRampInput {
    pub slotting_feed_mm_min: f64,
    pub ramp_capable: Option<bool>,
    pub ramp_angle_deg: f64,
    pub axial_feed_ceiling_mm_min: f64,
    pub machine_feed_ceiling_mm_min: f64,
    #[serde(default)]
    pub tool_feed_ceiling_mm_min: Option<f64>,
    #[serde(default)]
    pub tool_max_ramp_angle_deg: Option<f64>,
}
pub fn estimate_shallow_ramp_feed(input: &ShallowRampInput) -> Result<RampFeedResult, FeedsError> {
    if input.ramp_capable != Some(true) {
        return Err(FeedsError::new(
            "ramp capability is not confirmed; preserve source ramp feed",
        ));
    }
    if !input.ramp_angle_deg.is_finite()
        || !(0.0 < input.ramp_angle_deg && input.ramp_angle_deg <= SHALLOW_RAMP_MAX_ANGLE_DEG)
    {
        return Err(FeedsError::new(
            "estimated ramp feed requires known angle in (0, 3] degrees; preserve source ramp feed",
        ));
    }
    if !input.slotting_feed_mm_min.is_finite() || input.slotting_feed_mm_min <= 0.0 {
        return Err(FeedsError::new(
            "slotting_feed_mm_min must be finite and positive",
        ));
    }
    let mut result = select_ramp_feed(&RampFeedInput {
        cutting_feed_ceiling_mm_min: input.slotting_feed_mm_min * SHALLOW_RAMP_FEED_FRACTION,
        axial_feed_ceiling_mm_min: input.axial_feed_ceiling_mm_min,
        ramp_angle_deg: input.ramp_angle_deg,
        machine_feed_ceiling_mm_min: input.machine_feed_ceiling_mm_min,
        tool_feed_ceiling_mm_min: input.tool_feed_ceiling_mm_min,
        tool_max_ramp_angle_deg: input.tool_max_ramp_angle_deg,
    })?;
    result.basis = "half_slotting_feed_heuristic".into();
    result.slotting_feed_reference_mm_min = Some(input.slotting_feed_mm_min);
    result.slotting_feed_fraction = Some(SHALLOW_RAMP_FEED_FRACTION);
    result.cutting_feed_ratio = result.path_feed_mm_min / input.slotting_feed_mm_min;
    result.ramp_capability_confirmed = true;
    Ok(result)
}

fn default_true() -> bool {
    true
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdaptiveRampInput {
    #[serde(default)]
    pub context: Option<serde_json::Value>,
    pub operation: String,
    pub cutter_family: String,
    pub cutter_diameter_mm: f64,
    pub slotting_feed_mm_min: f64,
    pub axial_feed_ceiling_mm_min: f64,
    pub machine_feed_ceiling_mm_min: f64,
    #[serde(default = "default_true")]
    pub slotting_reference_valid: bool,
    #[serde(default)]
    pub milling_entry: bool,
}
/// A configured helix envelope and full-width reference feed. This preserves
/// source feeds for unsupported/unknown entries, and labels all estimates as
/// assumptions rather than measured stock or validated bottom-edge loads.
pub fn adaptive_ramp_feed(input: &AdaptiveRampInput) -> Result<serde_json::Value, FeedsError> {
    use serde_json::{json, Value};
    let context = input
        .context
        .as_ref()
        .filter(|context| context.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let source = context
        .get("source_feed_mm_min")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0);
    let preserve = |reason: &str| {
        json!({"status": if source.is_some() { "preserved" } else { "unavailable" },
        "reason":reason,"path_feed_mm_min":source,"source_feed_mm_min":source,
        "ramp_capability_confirmed":false,"entry_load_validated":false})
    };
    if !["adaptive", "adaptive2d"].contains(&input.operation.as_str()) && !input.milling_entry {
        return Ok(preserve("unsupported_operation_entry"));
    }
    if context["enabled"] != Value::Bool(true) {
        return Ok(preserve("entry_disabled_or_unknown"));
    }
    if context["type"] != "helix" || context["feed_reference"] != "tool_center_3d" {
        return Ok(preserve("unsupported_entry_geometry_or_feed_reference"));
    }
    if !["flat_endmill", "single_flute_endmill"].contains(&input.cutter_family.as_str()) {
        return Ok(preserve("unsupported_generic_entry_tool"));
    }
    let angle = context["angle_deg"].as_f64();
    let low = context["min_center_diameter_mm"].as_f64();
    let high = context["max_center_diameter_mm"].as_f64();
    let taper = context["taper_angle_deg"].as_f64();
    let step = context
        .get("max_stepdown_mm")
        .filter(|value| !value.is_null());
    if angle.is_none_or(|angle| {
        !angle.is_finite() || !(0.0 < angle && angle <= SHALLOW_RAMP_MAX_ANGLE_DEG)
    }) {
        return Ok(preserve("requires_shallow_nominal_angle_in_0_to_3_degrees"));
    }
    if low.is_none_or(|v| !v.is_finite() || v <= 0.0)
        || high.is_none_or(|v| !v.is_finite() || low.unwrap() > v)
    {
        return Ok(preserve("requires_positive_ordered_center_diameter_bounds"));
    }
    if taper.is_none_or(|v| !v.is_finite() || !(0.0..90.0).contains(&v)) {
        return Ok(preserve("requires_known_nonnegative_taper_angle"));
    }
    if step.is_some_and(|value| value.as_f64().is_none_or(|v| !v.is_finite() || v <= 0.0)) {
        return Ok(preserve("invalid_maximum_ramp_stepdown"));
    }
    for value in [
        input.cutter_diameter_mm,
        input.slotting_feed_mm_min,
        input.axial_feed_ceiling_mm_min,
        input.machine_feed_ceiling_mm_min,
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(FeedsError::new(
                "Ramp reference feeds and cutter diameter must be finite and positive",
            ));
        }
    }
    if !input.slotting_reference_valid {
        return Ok(preserve(
            "no_valid_full_width_slotting_reference_at_entry_pitch",
        ));
    }
    let (angle, low, high, taper) = (angle.unwrap(), low.unwrap(), high.unwrap(), taper.unwrap());
    let slope = angle.to_radians().tan();
    let coupling = slope * taper.to_radians().tan();
    if coupling >= 1.0 {
        return Ok(preserve("incompatible_nominal_and_taper_angles"));
    }
    let mut pitch = std::f64::consts::PI * high * slope / (1.0 - coupling.powi(2)).sqrt();
    if let Some(step) = step {
        pitch = pitch.min(step.as_f64().unwrap());
    }
    if !pitch.is_finite() || pitch <= 0.0 {
        return Ok(preserve("invalid_configured_pitch_envelope"));
    }
    let axial_angle = (pitch / (std::f64::consts::PI * low)).atan().to_degrees();
    if axial_angle >= 90.0 {
        return Ok(preserve("invalid_configured_axial_angle_envelope"));
    }
    let factor = low / (low + input.cutter_diameter_mm);
    let selected = select_ramp_feed(&RampFeedInput {
        cutting_feed_ceiling_mm_min: input.slotting_feed_mm_min * factor,
        axial_feed_ceiling_mm_min: input.axial_feed_ceiling_mm_min,
        ramp_angle_deg: axial_angle,
        machine_feed_ceiling_mm_min: input.machine_feed_ceiling_mm_min,
        tool_feed_ceiling_mm_min: None,
        tool_max_ramp_angle_deg: None,
    })?;
    let mut result = serde_json::to_value(&selected).unwrap();
    let fields = json!({"status":"estimated","reason":"generic_shallow_helix_assumption",
        "basis":"reduced_slotting_profile_configured_helix_envelope","source_feed_mm_min":source,
        "slotting_feed_reference_mm_min":input.slotting_feed_mm_min,"slotting_feed_reference":"peripheral_xy_at_cutting_rpm",
        "slotting_feed_fraction":1.0,"circular_feed_factor":factor,"nominal_ramp_angle_deg":angle,
        "min_center_diameter_mm":low,"max_center_diameter_mm":high,"taper_angle_deg":taper,
        "pitch_ceiling_mm_per_orbit":pitch,"geometry_basis":"configured_bounds_assumption",
        "generic_center_cutting_assumed":true,"axial_feed_basis":"engine_plunge_heuristic",
        "axial_feed_is_upper_bound":true,"cutting_feed_ratio":selected.path_feed_mm_min / input.slotting_feed_mm_min});
    result
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    Ok(result)
}
