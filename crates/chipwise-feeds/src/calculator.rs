//! High-level policy over explicit snapshots; never resolves a profile by path.
use crate::cutting_speed::{resolve_adjusted_automatic_surface_speed, AutomaticSpeedOptions};
use crate::drill_feeds::{
    drill_feed_floor, generic_drill_feed, python_g, slowed_feed_reason, MIN_DRILL_CHIP_PER_LIP_MM,
};
use crate::engine::recommend_cut;
use crate::holemaking::{deep_hole_derating, pilot_plan};
use crate::models::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, f64::consts::PI, sync::OnceLock};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DefaultResolution {
    pub label: String,
    pub base_range: Range,
    pub final_range: Range,
    pub material_name: String,
    pub tool_material: String,
    pub family_scale: f64,
    pub tool_scale: f64,
    pub strategy_scale: f64,
    pub exact_override: Option<Range>,
    pub input_source: String,
    pub note: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CalculationOptions {
    pub doc_mm: Range,
    pub woc_mm: Range,
    #[serde(default)]
    pub surface_speed: Option<Range>,
    #[serde(default)]
    pub chipload: Option<Range>,
    #[serde(default)]
    pub max_deflection_mm: Option<f64>,
    #[serde(default)]
    pub rpm_cap: Option<f64>,
    #[serde(default)]
    pub seed: i64,
    #[serde(default = "default_restarts")]
    pub restarts: usize,
    #[serde(default)]
    pub radial_chip_thinning: Option<bool>,
    #[serde(default = "default_workholding")]
    pub workholding_mode: String,
    #[serde(default)]
    pub max_cusp_height_mm: Option<f64>,
    #[serde(default)]
    pub min_relative_tool_life: Option<f64>,
    #[serde(default)]
    pub deflection_policy: Option<String>,
    #[serde(default)]
    pub max_bending_stress_mpa: Option<f64>,
    #[serde(default)]
    pub pilot_diameter_mm: Option<f64>,
}
fn default_restarts() -> usize {
    48
}
fn default_workholding() -> String {
    "normal".into()
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DefaultOptions {
    pub surface_speed: Option<Range>,
    pub chipload: Option<Range>,
}
impl Default for CalculationOptions {
    fn default() -> Self {
        Self {
            doc_mm: Range::fixed(1.0),
            woc_mm: Range::fixed(1.0),
            surface_speed: None,
            chipload: None,
            max_deflection_mm: None,
            rpm_cap: None,
            seed: 0,
            restarts: 48,
            radial_chip_thinning: None,
            workholding_mode: "normal".into(),
            max_cusp_height_mm: None,
            min_relative_tool_life: None,
            deflection_policy: None,
            max_bending_stress_mpa: None,
            pilot_diameter_mm: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CalculationOutcome {
    pub result: Option<CutResult>,
    pub error: Option<String>,
    pub defaults: BTreeMap<String, DefaultResolution>,
    pub request: RecommendationRequest,
    pub best_attempt: Option<CutResult>,
    pub warnings: Vec<String>,
    /// The warnings the user can act on, as numbers. Adapters in this
    /// process read them; the native protocol keeps its frozen fields.
    #[serde(default, skip_serializing)]
    pub causes: Vec<Cause>,
}
pub fn resolve_defaults(
    profiles: &ProfileSnapshot,
    options: &DefaultOptions,
) -> Result<BTreeMap<String, DefaultResolution>, FeedsError> {
    profiles.validate()?;
    let machine = &profiles.machine;
    let tool = &profiles.tool;
    let material = &profiles.material;
    let strategy = profiles
        .strategy
        .as_ref()
        .ok_or_else(|| FeedsError::new("calculation requires an explicit strategy"))?;
    let stored = tool.material_overrides.get(&material.name.to_lowercase());
    let speed_exact = stored.and_then(|o| o.surface_speed_m_min);
    let chip_exact = stored.and_then(|o| o.chipload_mm);
    if tool.family == "face_mill" {
        let mut result = BTreeMap::new();
        for (key, label, explicit, stored, scale) in [
            (
                "surface_speed",
                "Surface Speed",
                options.surface_speed,
                speed_exact,
                strategy.surface_speed_scale,
            ),
            (
                "chipload",
                "Chipload",
                options.chipload,
                chip_exact,
                strategy.chipload_scale,
            ),
        ] {
            let value=explicit.or(stored).ok_or_else(||FeedsError::new(format!("face mill requires explicit {key} or a tool-specific material override; generic end-mill defaults are not applicable")))?;
            result.insert(
                key.into(),
                DefaultResolution {
                    label: label.into(),
                    base_range: value,
                    final_range: if explicit.is_some() {
                        value
                    } else {
                        value.scaled(scale)
                    },
                    material_name: material.name.clone(),
                    tool_material: tool.tool_material.clone(),
                    family_scale: 1.0,
                    tool_scale: 1.0,
                    strategy_scale: if explicit.is_some() { 1.0 } else { scale },
                    exact_override: stored,
                    input_source: if explicit.is_some() {
                        "explicit"
                    } else {
                        "profile"
                    }
                    .into(),
                    note: None,
                },
            );
        }
        validate_defaults(&result)?;
        return Ok(result);
    }
    let family_adjustment = profiles
        .family
        .material_adjustments
        .get(&material.name.to_lowercase())
        .copied()
        .unwrap_or_default();
    let tool_adjustment = tool
        .material_adjustments
        .get(&material.name.to_lowercase())
        .copied()
        .unwrap_or_default();
    let tooling = material
        .tooling
        .get(&tool.tool_material.to_lowercase())
        .ok_or_else(|| {
            FeedsError::new(format!(
                "no {} cutting data for {}; supply explicit surface speed and chipload",
                tool.tool_material, material.name
            ))
        })?;
    let surface_base = Range {
        minimum: tooling.surface_speed_m_min.minimum,
        maximum: tooling
            .surface_speed_m_min
            .minimum
            .max(tooling.surface_speed_m_min.maximum * machine.surface_speed_scale),
    };
    let edges = if profiles.family.geometry == "drill" {
        tool.flutes.max(1) as f64
    } else {
        1.0
    };
    let chip_min = tooling.chipload_ratio.minimum * tool.diameter_mm * edges;
    let mut chip_base = Range {
        minimum: chip_min,
        maximum: chip_min.max(
            tooling.chipload_ratio.maximum * tool.diameter_mm * machine.chipload_scale * edges,
        ),
    };
    let (mut chip_source, mut chip_note) = ("profile", None);
    if tool.family == "drill" {
        if let Ok(feed) = generic_drill_feed(tool, &material.name) {
            chip_base = Range {
                minimum: feed.feed_per_rev_mm.minimum,
                maximum: feed
                    .feed_per_rev_mm
                    .minimum
                    .max(feed.feed_per_rev_mm.maximum * machine.chipload_scale),
            };
            chip_source = "drill_feed_table";
            chip_note = Some(format!("Drill feed from {}.", feed.text()));
        }
    }
    let mut result = BTreeMap::new();
    result.insert(
        "surface_speed".into(),
        DefaultResolution {
            label: "Surface Speed".into(),
            base_range: surface_base,
            final_range: speed_exact
                .unwrap_or_else(|| {
                    surface_base.scaled(
                        family_adjustment.surface_speed_scale * tool_adjustment.surface_speed_scale,
                    )
                })
                .scaled(strategy.surface_speed_scale),
            material_name: material.name.clone(),
            tool_material: tool.tool_material.clone(),
            family_scale: family_adjustment.surface_speed_scale,
            tool_scale: tool_adjustment.surface_speed_scale,
            strategy_scale: strategy.surface_speed_scale,
            exact_override: speed_exact,
            input_source: "profile".into(),
            note: None,
        },
    );
    result.insert(
        "chipload".into(),
        DefaultResolution {
            label: if profiles.family.geometry == "drill" {
                "Feed per Revolution"
            } else {
                "Chipload"
            }
            .into(),
            base_range: chip_base,
            final_range: chip_exact
                .unwrap_or_else(|| {
                    chip_base
                        .scaled(family_adjustment.chipload_scale * tool_adjustment.chipload_scale)
                })
                .scaled(strategy.chipload_scale),
            material_name: material.name.clone(),
            tool_material: tool.tool_material.clone(),
            family_scale: family_adjustment.chipload_scale,
            tool_scale: tool_adjustment.chipload_scale,
            strategy_scale: strategy.chipload_scale,
            exact_override: chip_exact,
            input_source: if chip_exact.is_some() {
                "profile"
            } else {
                chip_source
            }
            .into(),
            note: if chip_exact.is_some() {
                None
            } else {
                chip_note
            },
        },
    );
    validate_defaults(&result)?;
    Ok(result)
}
fn validate_defaults(defaults: &BTreeMap<String, DefaultResolution>) -> Result<(), FeedsError> {
    for (key, resolution) in defaults {
        resolution
            .base_range
            .validate_positive(&format!("{key} base"))?;
        resolution
            .final_range
            .validate_positive(&format!("{key} resolved"))?;
    }
    Ok(())
}

pub fn resolve_surface_speed(
    profiles: &ProfileSnapshot,
    defaults: &BTreeMap<String, DefaultResolution>,
    surface_speed: Option<Range>,
) -> Result<(Range, Vec<String>), FeedsError> {
    resolve_adjusted_surface_speed(
        profiles,
        defaults,
        surface_speed,
        RangeAdjustment::default(),
    )
    .effective
}

#[derive(Clone, Copy)]
pub(crate) struct RangeAdjustment {
    pub window: Option<Range>,
    pub scale: f64,
}

impl Default for RangeAdjustment {
    fn default() -> Self {
        Self {
            window: None,
            scale: 1.0,
        }
    }
}

impl RangeAdjustment {
    pub fn apply(self, range: Range) -> Range {
        let range = match self.window {
            Some(window) if range.minimum < range.maximum => Range {
                minimum: if window.minimum == 0.0 {
                    range.minimum
                } else {
                    range.minimum + range.span() * window.minimum
                },
                maximum: if window.maximum == 1.0 {
                    range.maximum
                } else {
                    range.minimum + range.span() * window.maximum
                },
            },
            _ => range,
        };
        if self.scale == 1.0 {
            range
        } else {
            range.scaled(self.scale)
        }
    }

    fn is_active(self) -> bool {
        self.window.is_some() || self.scale != 1.0
    }
}

pub(crate) struct AdjustedSurfaceSpeed {
    pub source: Range,
    pub effective: Result<(Range, Vec<String>), FeedsError>,
    pub causes: Vec<Cause>,
}

pub(crate) fn resolve_adjusted_surface_speed(
    profiles: &ProfileSnapshot,
    defaults: &BTreeMap<String, DefaultResolution>,
    surface_speed: Option<Range>,
    adjustment: RangeAdjustment,
) -> AdjustedSurfaceSpeed {
    if let Some(range) = surface_speed {
        let range = adjustment.apply(range);
        return AdjustedSurfaceSpeed {
            source: range,
            effective: Ok((range, vec![])),
            causes: vec![],
        };
    }
    let mut warnings = Vec::new();
    if ["drill", "spot_drill"].contains(&profiles.tool.family.as_str()) {
        let mut drill_range = None;
        match resolve_adjusted_automatic_surface_speed(
            profiles,
            &AutomaticSpeedOptions::default(),
            |range| {
                let range = adjustment.apply(range);
                drill_range = Some(range);
                range
            },
        ) {
            Ok(resolution) => {
                let (warnings, causes) = resolution.messages();
                return AdjustedSurfaceSpeed {
                    source: resolution.source_range_m_min,
                    effective: Ok((resolution.surface_speed_m_min, warnings)),
                    causes,
                };
            }
            Err(error) if error.kind == "DrillBelowSpindleMinimum" => {
                return AdjustedSurfaceSpeed {
                    source: drill_range.expect("drill minimum error follows source resolution"),
                    effective: Err(error),
                    causes: vec![],
                };
            }
            Err(error) => warnings.push(format!(
                "Drilling speed table unavailable ({}); using the milling profile range.",
                error.message
            )),
        }
    }
    let milling_range = adjustment.apply(defaults["surface_speed"].final_range);
    let mut causes = Vec::new();
    let effective = if let Some(limited) =
        machine_limited_surface_speed(milling_range, &profiles.tool, &profiles.machine)
    {
        let rpm = profiles.machine.max_rpm;
        let maximum = limited.maximum;
        if let Some(cause) = Cause::spindle_limit(rpm, maximum, milling_range.minimum) {
            cause.emit(&mut warnings, &mut causes);
        } else {
            warnings.push(format!(
                "Spindle maximum {rpm:.0} rpm lowers the profile's upper cutting speed bound from {:.1} to {maximum:.1} m/min.",
                milling_range.maximum
            ));
        }
        limited
    } else {
        milling_range
    };
    AdjustedSurfaceSpeed {
        source: milling_range,
        effective: Ok((effective, warnings)),
        causes,
    }
}
pub fn machine_limited_surface_speed(
    range: Range,
    tool: &ToolProfile,
    machine: &MachineProfile,
) -> Option<Range> {
    let high = PI * tool.diameter_mm * machine.max_rpm / 1000.0;
    if high >= range.maximum {
        None
    } else {
        Some(Range {
            minimum: range.minimum.min(high),
            maximum: high.max(0.001),
        })
    }
}
pub fn slowed_surface_speed(
    range: Range,
    tool: &ToolProfile,
    machine: &MachineProfile,
) -> Option<Range> {
    let limited = machine_limited_surface_speed(range, tool, machine)?;
    let peak = machine
        .speed_ranges
        .iter()
        .map(|r| r.peak_torque_rpm)
        .reduce(f64::min)
        .unwrap_or(machine.peak_torque_rpm);
    let floor_rpm = machine.min_rpm.max(peak);
    if floor_rpm >= machine.max_rpm {
        return None;
    }
    let floor = PI * tool.diameter_mm * floor_rpm / 1000.0;
    if floor >= limited.minimum {
        None
    } else {
        Some(Range {
            minimum: floor,
            maximum: limited.maximum,
        })
    }
}
pub fn slowed_speed_warning(range: Range, tool: &ToolProfile, machine: &MachineProfile) -> String {
    let rpm = range.minimum * 1000.0 / (PI * tool.diameter_mm);
    format!(
        "No cut fits in the spindle-limited speed range (up to {:.0} rpm). The speed may drop to {rpm:.0} rpm ({:.0} m/min), where the spindle has more torque.",
        machine.max_rpm, range.minimum
    )
}
/// No cut fit in the speeds `searched`, so speed may drop to `slowed`.
pub(crate) fn slowed_speed_cause(
    searched: Range,
    slowed: Range,
    tool: &ToolProfile,
    machine: &MachineProfile,
) -> Cause {
    Cause::new(
        CauseCode::SpindleSlowed,
        slowed.minimum,
        searched.minimum,
        Some(machine.max_rpm),
        slowed_speed_warning(slowed, tool, machine),
    )
}

pub fn calculate(
    profiles: &ProfileSnapshot,
    options: &CalculationOptions,
) -> Result<CalculationOutcome, FeedsError> {
    calculate_adjusted(
        profiles,
        options,
        RangeAdjustment::default(),
        RangeAdjustment::default(),
    )
}

pub(crate) fn calculate_adjusted(
    profiles: &ProfileSnapshot,
    options: &CalculationOptions,
    surface_adjustment: RangeAdjustment,
    chip_adjustment: RangeAdjustment,
) -> Result<CalculationOutcome, FeedsError> {
    let mut profiles = profiles.clone();
    if let Some(cap) = options.rpm_cap {
        profiles.machine.max_rpm = profiles.machine.max_rpm.min(cap);
    }
    let mut defaults = resolve_defaults(
        &profiles,
        &DefaultOptions {
            surface_speed: options.surface_speed,
            chipload: options.chipload,
        },
    )?;
    let surface_resolution = resolve_adjusted_surface_speed(
        &profiles,
        &defaults,
        options.surface_speed,
        surface_adjustment,
    );
    if surface_adjustment.is_active() {
        defaults.get_mut("surface_speed").unwrap().final_range = surface_resolution.source;
    }
    let mut causes = surface_resolution.causes;
    let (resolved_surface, mut warnings, speed_error) = match surface_resolution.effective {
        Ok((range, warnings)) => (range, warnings, None),
        Err(error) => (
            Range::fixed(PI * profiles.tool.diameter_mm * profiles.machine.min_rpm / 1000.0),
            vec![],
            Some(error.message),
        ),
    };
    warnings.extend(builtin_override_notes(&profiles));
    let mut surface = resolved_surface;
    let mut chip =
        chip_adjustment.apply(options.chipload.unwrap_or(defaults["chipload"].final_range));
    if chip_adjustment.is_active() {
        defaults.get_mut("chipload").unwrap().final_range = chip;
    }
    let mut drill_feed_low = None;
    if ["drill", "spot_drill"].contains(&profiles.tool.family.as_str()) {
        let derating = deep_hole_derating(options.doc_mm.maximum, profiles.tool.diameter_mm)?;
        if derating.surface_speed_scale < 1.0 || derating.feed_scale < 1.0 {
            if options.surface_speed.is_none() {
                surface = surface.scaled(derating.surface_speed_scale);
            }
            if options.chipload.is_none() {
                chip = chip.scaled(derating.feed_scale);
            }
            warnings.push(format!("Hole depth {:.1}xD: speed x{:.2}, feed x{:.2} (deep-hole table; explicit inputs are not derated). Use a peck cycle and clear chips.{}",derating.depth_to_diameter,derating.surface_speed_scale,derating.feed_scale,if derating.beyond_table{" Depth exceeds the 6xD table; consider a parabolic or long-series drill."}else{""}));
        }
        // The drill table's low bound is already half the printed speed.
        // Coolant and depth derates stack below it, where a drill rubs and
        // work-hardens stainless steel rather than cutting, so automatic
        // speed there stops at that bound unless the spindle's top speed
        // holds it lower.
        if let Some(floor) = crate::cutting_speed::drill_table_minimum(&profiles).filter(|&floor| {
            options.surface_speed.is_none()
                && profiles.tool.family == "drill"
                && surface.minimum < floor
                && floor * 1000.0 / (PI * profiles.tool.diameter_mm) <= profiles.machine.max_rpm
        }) {
            surface = Range {
                minimum: floor,
                maximum: surface.maximum.max(floor),
            };
            warnings.push(format!(
                "Drilling speed is held at the table's low bound of {floor:.2} m/min: slower, the drill rubs and work-hardens stainless steel."
            ));
        }
        if let Some(pilot) = options.pilot_diameter_mm {
            if profiles.tool.family == "drill" && pilot > 0.0 && pilot < profiles.tool.diameter_mm {
                let ring = 1.0 - (pilot / profiles.tool.diameter_mm).powi(2);
                warnings.push(format!("Drill opens a {} mm pilot hole: torque and thrust are for the ring outside it, {:.0}% of the solid hole's torque at the same feed.",python_g(pilot),ring*100.0));
            }
        }
        if options.chipload.is_none() {
            if let Some(note) = &defaults["chipload"].note {
                warnings.push(note.clone());
            }
            drill_feed_low = Some(chip.minimum);
            if chip_adjustment.window.is_none() {
                chip.minimum = chip.minimum.min(drill_feed_floor(&profiles.tool));
            }
        }
    }
    let strategy = profiles
        .strategy
        .as_ref()
        .ok_or_else(|| FeedsError::new("calculation requires an explicit strategy"))?;
    let constraints = CutConstraints {
        doc_mm: options.doc_mm,
        woc_mm: options.woc_mm,
        surface_speed_m_min: surface,
        chipload_mm: chip,
        adaptive: strategy.adaptive,
        plunge_rate_scale: strategy.plunge_rate_scale,
        max_deflection_mm: Some(
            options
                .max_deflection_mm
                .unwrap_or(profiles.tool.max_deflection_mm * strategy.resolved_deflection_scale()),
        ),
        radial_chip_thinning: Some(
            options
                .radial_chip_thinning
                .unwrap_or(strategy.resolved_radial_chip_thinning()),
        ),
        enforce_min_chip_thickness: false,
        max_cutting_force_n: None,
        max_cusp_height_mm: options.max_cusp_height_mm,
        min_relative_tool_life: options.min_relative_tool_life,
        deflection_policy: options
            .deflection_policy
            .clone()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| strategy.resolved_deflection_policy().into()),
        max_bending_stress_mpa: options.max_bending_stress_mpa,
        pilot_diameter_mm: options.pilot_diameter_mm,
    };
    let request = RecommendationRequest {
        profiles,
        constraints,
        seed: options.seed,
        restarts: options.restarts,
        initialization_tries: 64,
        workholding_mode: options.workholding_mode.clone(),
    };
    if let Some(error) = speed_error {
        return Ok(CalculationOutcome {
            result: None,
            error: Some(error),
            defaults,
            request,
            best_attempt: None,
            warnings,
            causes,
        });
    }
    let failure = match recommend_cut(&request) {
        Ok(result) => {
            if let Some(low) = drill_feed_low {
                if result.chipload_mm < low * (1.0 - 1e-9) {
                    warnings.push(format!("Drill feed {:.3} mm/rev is below the {low:.3} mm/rev its feed data starts at, {}. Each lip still takes at least a {MIN_DRILL_CHIP_PER_LIP_MM} mm chip.",result.chipload_mm,slowed_feed_reason(&result)));
                }
            }
            Cause::append(&mut warnings, &mut causes, &result);
            return Ok(CalculationOutcome {
                result: Some(result),
                error: None,
                defaults,
                request,
                best_attempt: None,
                warnings,
                causes,
            });
        }
        Err(error) => {
            let best = error.best_attempt.as_deref().cloned();
            let advice = drill_pilot_advice(&request, best.as_ref());
            CalculationOutcome {
                result: None,
                error: Some(error.message + &advice),
                defaults,
                request,
                best_attempt: best,
                warnings,
                causes,
            }
        }
    };
    if options.surface_speed.is_some()
        || ["drill", "spot_drill"].contains(&failure.request.profiles.tool.family.as_str())
    {
        return Ok(failure);
    }
    let p = &failure.request.profiles;
    let Some(slowed) = slowed_surface_speed(
        failure.defaults["surface_speed"].final_range,
        &p.tool,
        &p.machine,
    ) else {
        return Ok(failure);
    };
    let mut slow_request = failure.request.clone();
    slow_request.constraints.surface_speed_m_min = slowed;
    let Ok(result) = recommend_cut(&slow_request) else {
        return Ok(failure);
    };
    let cause = slowed_speed_cause(
        failure.request.constraints.surface_speed_m_min,
        slowed,
        &p.tool,
        &p.machine,
    );
    let mut warnings = failure.warnings;
    let mut causes = failure.causes;
    cause.emit(&mut warnings, &mut causes);
    Cause::append(&mut warnings, &mut causes, &result);
    Ok(CalculationOutcome {
        result: Some(result),
        error: None,
        defaults: failure.defaults,
        request: slow_request,
        best_attempt: None,
        warnings,
        causes,
    })
}
pub(crate) fn drill_pilot_advice(
    request: &RecommendationRequest,
    best: Option<&CutResult>,
) -> String {
    if request.profiles.tool.family != "drill" {
        return String::new();
    }
    let Some(best) = best else {
        return String::new();
    };
    if !best.violations.contains_key("torque_max") {
        return String::new();
    }
    match pilot_plan(&request.profiles.machine,request.profiles.tool.diameter_mm,best.torque_nm,best.rpm,request.constraints.pilot_diameter_mm,4) {
        Some(plan)=>format!(". To drill it: {}, or use a smaller drill.",plan.text()),
        None=>". Stepping the hole up would take more than four drills: mill it or use a smaller drill.".into(),
    }
}

fn builtins() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("tables/builtin_profiles.json"))
            .expect("bundled profile baselines")
    })
}

/// Return a material from the bundled calculator catalog.
pub fn builtin_material(name: &str) -> Option<MaterialProfile> {
    serde_json::from_value(builtins().get("materials")?.get(name)?.clone()).ok()
}

/// Return a tool family from the bundled calculator catalog.
pub fn builtin_tool_family(name: &str) -> Option<ToolFamilyProfile> {
    serde_json::from_value(builtins().get("tool_families")?.get(name)?.clone()).ok()
}

/// Return a strategy from the bundled calculator catalog.
pub fn builtin_strategy(name: &str) -> Option<StrategyProfile> {
    serde_json::from_value(builtins().get("strategies")?.get(name)?.clone()).ok()
}
fn builtin_override_notes(profiles: &ProfileSnapshot) -> Vec<String> {
    let mut notes = Vec::new();
    let mut strategy = profiles
        .strategy
        .as_ref()
        .map(|s| serde_json::to_value(s).unwrap());
    if let (Some(value), Some(s)) = (&mut strategy, &profiles.strategy) {
        value["deflection_policy"] = s.resolved_deflection_policy().into();
        value["deflection_scale"] = s.resolved_deflection_scale().into();
        value["radial_chip_thinning"] = s.resolved_radial_chip_thinning().into();
    }
    for (kind, label, name, ours) in [
        (
            "materials",
            "material",
            profiles.material.name.as_str(),
            Some(serde_json::to_value(&profiles.material).unwrap()),
        ),
        (
            "strategies",
            "strategy",
            profiles.strategy.as_ref().map_or("", |s| s.name.as_str()),
            strategy,
        ),
        (
            "tool_families",
            "tool family",
            profiles.family.name.as_str(),
            Some(serde_json::to_value(&profiles.family).unwrap()),
        ),
    ] {
        let Some(ours) = ours else {
            continue;
        };
        let mut baseline = builtins()[kind][name].clone();
        if baseline.is_null() {
            continue;
        }
        if kind == "strategies" {
            let s: StrategyProfile = serde_json::from_value(baseline.clone()).unwrap();
            baseline["deflection_policy"] = s.resolved_deflection_policy().into();
            baseline["deflection_scale"] = s.resolved_deflection_scale().into();
            baseline["radial_chip_thinning"] = s.resolved_radial_chip_thinning().into();
        }
        // Keep the Python dataclass field order in diagnostic text.
        let fields: Vec<&str> = match kind {
            "strategies" => vec![
                "adaptive",
                "surface_speed_scale",
                "chipload_scale",
                "plunge_rate_scale",
                "deflection_scale",
                "deflection_policy",
                "radial_chip_thinning",
            ],
            "materials" => vec![
                "unit_power_kw_per_cm3_min",
                "tooling",
                "chip_thickness_exponent",
            ],
            _ => vec!["geometry", "ballnose", "material_adjustments"],
        };
        let differences: Vec<String> = fields
            .into_iter()
            .filter(|key| ours[*key] != baseline[*key])
            .map(|key| {
                let label = match key {
                    "unit_power_kw_per_cm3_min" => "unit power".into(),
                    "chip_thickness_exponent" => "chip-thickness exponent".into(),
                    "tooling" => "cutting speeds and chiploads".into(),
                    _ => key.replace('_', " "),
                };
                match (ours[key].as_f64(), baseline[key].as_f64()) {
                    (Some(a), Some(b)) => {
                        format!("{label} {} (built-in {})", python_g(a), python_g(b))
                    }
                    _ => {
                        if ours[key].is_string() && baseline[key].is_string() {
                            format!(
                                "{label} {} (built-in {})",
                                ours[key].as_str().unwrap(),
                                baseline[key].as_str().unwrap()
                            )
                        } else if let (Some(a), Some(b)) =
                            (ours[key].as_bool(), baseline[key].as_bool())
                        {
                            format!(
                                "{label} {} (built-in {})",
                                if a { "True" } else { "False" },
                                if b { "True" } else { "False" }
                            )
                        } else {
                            label
                        }
                    }
                }
            })
            .collect();
        if !differences.is_empty() {
            notes.push(format!("Using {label} '{name}' from a profile file outside chipwise instead of chipwise's built-in; they differ in {}. Use the built-in profile, or keep the copy if the change is intended.",differences.join("; ")));
        }
    }
    let unknown: Vec<_> = profiles
        .family
        .material_adjustments
        .keys()
        .filter(|name| builtins()["materials"][*name].is_null())
        .cloned()
        .collect();
    if !unknown.is_empty() {
        notes.push(format!("Tool family '{}' has material adjustments for {}, which name no material profile, so they are never applied. Rename them to a material profile name, such as a36_hot_rolled.",profiles.family.name,unknown.join(", ")));
    }
    notes
}
