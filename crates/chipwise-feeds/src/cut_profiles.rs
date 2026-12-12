//! Explicit cutting policy. Operation context suggests a profile; it never
//! reconstructs stock or changes a user's selected profile.
use crate::calculator::{
    CalculationOptions, CalculationOutcome, DefaultOptions, RangeAdjustment,
    machine_limited_surface_speed, resolve_adjusted_surface_speed, resolve_defaults,
    slowed_speed_cause,
};
use crate::coolant::{CoolantMode, coolant_for_cut, is_plastics};
use crate::cutting_speed::{AutomaticSpeedOptions, resolve_adjusted_automatic_surface_speed};
use crate::engine::{engaged_geometry, recommend_profile_cut, stress_limit};
use crate::explain::explain_outcome;
use crate::facing_limits::{FacingLimitInput, resolve_facing_limits};
use crate::holemaking::deep_hole_derating;
use crate::intent::{CutIntent, IntentOutcome};
use crate::models::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::OnceLock;

pub const PROFILE_POLICY_VERSION: &str = "cut-profile-policy-v1";
pub const LOAD_CURVE_VERSION: &str = "profile-force-budget-v1";

/// Whether a material and resolved cut profile use plastics finish defaults.
pub fn plastic_finish_profile(material: &str, profile: &str) -> bool {
    is_finish_profile(profile) && is_plastics(material)
}

fn is_finish_profile(profile: &str) -> bool {
    matches!(
        profile,
        "wall_finishing" | "floor_finishing" | "surface_finishing" | "chamfering"
    )
}

/// This one catalogue is also returned to headless adapters for UI rendering.
pub fn cut_profile_catalog() -> Value {
    catalog().clone()
}

fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("tables/cut_profiles.json")).unwrap())
}

fn family_key(family: &str) -> &str {
    match family {
        "right_hand_tap" | "left_hand_tap" | "tapping" => "tap",
        "threadmill" => "thread_mill",
        _ => family,
    }
}

fn compatible(profile: &Value, family: &str) -> bool {
    profile["families"]
        .as_array()
        .is_some_and(|families| families.iter().any(|v| v == family || v == "*"))
}

pub fn resolve_cut_profile(
    operation: &str,
    cutter_family: &str,
    requested: &str,
) -> Result<Value, FeedsError> {
    let catalog = cut_profile_catalog();
    let profiles = catalog["profiles"].as_array().unwrap();
    let operation = operation.trim().to_ascii_lowercase();
    let family = family_key(cutter_family);
    let by_id = |id: &str| profiles.iter().find(|p| p["id"] == id);
    let operation_suggestion = catalog["suggestion_rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| {
            rule["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == &operation)
                && by_id(rule["profile"].as_str().unwrap()).is_some_and(|p| compatible(p, family))
        })
        .and_then(|r| r["profile"].as_str());
    let suggested = operation_suggestion
        .or_else(|| {
            if operation.is_empty() {
                catalog["family_defaults"][family].as_str()
            } else {
                None
            }
        })
        .unwrap_or("source_data");
    let selected = if requested == "auto" {
        suggested
    } else {
        requested
    };
    let profile = by_id(selected)
        .ok_or_else(|| FeedsError::new(format!("unknown cutting profile: {requested}")))?;
    if !compatible(profile, family) {
        return Err(FeedsError::new(format!(
            "cutting profile {selected} does not support cutter family {cutter_family}"
        )));
    }
    Ok(json!({
        "requested":requested,"resolved":selected,"suggested":suggested,
        "source":if requested != "auto" {"user"} else if operation_suggestion.is_some() {"operation_context"} else if operation.is_empty() && suggested != "source_data" {"family_default"} else {"source_data"},
        "operation":operation,"cutter_family":cutter_family,"profile":profile,
        "catalog_version":catalog["catalog_version"],"policy_version":PROFILE_POLICY_VERSION,
        "stock_inferred":false
    }))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfiledOptions {
    pub operation: String,
    pub cutting_profile: String,
    pub cut_load_percent: f64,
    pub shared_force_budget_n: Option<f64>,
    pub optimize_doc: bool,
    pub optimize_woc: bool,
    pub min_doc_mm: Option<f64>,
    pub max_doc_mm: Option<f64>,
    pub max_woc_mm: Option<f64>,
    pub fixed_doc_mm: Option<f64>,
    pub fixed_woc_mm: Option<f64>,
    pub surface_speed: Option<Range>,
    pub chipload: Option<Range>,
    pub rpm_cap: Option<f64>,
    pub radial_chip_thinning: Option<bool>,
    /// Try to meet the minimum actual chip thickness within the cutting envelope.
    pub enforce_min_chip_thickness: bool,
    pub max_deflection_mm: Option<f64>,
    pub max_cusp_height_mm: Option<f64>,
    pub min_relative_tool_life: Option<f64>,
    pub max_bending_stress_mpa: Option<f64>,
    pub facing_limits: Option<Value>,
    pub pilot_diameter_mm: Option<f64>,
    pub seed: i64,
    pub restarts: usize,
    /// How hard to push automatic speeds and feeds; Normal changes nothing.
    #[serde(skip_serializing_if = "is_normal")]
    pub intent: CutIntent,
}

fn is_normal(intent: &CutIntent) -> bool {
    *intent == CutIntent::Normal
}

impl Default for ProfiledOptions {
    fn default() -> Self {
        Self {
            operation: String::new(),
            cutting_profile: "auto".into(),
            cut_load_percent: 50.0,
            shared_force_budget_n: None,
            optimize_doc: true,
            optimize_woc: true,
            min_doc_mm: None,
            max_doc_mm: None,
            max_woc_mm: None,
            fixed_doc_mm: None,
            fixed_woc_mm: None,
            surface_speed: None,
            chipload: None,
            rpm_cap: None,
            radial_chip_thinning: None,
            enforce_min_chip_thickness: false,
            max_deflection_mm: None,
            max_cusp_height_mm: None,
            min_relative_tool_life: None,
            max_bending_stress_mpa: None,
            facing_limits: None,
            pilot_diameter_mm: None,
            seed: 0,
            restarts: 16,
            intent: CutIntent::Normal,
        }
    }
}

impl ProfiledOptions {
    /// Set declared insert limits without constructing a JSON boundary object.
    pub fn set_insert_limits(
        &mut self,
        chipload: Range,
        max_doc_mm: f64,
        source: &str,
        basis: &str,
    ) {
        self.facing_limits = Some(serde_json::json!({
            "chipload_mm": chipload,
            "max_axial_doc_mm": max_doc_mm,
            "source": source,
            "basis": basis,
        }));
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfiledOutcome {
    #[serde(flatten)]
    pub calculation: CalculationOutcome,
    pub profile_resolution: Value,
    pub resolved_bounds: Value,
    pub load_diagnostics: Value,
}

fn positive(value: Option<f64>, label: &str) -> Result<(), FeedsError> {
    if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(FeedsError::new(format!(
            "{label} must be finite and positive"
        )));
    }
    Ok(())
}

pub fn cut_load_fraction(percent: f64) -> Result<f64, FeedsError> {
    if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
        return Err(FeedsError::new(
            "cut_load_percent must be between 0 and 100",
        ));
    }
    let anchors = catalog()["load_control"]["anchors"].as_array().unwrap();
    for pair in anchors.windows(2) {
        let (low, high) = (
            pair[0]["percent"].as_f64().unwrap(),
            pair[1]["percent"].as_f64().unwrap(),
        );
        if percent <= high {
            let (a, b) = (
                pair[0]["fraction"].as_f64().unwrap(),
                pair[1]["fraction"].as_f64().unwrap(),
            );
            return Ok(a + (b - a) * (percent - low) / (high - low));
        }
    }
    Ok(anchors.last().unwrap()["fraction"].as_f64().unwrap())
}

struct BoundInputs<'a> {
    label: &'a str,
    metadata: &'a Value,
    base: f64,
    hard_maximum: f64,
    minimum: Option<f64>,
    maximum: Option<f64>,
    fixed: Option<f64>,
    optimize: bool,
}

fn bound(input: BoundInputs<'_>) -> Result<(Range, &'static str), FeedsError> {
    let BoundInputs {
        label,
        metadata,
        base,
        hard_maximum,
        minimum,
        maximum,
        fixed,
        optimize,
    } = input;
    let ratio = |key: &str| metadata[key].as_f64().unwrap();
    let profile_fixed = metadata["fixed"].as_bool().unwrap_or(false);
    let full_fixed = base * ratio("assumed_ratio");
    let mut low = minimum.unwrap_or(base * ratio("minimum_ratio"));
    let high = maximum
        .unwrap_or(base * ratio("maximum_ratio"))
        .min(hard_maximum);
    // A clipped tool reach is itself a valid profile choice. An explicit user
    // minimum remains a hard requirement and is never silently reduced.
    if minimum.is_none() {
        low = low.min(high);
    }
    if high <= 0.0 || low > high {
        return Err(FeedsError::new(format!(
            "{label} minimum exceeds the usable tool/profile maximum"
        )));
    }
    if profile_fixed {
        if full_fixed > hard_maximum
            || maximum.is_some_and(|v| v < full_fixed)
            || minimum.is_some_and(|v| v > full_fixed)
            || fixed.is_some_and(|v| (v - full_fixed).abs() > 1e-9 * full_fixed.max(1.0))
        {
            return Err(FeedsError::new(format!(
                "{label} is fixed by the selected cutting profile"
            )));
        }
        return Ok((Range::fixed(full_fixed), "profile_fixed"));
    }
    if let Some(value) = fixed {
        // A known, fixed cut is an explicit input, not an optimization range.
        // Defaults may be overridden; explicit user bounds and mechanical
        // limits remain mandatory.
        if value > hard_maximum
            || minimum.is_some_and(|v| value < v)
            || maximum.is_some_and(|v| value > v)
        {
            return Err(FeedsError::new(format!(
                "fixed {label} is outside its resolved bounds"
            )));
        }
        return Ok((Range::fixed(value), "user_fixed"));
    }
    if !optimize {
        let assumed = maximum.unwrap_or(full_fixed).clamp(low, high);
        return Ok((Range::fixed(assumed), "assumed_fixed"));
    }
    Ok((Range::new(low, high)?, "optimized"))
}

/// Joint four-variable solve with a nested force budget. The full-budget
/// reference has identical cutting-data floors, hard limits and geometry to
/// every slider position. Lowering load only adds an average-force ceiling.
pub fn calculate_profiled(
    profiles: &ProfileSnapshot,
    options: &ProfiledOptions,
) -> Result<ProfiledOutcome, FeedsError> {
    calculate_profiled_adjusted(profiles, options, 1.0, 1.0)
}

/// Apply the CAM adapters' thinning defaults and retry policy to a milling cut.
pub fn calculate_profiled_with_cam_defaults(
    profiles: &ProfileSnapshot,
    mut options: ProfiledOptions,
    coolant: CoolantMode,
    adaptive: bool,
) -> Result<IntentOutcome, FeedsError> {
    let finish = is_finish_profile(&options.cutting_profile);
    let plastic_finish = plastic_finish_profile(&profiles.material.name, &options.cutting_profile);
    // Plastics use the profiled solver's minimum-chip rule and its fallback.
    options.radial_chip_thinning = (!plastic_finish).then_some(adaptive || finish);
    options.enforce_min_chip_thickness = finish && !plastic_finish;

    let mut cut = calculate_profiled_with_coolant(profiles, &options, coolant);
    if adaptive
        && options.min_doc_mm.is_some()
        && !cut.as_ref().is_ok_and(|cut| {
            cut.outcome
                .result
                .as_ref()
                .is_some_and(|result| result.valid)
        })
    {
        options.min_doc_mm = None;
        cut = calculate_profiled_with_coolant(profiles, &options, coolant);
    }
    if finish && !plastic_finish && cut.as_ref().is_ok_and(|cut| cut.outcome.result.is_none()) {
        // If compensation cannot fit the cutting envelope, try a cut whose
        // actual chip thickness can be reported in the rubbing diagnostic.
        options.radial_chip_thinning = Some(false);
        cut = calculate_profiled_with_coolant(profiles, &options, coolant);
    }
    cut
}

/// Apply the normal-intent coolant policy to a profiled cut, retaining the
/// process bounds, engaged diameter and tool-specific limits of that profile.
pub fn calculate_profiled_with_coolant(
    profiles: &ProfileSnapshot,
    options: &ProfiledOptions,
    coolant: CoolantMode,
) -> Result<IntentOutcome, FeedsError> {
    let (effect, notes) = coolant_for_cut(
        &profiles.material.name,
        &profiles.tool.tool_material,
        coolant,
    );
    let outcome =
        calculate_profiled_adjusted(profiles, options, effect.speed_scale, effect.chipload_scale)?
            .calculation;
    let explain_options = CalculationOptions {
        doc_mm: outcome.request.constraints.doc_mm,
        woc_mm: outcome.request.constraints.woc_mm,
        surface_speed: options.surface_speed,
        chipload: options.chipload,
        max_deflection_mm: options.max_deflection_mm,
        rpm_cap: options.rpm_cap,
        ..Default::default()
    };
    let mut explanations = effect.explanations;
    explanations.extend(explain_outcome(
        &outcome,
        profiles,
        &explain_options,
        Some(CutIntent::Normal),
        Some(coolant),
    )?);
    Ok(IntentOutcome {
        outcome,
        explanations,
        notes,
    })
}

fn feasible_profile_cut(
    attempt: &Result<(CutResult, Result<CutResult, FeedsError>), FeedsError>,
) -> bool {
    attempt.as_ref().is_ok_and(|(_, selected)| selected.is_ok())
}

fn calculate_profiled_adjusted(
    profiles: &ProfileSnapshot,
    options: &ProfiledOptions,
    speed_scale: f64,
    chipload_scale: f64,
) -> Result<ProfiledOutcome, FeedsError> {
    let cut = solve_profiled(profiles, options, speed_scale, chipload_scale);
    let valid = cut.as_ref().is_ok_and(|cut| {
        cut.calculation
            .result
            .as_ref()
            .is_some_and(|result| result.valid)
    });
    if valid || options.intent == CutIntent::Normal {
        return cut;
    }
    // A feel narrows the ranges the solver may use. Where that leaves no
    // valid cut, the cut runs as Normal rather than not at all.
    let normal = ProfiledOptions {
        intent: CutIntent::Normal,
        ..options.clone()
    };
    solve_profiled(profiles, &normal, speed_scale, chipload_scale)
}

fn solve_profiled(
    profiles: &ProfileSnapshot,
    options: &ProfiledOptions,
    speed_scale: f64,
    chipload_scale: f64,
) -> Result<ProfiledOutcome, FeedsError> {
    let fraction = cut_load_fraction(options.cut_load_percent)?;
    for (name, value) in [
        ("min_doc_mm", options.min_doc_mm),
        ("max_doc_mm", options.max_doc_mm),
        ("max_woc_mm", options.max_woc_mm),
        ("fixed_doc_mm", options.fixed_doc_mm),
        ("fixed_woc_mm", options.fixed_woc_mm),
        ("rpm_cap", options.rpm_cap),
        ("max_deflection_mm", options.max_deflection_mm),
        ("max_cusp_height_mm", options.max_cusp_height_mm),
        ("min_relative_tool_life", options.min_relative_tool_life),
        ("max_bending_stress_mpa", options.max_bending_stress_mpa),
        ("shared_force_budget_n", options.shared_force_budget_n),
    ] {
        positive(value, name)?;
    }
    profiles.validate()?;
    let resolution = resolve_cut_profile(
        &options.operation,
        &profiles.tool.family,
        &options.cutting_profile,
    )?;
    let profile = &resolution["profile"];
    let process = profile["process"].as_str().unwrap();
    if !["milling", "boring", "drilling"].contains(&process) {
        return Err(FeedsError::new(format!(
            "cutting profile {} requires its specialized {process} solver; no generic milling load result is available",
            resolution["resolved"].as_str().unwrap()
        )).with_kind("UnsupportedOperation"));
    }
    let mut profiles = profiles.clone();
    if let Some(cap) = options.rpm_cap {
        profiles.machine.max_rpm = profiles.machine.max_rpm.min(cap);
    }
    let (speed_window, chip_window, power_fraction) =
        crate::intent::profiled_windows(options.intent);
    if let Some(fraction) = power_fraction {
        profiles.machine.power_scale = profiles.machine.power_scale.min(fraction);
    }
    let strategy = profiles.strategy.as_ref().ok_or_else(|| {
        FeedsError::new("profiled calculation requires an explicit strategy snapshot")
    })?;
    if Some(strategy.name.as_str()) != profile["strategy_profile"].as_str() {
        return Err(FeedsError::new(format!(
            "cutting profile {} requires strategy snapshot {}",
            resolution["resolved"], profile["strategy_profile"]
        )));
    }
    let tool = &profiles.tool;
    if tool.family == "chamfer_mill"
        && (tool.included_angle_deg.is_none() || tool.tip_diameter_mm.is_none())
    {
        return Err(FeedsError::new(
            "chamfer profile requires explicit included_angle_deg and tip_diameter_mm (zero is allowed for a pointed tip)",
        ));
    }
    let diameter = tool.diameter_mm;
    let reach = tool.stickout_mm.min(
        tool.flute_length_mm
            .filter(|v| *v > 0.0)
            .unwrap_or(tool.stickout_mm),
    );
    let mut chipload = options.chipload;
    let mut doc_hard = reach;
    let doc_meta = &profile["bounds"]["doc"];
    let mut doc_base = match doc_meta["basis"].as_str().unwrap() {
        "usable_depth" => reach,
        "hole_depth" => options
            .fixed_doc_mm
            .or(options.max_doc_mm)
            .ok_or_else(|| FeedsError::new("drilling profile requires an explicit hole depth"))?,
        _ => diameter,
    };
    let mut facing_resolution = Value::Null;
    if tool.family == "face_mill" {
        let data = options.facing_limits.clone().ok_or_else(|| FeedsError::new("Needs facing limits: declare insert chipload bounds, maximum axial DOC and provenance"))?;
        let axial = data["max_axial_doc_mm"].as_f64().unwrap_or(0.0);
        let resolved = resolve_facing_limits(&FacingLimitInput {
            facing_limits: data,
            aggressiveness: 100.0,
            requested_max_doc_mm: options.max_doc_mm.unwrap_or(axial),
        })?;
        doc_base = resolved.max_axial_doc_mm;
        doc_hard = doc_hard.min(resolved.max_axial_doc_mm);
        chipload = Some(match chipload {
            Some(value) => Range::new(
                value.minimum.max(resolved.chipload_mm.minimum),
                value.maximum.min(resolved.chipload_mm.maximum),
            )?,
            None => resolved.chipload_mm,
        });
        facing_resolution = serde_json::to_value(resolved).unwrap();
    }
    let (doc, doc_role) = bound(BoundInputs {
        label: "doc_mm",
        metadata: doc_meta,
        base: doc_base,
        hard_maximum: doc_hard,
        minimum: options.min_doc_mm,
        maximum: options.max_doc_mm,
        fixed: options.fixed_doc_mm,
        optimize: options.optimize_doc,
    })?;
    let (woc, woc_role) = bound(BoundInputs {
        label: "woc_mm",
        metadata: &profile["bounds"]["woc"],
        base: diameter,
        hard_maximum: diameter,
        minimum: None,
        maximum: options.max_woc_mm,
        fixed: options.fixed_woc_mm,
        optimize: options.optimize_woc,
    })?;
    let contact_diameter = engaged_geometry(tool, &profiles.family.geometry, doc.maximum).0;
    let mut speed_profiles = profiles.clone();
    // Cutting speed is at the engaged diameter. The automatic machine cap
    // must use that same diameter, especially for a shallow ball or cone cut.
    // A variable depth uses its largest permitted contact diameter; individual
    // candidate RPM limits are still checked by the native physical model.
    speed_profiles.tool.diameter_mm = contact_diameter;
    // Process speed data must be selected before generic defaults: an
    // indexable face mill has no diameter-scaled end-mill cutting defaults.
    // Explicit user speed bounds remain authoritative and skip this route.
    let mut automatic_speed = if options.surface_speed.is_none()
        && (process == "drilling" || profile["id"] == "facing" || tool.family == "face_mill")
    {
        Some(resolve_adjusted_automatic_surface_speed(
            &profiles,
            &AutomaticSpeedOptions {
                surface_speed: None,
                rpm_cap: options.rpm_cap,
            },
            |range| range.scaled(speed_scale),
        )?)
    } else {
        None
    };
    if let Some(speed) = automatic_speed.as_mut() {
        if let Some(capped) = machine_limited_surface_speed(
            speed.surface_speed_m_min,
            &speed_profiles.tool,
            &profiles.machine,
        ) {
            speed.surface_speed_m_min = capped;
            speed.machine_limited = true;
            speed.below_source_minimum = capped.minimum < speed.source_range_m_min.minimum;
            speed.warnings.push("Spindle speed is capped using the modeled contact diameter at the maximum permitted depth.".into());
        }
        let rpm_factor = 1000.0 / (std::f64::consts::PI * contact_diameter);
        speed.min_rpm = speed.surface_speed_m_min.minimum * rpm_factor;
        speed.max_rpm = speed.surface_speed_m_min.maximum * rpm_factor;
    }
    let mut defaults = resolve_defaults(
        &profiles,
        &DefaultOptions {
            surface_speed: options.surface_speed.or_else(|| {
                automatic_speed
                    .as_ref()
                    .map(|speed| speed.surface_speed_m_min)
            }),
            chipload,
        },
    )?;
    if let Some(speed) = automatic_speed.as_ref() {
        let resolved = defaults.get_mut("surface_speed").unwrap();
        resolved.base_range = speed.source_range_m_min;
        resolved.input_source = speed.source.clone();
        resolved.note = Some(format!(
            "Automatic process speed from {} ({}); speed_resolution records process factors and spindle limits.",
            speed.source, speed.basis
        ));
    }
    let (mut surface, mut warnings, mut causes) = if let Some(speed) = automatic_speed.as_ref() {
        let (warnings, causes) = speed.messages();
        (speed.surface_speed_m_min, warnings, causes)
    } else {
        let adjusted = resolve_adjusted_surface_speed(
            &speed_profiles,
            &defaults,
            options.surface_speed,
            RangeAdjustment {
                window: None,
                scale: speed_scale,
            },
        );
        if speed_scale != 1.0 {
            defaults.get_mut("surface_speed").unwrap().final_range = adjusted.source;
        }
        let (surface, warnings) = adjusted.effective?;
        (surface, warnings, adjusted.causes)
    };
    // An intent keeps automatic speed in its preset's part of the range.
    if let Some(window) = speed_window.filter(|_| options.surface_speed.is_none()) {
        surface = RangeAdjustment {
            window: Some(window),
            scale: 1.0,
        }
        .apply(surface);
    }
    // Insert chipload limits are physical limits, including for a dry cut.
    let mut chip =
        chipload.unwrap_or_else(|| defaults["chipload"].final_range.scaled(chipload_scale));
    if let Some(window) = chip_window.filter(|_| chipload.is_none()) {
        chip = RangeAdjustment {
            window: Some(window),
            scale: 1.0,
        }
        .apply(chip);
    }
    defaults.get_mut("chipload").unwrap().final_range = chip;
    if process == "drilling" {
        let derating = deep_hole_derating(doc.maximum, diameter)?;
        if options.surface_speed.is_none() {
            surface = surface.scaled(derating.surface_speed_scale);
        }
        if chipload.is_none() {
            chip = chip.scaled(derating.feed_scale);
        }
        if derating.surface_speed_scale < 1.0 || derating.feed_scale < 1.0 {
            warnings.push(format!("Hole depth {:.1}xD: process defaults use speed x{:.2}, feed x{:.2}; the load slider does not lower these resolved floors.", derating.depth_to_diameter,derating.surface_speed_scale,derating.feed_scale));
        }
        // As in the calculator: derates stop at the drill table's low bound.
        if let Some(floor) = crate::cutting_speed::drill_table_minimum(&profiles).filter(|&floor| {
            options.surface_speed.is_none()
                && tool.family == "drill"
                && surface.minimum < floor
                && automatic_speed
                    .as_ref()
                    .is_none_or(|speed| !speed.machine_limited)
        }) {
            surface = Range {
                minimum: floor,
                maximum: surface.maximum.max(floor),
            };
            warnings.push(format!(
                "Drilling speed is held at the table's low bound of {floor:.2} m/min: slower, the drill rubs and work-hardens stainless steel."
            ));
        }
    }
    let profile_deflection_policy = strategy.resolved_deflection_policy().to_string();
    let deflection_policy = if options.max_deflection_mm.is_some() {
        "limit"
    } else {
        strategy.resolved_deflection_policy()
    }
    .to_string();
    let profile_deflection = tool.max_deflection_mm * strategy.resolved_deflection_scale();
    let deflection = options
        .max_deflection_mm
        .unwrap_or(profile_deflection)
        .min(profile_deflection);
    let plastics_finish =
        plastic_finish_profile(&profiles.material.name, profile["id"].as_str().unwrap());
    let enforce_min_chip_thickness = (plastics_finish || options.enforce_min_chip_thickness)
        && options.radial_chip_thinning != Some(false);
    let radial_chip_thinning = options
        .radial_chip_thinning
        .unwrap_or(strategy.resolved_radial_chip_thinning());
    let mut request = RecommendationRequest {
        constraints: CutConstraints {
            doc_mm: doc,
            woc_mm: woc,
            surface_speed_m_min: surface,
            chipload_mm: chip,
            adaptive: strategy.adaptive,
            plunge_rate_scale: strategy.plunge_rate_scale,
            max_deflection_mm: Some(deflection),
            radial_chip_thinning: Some(enforce_min_chip_thickness || radial_chip_thinning),
            enforce_min_chip_thickness,
            max_cutting_force_n: None,
            max_cusp_height_mm: options.max_cusp_height_mm,
            min_relative_tool_life: options.min_relative_tool_life,
            deflection_policy: profile_deflection_policy.clone(),
            max_bending_stress_mpa: None,
            pilot_diameter_mm: options.pilot_diameter_mm,
        },
        profiles,
        seed: options.seed,
        restarts: options.restarts,
        initialization_tries: 64,
        workholding_mode: "normal".into(),
    };
    let profile_stress_limit = stress_limit(&request);
    request.constraints.deflection_policy = deflection_policy.clone();
    request.constraints.max_bending_stress_mpa =
        match (options.max_bending_stress_mpa, profile_stress_limit) {
            (Some(limit), Some(hard)) => Some(limit.min(hard)),
            (Some(limit), None) => Some(limit),
            (None, hard) if deflection_policy != profile_deflection_policy => hard,
            _ => None,
        };
    let mut bounds = json!({
        "doc_mm":doc,"woc_mm":woc,"doc_role":doc_role,"woc_role":woc_role,
        "surface_speed_m_min":surface,"chipload_mm":chip,
        "max_deflection_mm":deflection,"deflection_policy":deflection_policy,
        "max_bending_stress_mpa":stress_limit(&request),
        "max_cusp_height_mm":options.max_cusp_height_mm,"min_relative_tool_life":options.min_relative_tool_life,
        "usable_tool_depth_mm":reach,"facing_limits":facing_resolution,
        "speed_cap_contact_diameter_mm":contact_diameter,
        "speed_resolution":automatic_speed,
        "engagement_basis":"selected_profile_and_explicit_inputs","stock_inferred":false
    });
    let depth_weight = profile["depth_preference_weight"].as_f64().unwrap();
    let depth_boundary_tolerance = profile["depth_boundary_utility_tolerance_fraction"]
        .as_f64()
        .unwrap_or(0.0);
    let mut load = json!({
        "version":LOAD_CURVE_VERSION,"cut_load_percent":options.cut_load_percent,
        "budget_fraction":options.shared_force_budget_n.is_none().then_some(fraction),
        "budget_basis":if options.shared_force_budget_n.is_some() {"shared_operation_force_budget"} else {"profile_reference_fraction"},
        "shared_force_budget_n":options.shared_force_budget_n,
        "metric":"modeled_average_tangential_cutting_force_n",
        "peak_force_is_budgeted":false,"workholding_capacity_verified":false,
        "reference_basis":"same_profile_full_budget_joint_solve",
        "cutting_data_floors_preserved":true,"hard_limits_preserved":true,
        "reference_force_n":null,"force_budget_n":null,"selected_force_n":null,
        "objective":profile["objective"],"depth_preference_weight":depth_weight,
        "depth_boundary_utility_tolerance_fraction":depth_boundary_tolerance
    });
    let solve = |request: &mut RecommendationRequest| {
        request.constraints.max_cutting_force_n = None;
        let reference = recommend_profile_cut(request, depth_weight, depth_boundary_tolerance)?;
        let budget = options
            .shared_force_budget_n
            .unwrap_or(reference.cutting_force_n * fraction);
        request.constraints.max_cutting_force_n = Some(budget);
        // A phase inherits a shared operation budget without applying the slider again.
        let selected = if reference.cutting_force_n <= budget {
            Ok(reference.clone())
        } else {
            recommend_profile_cut(request, depth_weight, depth_boundary_tolerance)
        };
        Ok::<_, FeedsError>((reference, selected))
    };
    let mut attempt = solve(&mut request);
    if enforce_min_chip_thickness && !feasible_profile_cut(&attempt) {
        if options.surface_speed.is_none() {
            let min_diameter = engaged_geometry(
                &request.profiles.tool,
                &request.profiles.family.geometry,
                doc.minimum,
            )
            .0;
            let spindle_floor =
                std::f64::consts::PI * min_diameter * request.profiles.machine.min_rpm / 1000.0;
            if spindle_floor < surface.minimum {
                let mut slower = request.clone();
                slower.constraints.surface_speed_m_min.minimum = spindle_floor;
                let slowed = solve(&mut slower);
                if feasible_profile_cut(&slowed) {
                    warnings.push(format!(
                        "The finish allows cutting speed below the {:.1} m/min starting range to maintain minimum chip thickness at this radial engagement.",
                        surface.minimum,
                    ));
                    request = slower;
                    attempt = slowed;
                }
            }
        }
        if !feasible_profile_cut(&attempt) {
            // Preserve the original cutting envelope for a best-effort result
            // and the modeled rubbing diagnostic when compensation cannot fit.
            let mut fallback = request.clone();
            fallback.constraints.enforce_min_chip_thickness = false;
            fallback.constraints.radial_chip_thinning =
                Some(options.radial_chip_thinning == Some(true));
            let fallback_attempt = solve(&mut fallback);
            if feasible_profile_cut(&fallback_attempt) {
                request = fallback;
                attempt = fallback_attempt;
            }
        }
    }
    // A spindle too slow for the material's speed range leaves only its top
    // speed, where the feed can outrun the machine. Then the speed may drop
    // to where the spindle has more torque, as the plain calculator does.
    // A feel first falls back to Normal, which comes here in its turn.
    if !feasible_profile_cut(&attempt)
        && options.surface_speed.is_none()
        && options.intent == CutIntent::Normal
    {
        let machine = &request.profiles.machine;
        let tool = &request.profiles.tool;
        let top = std::f64::consts::PI * tool.diameter_mm * machine.max_rpm / 1000.0;
        let peak = machine
            .speed_ranges
            .iter()
            .map(|r| r.peak_torque_rpm)
            .reduce(f64::min)
            .unwrap_or(machine.peak_torque_rpm);
        let floor = std::f64::consts::PI * tool.diameter_mm * machine.min_rpm.max(peak) / 1000.0;
        let current = request.constraints.surface_speed_m_min;
        if current.maximum >= top - 1e-6 && floor < current.minimum {
            let mut slower = request.clone();
            slower.constraints.surface_speed_m_min.minimum = floor;
            let slowed = solve(&mut slower);
            if feasible_profile_cut(&slowed) {
                let cause = slowed_speed_cause(
                    current,
                    slower.constraints.surface_speed_m_min,
                    tool,
                    machine,
                );
                cause.emit(&mut warnings, &mut causes);
                request = slower;
                attempt = slowed;
            }
        }
    }
    bounds["surface_speed_m_min"] = json!(request.constraints.surface_speed_m_min);
    let mut calculation = CalculationOutcome {
        result: None,
        error: None,
        defaults,
        request,
        best_attempt: None,
        warnings,
        causes,
    };
    let (reference, selected) = match attempt {
        Ok(results) => results,
        Err(error) => {
            calculation.error = Some(error.message);
            calculation.best_attempt = error.best_attempt.as_deref().cloned();
            load["status"] = json!("reference_infeasible");
            return Ok(ProfiledOutcome {
                calculation,
                profile_resolution: resolution,
                resolved_bounds: bounds,
                load_diagnostics: load,
            });
        }
    };
    let budget = options
        .shared_force_budget_n
        .unwrap_or(reference.cutting_force_n * fraction);
    calculation.request.constraints.max_cutting_force_n = Some(budget);
    load["reference_force_n"] = json!(reference.cutting_force_n);
    load["reference_peak_force_n"] = json!(reference.peak_cutting_force_n);
    load["reference_doc_mm"] = json!(reference.doc_mm);
    load["reference_woc_mm"] = json!(reference.woc_mm);
    load["force_budget_n"] = json!(budget);
    match selected {
        Ok(mut result) => {
            load["status"] = json!("applied");
            load["selected_force_n"] = json!(result.cutting_force_n);
            load["selected_peak_force_n"] = json!(result.peak_cutting_force_n);
            load["selected_reference_force_ratio"] =
                json!(result.cutting_force_n / load["reference_force_n"].as_f64().unwrap());
            result.workholding_diagnostics = Some(load.clone());
            Cause::append(&mut calculation.warnings, &mut calculation.causes, &result);
            calculation.result = Some(result);
        }
        Err(error) => {
            calculation.error = Some(format!(
                "The selected load budget has no feasible cut within the profile's cutting-data floors and hard limits: {}",
                error.message
            ));
            calculation.best_attempt = error.best_attempt.as_deref().cloned();
            load["status"] = json!("budget_infeasible");
        }
    }
    Ok(ProfiledOutcome {
        calculation,
        profile_resolution: resolution,
        resolved_bounds: bounds,
        load_diagnostics: load,
    })
}
