//! Native calculator inputs for the STEP CAM operation builders.
use chipwise_feeds::{
    CalculationOptions, CalculationOutcome, CoolantMode, CutPoint, CutResult, Explanation,
    IntentOutcome, IntentRequest, LimitKind, MachineProfile, MaterialProfile, ProfileSnapshot,
    ProfiledOptions, Range,
    RecommendationRequest, StrategyProfile, TappingOptions, TappingResult, ThreadMillOptions,
    ToolFamilyProfile, ToolProfile, calculate_profiled_with_coolant, calculate_tapping,
    calculate_thread_milling, calculate_with_intent, coolant_effect, evaluate_cut,
    path_feed::{PlanarFeedInput, PlanarFeedReference, Side, planar_circular_feed},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::OnceLock};
use chipwise_feeds::{EngagementRequest, deflection_limited_engagement};

pub const DEFAULT_MATERIAL: &str = "aluminum";
pub const DEFAULT_MACHINE: &str = "generic-mill";

fn long_roughing(tool: &ToolProfile, kind: &str) -> bool {
    matches!(kind, "roughing" | "adaptive" | "adaptive_pocket")
        && tool.stickout_mm > 4. * tool.diameter_mm
}

#[derive(Deserialize)]
struct Profiles {
    materials: BTreeMap<String, MaterialProfile>,
    strategies: BTreeMap<String, StrategyProfile>,
    tool_families: BTreeMap<String, ToolFamilyProfile>,
}

fn profiles() -> &'static Profiles {
    static PROFILES: OnceLock<Profiles> = OnceLock::new();
    PROFILES.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../chipwise-feeds/src/tables/builtin_profiles.json"
        ))
        .expect("valid bundled feeds profiles")
    })
}

pub use crate::catalogs::default_library;

pub fn catalog() -> Value {
    let materials: Vec<_> = profiles()
        .materials
        .values()
        .map(|material| {
            let display_name = match material.name.as_str() {
                DEFAULT_MATERIAL => "Aluminum (6061)",
                "titanium" => "Ti-6Al-4V (titanium, grade 5)",
                "acetal" => "Acetal / Delrin (POM)",
                _ => material.name.as_str(),
            };
            let coolant = coolant_effect(&material.name, "carbide", CoolantMode::Flood);
            json!({
                "name": material.name,
                "display_name": display_name,
                "description": material.description,
                "recommendedCoolant":coolant.recommended,
            })
        })
        .collect();
    json!({
        "materials": materials,
        "machines": crate::catalogs::machines().values().collect::<Vec<_>>(),
        "tool_library": default_library(),
    })
}

pub fn machine_profile(id: &str) -> Result<MachineProfile, String> {
    serde_json::from_value(json!(crate::catalogs::machine_profile(id)?))
        .map_err(|error| format!("machine profile {id:?}: {error}"))
}

/// The CAM motion constraints for the selected calculator profile.
pub fn machine(id: &str) -> Result<Value, String> {
    Ok(cam_machine(
        &machine_profile(id)?,
        crate::catalogs::machine_profile(id)?,
    ))
}

pub(crate) fn cam_machine(profile: &MachineProfile, machine: &chipwise_tools::Machine) -> Value {
    let supports = |mode| machine.coolant.is_empty() || machine.coolant.contains(&mode);
    json!({
        "name": profile.name,
        "dialect": "linuxcnc",
        "output_units": "mm",
        "decimals": 4,
        "max_feed_mm_min": profile.max_feed_mm_min,
        "min_spindle_rpm": profile.min_rpm,
        "max_spindle_rpm": profile.max_rpm,
        "spindle_power_kw": profile.spindle_power_kw,
        "rapid_mm_min": machine.max_rapid_mm_min.unwrap_or(profile.max_feed_mm_min),
        "travel_mm": machine.travel.map(|travel| [travel.x, travel.y, travel.z]),
        "planes": ["xy", "xz", "yz"],
        "arcs": true,
        "helices": true,
        "max_sweep_rad": std::f64::consts::TAU,
        "max_tool_number": 99,
        "max_length_register": 99,
        "tool_changes": true,
        "flood": supports(chipwise_tools::Coolant::Flood),
        "mist": supports(chipwise_tools::Coolant::Mist),
        "tool_change_position_mode": "table"
    })
}

fn required_number(value: &Value, field: &str) -> Result<f64, String> {
    value[field]
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{field} must be a finite number for feeds and speeds"))
}

pub(crate) fn drill_tip_length(tool: &Value) -> Result<f64, String> {
    let radius = required_number(tool, "diameter")? / 2.;
    let half_angle = required_number(tool, "point_angle")?.to_radians() / 2.;
    Ok(radius / half_angle.tan())
}

fn tool_profile(tool: &Value, family: &ToolFamilyProfile) -> Result<ToolProfile, String> {
    let tool_id = tool["id"].as_str().ok_or("tool id must be a string")?;
    let flutes = if family.geometry == "drill" { 2 } else { 3 };
    serde_json::from_value(json!({
        "name": tool["name"].as_str().unwrap_or(tool_id),
        "tool_id": tool_id,
        "tool_number": tool["number"],
        "tool_material": tool["tool_material"].as_str().unwrap_or("carbide"),
        "diameter_mm": tool["diameter"],
        "flutes": tool["flutes"].as_i64().unwrap_or(flutes),
        "stickout_mm": tool["stickout"],
        "flute_length_mm": tool.get("flute_length").or_else(|| tool.get("tooth_height")),
        "helix_angle_deg": tool["helix_angle_deg"].as_f64().unwrap_or(30.0),
        "shank_diameter_mm": tool["shank_diameter"],
        "corner_radius_mm": tool["corner_radius"],
        "tip_diameter_mm": tool["tip_diameter"],
        "included_angle_deg": tool.get("point_angle").or_else(|| tool.get("angle")),
        "ballnose": family.ballnose,
        "family": family.name,
        "material_overrides": tool.get("material_overrides").cloned().unwrap_or_else(|| json!({})),
    }))
    .map_err(|error| format!("tool {tool_id:?}: {error}"))
}

pub(crate) fn resolve_tool(
    tool: &Value,
) -> Result<(&'static str, &'static ToolFamilyProfile, ToolProfile), String> {
    let family_name = match tool["type"].as_str() {
        Some("end_mill") if tool["flutes"].as_u64() == Some(1) => "single_flute_endmill",
        Some("end_mill" | "thread_mill") => "flat_endmill",
        Some("ball_mill") => "ball_endmill",
        Some("bull_mill") => "bullnose_endmill",
        Some("drill" | "tap") => "drill",
        Some("spot_drill") => "spot_drill",
        Some("face_mill") => "face_mill",
        Some("chamfer_mill") => "chamfer_mill",
        other => return Err(format!("no calculator family for tool type {other:?}")),
    };
    let family = &profiles().tool_families[family_name];
    Ok((family_name, family, tool_profile(tool, family)?))
}

fn recommendation(outcome: CalculationOutcome) -> Result<(CutResult, Vec<String>), String> {
    let mut notes = outcome.warnings;
    if let Some(result) = outcome.result.filter(|result| result.valid) {
        for note in outcome
            .defaults
            .into_values()
            .filter_map(|resolution| resolution.note)
        {
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        if !result.limiting_constraints.is_empty() {
            notes.push(format!(
                "Calculator limits: {}",
                result.limiting_constraints.join(", ")
            ));
        }
        return Ok((result, notes));
    }
    let mut error = outcome
        .error
        .unwrap_or_else(|| "no feasible recommendation".into());
    if let Some(best) = outcome.best_attempt {
        if !best.violations.is_empty() {
            let limits = best.violations.keys().cloned().collect::<Vec<_>>();
            error.push_str(&format!(" ({})", limits.join(", ")));
        }
    }
    Err(format!("feeds and speeds: {error}"))
}

pub(crate) fn validate_material(material: &str) -> Result<(), String> {
    if !profiles().materials.contains_key(material) {
        return Err(format!("unknown material profile {material:?}"));
    }
    Ok(())
}

pub(crate) struct CutData {
    pub values: Value,
    model: Option<(RecommendationRequest, CutResult, f64)>,
    tap: Option<TapLoad>,
}

struct TapLoad {
    material: MaterialProfile,
    options: TappingOptions,
    baseline: TappingResult,
}

impl CutData {
    /// Resolve effective readouts from the accepted feed and engagement overrides.
    pub fn readouts(
        &self,
        op: &Value,
        overrides: &Value,
        machine: &MachineProfile,
    ) -> (Value, bool) {
        if let Some(tap) = &self.tap {
            return tap.readouts(op, machine);
        }
        let Some((request, base, conversion)) = &self.model else {
            return self.holemaking_readouts(op, overrides);
        };
        let changed_feed = op["feed_mm_min"]
            .as_f64()
            .is_some_and(|feed| feed != base.feed_mm_min * conversion);
        if !changed_feed && !["spindle_rpm", "feed_mm_min", "stepdown_mm", "stepover_mm"]
            .iter()
            .any(|field| overrides.get(*field).is_some())
        {
            return (self.values["readouts"].clone(), false);
        }
        let use_override =
            |program: &Value, key: &str, original: f64| program[key].as_f64().unwrap_or(original);
        let doc = if op["kind"] == "contour" && overrides.get("stepdown_mm").is_none() {
            base.doc_mm // the geometric pass span can include air above the faced part
        } else {
            use_override(op, "stepdown_mm", base.doc_mm)
        };
        let width = if matches!(op["kind"].as_str(), Some("bore" | "pocket"))
            || (op["kind"] == "roughing" && op["clearing"]["kind"] != "adaptive")
        {
            base.woc_mm // a new passage opens at the entire diameter
        } else {
            op["clearing"]["max_radial_engagement_mm"]
                .as_f64()
                .or_else(|| op["clearing"]["stepover_mm"].as_f64())
                .or_else(|| op["stepover_mm"].as_f64())
                .unwrap_or(base.woc_mm)
        };
        let nominal = evaluate_cut(
            request,
            &CutPoint {
                doc_mm: doc,
                woc_mm: width,
                chipload_mm: base.chipload_mm,
                surface_speed_m_min: base.surface_speed_m_min,
            },
        );
        let rpm = use_override(op, "spindle_rpm", base.rpm);
        let feed = use_override(op, "feed_mm_min", base.feed_mm_min);
        let limit_feed = feed / conversion;
        let result = evaluate_cut(
            request,
            &CutPoint {
                doc_mm: doc,
                woc_mm: width,
                surface_speed_m_min: nominal.effective_diameter_mm * std::f64::consts::PI * rpm
                    / 1000.0,
                chipload_mm: base.chipload_mm * limit_feed / nominal.feed_mm_min * nominal.rpm
                    / rpm,
            },
        );
        let over = ["power_max", "torque_max", "rpm_range_gap", "thrust_max"]
            .iter()
            .any(|key| {
                result
                    .violations
                    .get(*key)
                    .is_some_and(|excess| *excess > 1e-7)
            })
            || (long_roughing(&request.profiles.tool, op["kind"].as_str().unwrap_or(""))
                && result.violations.get("deflection_max").is_some_and(|excess| *excess > 1e-7))
            || result.rpm <= 0.
            || result.power_kw > machine.spindle_power_kw * (1. + 1e-7);
        (readouts(&result, machine), over)
    }

    fn holemaking_readouts(&self, operation: &Value, overrides: &Value) -> (Value, bool) {
        let mut readouts = self.values["readouts"].clone();
        let number = |field: &str| self.values[field].as_f64().unwrap_or_default();
        let baseline_feed = number("feed_mm_min");
        let baseline_rpm = number("spindle_rpm");
        let feed = operation["feed_mm_min"].as_f64().unwrap_or(baseline_feed);
        let rpm = operation["spindle_rpm"].as_f64().unwrap_or(baseline_rpm);
        let radial_passes = operation["radial_passes"].as_u64().unwrap_or(0);
        let min_passes = self.values["radial_passes"].as_u64().unwrap_or(0);
        if radial_passes < min_passes {
            return (readouts, true);
        }
        if !["feed_mm_min", "spindle_rpm"]
            .iter()
            .any(|field| overrides.get(*field).is_some())
        {
            return (readouts, false);
        }
        let feed_ratio = feed / baseline_feed;
        let rpm_ratio = rpm / baseline_rpm;
        let chip_ratio = feed_ratio / rpm_ratio;
        // Thread milling may reduce modeled load while retaining its required radial passes.
        if feed_ratio > 1.0 + 1e-7 || rpm_ratio > 1.0 + 1e-7 || chip_ratio > 1.0 + 1e-7 {
            return (readouts, true);
        }
        for (key, ratio) in [
            ("chipLoad", chip_ratio),
            ("surfaceSpeed", rpm_ratio),
            ("mrr", feed_ratio),
        ] {
            if let Some(value) = readouts[key].as_f64() {
                readouts[key] = json!(value * ratio);
            }
        }
        // Keep the conservative modeled power bound for a lower-speed cut.
        (readouts, false)
    }
}

impl TapLoad {
    fn readouts(&self, operation: &Value, machine: &MachineProfile) -> (Value, bool) {
        let rpm = operation["spindle_rpm"].as_f64().unwrap_or(self.baseline.rpm);
        if rpm == self.baseline.rpm {
            return (tap_readouts(&self.baseline, machine), !self.baseline.valid);
        }
        // Evaluate the actual synchronized cycle at exactly the programmed RPM.
        // Retain the machine's torque curve and selectable spindle ranges.
        let fixed_speed = MachineProfile {
            min_rpm: rpm,
            max_rpm: rpm,
            ..machine.clone()
        };
        match calculate_tapping(&fixed_speed, &self.material, &self.options) {
            Ok(result) => (tap_readouts(&result, machine), !result.valid),
            Err(_) => (Value::Null, true),
        }
    }
}

fn tap_readouts(tap: &TappingResult, machine: &MachineProfile) -> Value {
    let power = tap.torque_nm * tap.rpm * std::f64::consts::TAU / 60_000.;
    json!({
        "chipLoad": tap.pitch_mm,
        "surfaceSpeed": tap.surface_speed_m_min,
        "powerKw": power,
        "powerPct": 100. * power / machine.spindle_power_kw,
        "torqueNm": tap.torque_nm,
        "availableTorqueNm": tap.available_torque_nm,
        "tappingLimits": tap.violations.keys().collect::<Vec<_>>(),
    })
}

fn readouts(result: &CutResult, machine: &MachineProfile) -> Value {
    json!({
        "chipLoad": result.chipload_mm,
        "surfaceSpeed": result.surface_speed_m_min,
        "mrr": result.mrr_cm3_min,
        "powerKw": result.power_kw,
        "powerPct": result.power_kw / machine.spindle_power_kw * 100.0,
    })
}

/// Fresh cutting data for one operation, before applying stored overrides.
pub fn calculate(
    material: &str,
    machine_id: &str,
    tool: &Value,
    operation: &Value,
) -> Result<Value, String> {
    let cut = calculate_for_job(
        material,
        machine_profile(machine_id)?,
        tool,
        operation,
        CoolantMode::Flood,
    )?;
    if let Some(tap) = &cut.tap
        && !tap.baseline.valid
    {
        return Err(format!(
            "no feasible tapping cut: {:?}",
            tap.baseline.violations
        ));
    }
    Ok(cut.values)
}

pub(crate) fn calculate_for_job(
    material: &str,
    machine: MachineProfile,
    tool: &Value,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    validate_material(material)?;
    let mut profile = profiles().materials[material].clone();
    if material == "titanium"
        && tool["tool_material"].as_str().unwrap_or("carbide") == "carbide"
        && !matches!(operation["kind"].as_str(), Some("drilling" | "tapping"))
    {
        let diameter = required_number(tool, "diameter")?;
        let carbide = profile.tooling.get_mut("carbide").expect("titanium carbide profile");
        // The grade-5 CAM catalog uses the conservative part of the broader titanium band.
        // Smaller mills also use a smaller chipload-to-diameter ratio. A constant ratio
        // cancels out the diameter term in RPM and makes unrelated mills run at one feed.
        carbide.surface_speed_m_min = Range { minimum: 45., maximum: 66.5 };
        let scale = (0.6 + 0.4 * (diameter / 12.).sqrt()).clamp(0.7, 1.2);
        carbide.chipload_ratio = carbide.chipload_ratio.scaled(scale);
    }
    let mut cut = calculate_cut(profile, machine, tool, operation, coolant)?;
    if material == "titanium" {
        let value = cut.values["spindle_rpm"].as_f64().expect("calculated RPM");
        cut.values["explanations"].as_array_mut().expect("cut explanations").push(json!(
            Explanation {
                field: "rpm".into(), value, unit: "rpm".into(),
                limited_by: LimitKind::MaterialSpeed,
                text: "Spindle speed calculated for material Ti-6Al-4V with the selected cutter, coolant and machine limits.".into(),
                source: "Chipwise CAM material defaults".into(),
            }
        ));
    }
    Ok(cut)
}

fn calculate_cut(
    material: MaterialProfile,
    machine: MachineProfile,
    tool: &Value,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    let kind = operation["kind"]
        .as_str()
        .ok_or("operation kind must be a string")?;
    if kind == "tapping" {
        return tapping(&machine, &material, tool, operation, coolant);
    }
    let (family_name, family, tool_profile) = resolve_tool(tool)?;
    let adaptive = matches!(kind, "adaptive" | "adaptive_pocket")
        || operation["clearing"]["kind"] == "adaptive";
    let floor_finish = kind == "flat"
        || (kind == "parallel"
            && operation["selected_finish_flat"] == true
            && matches!(family_name, "flat_endmill" | "single_flute_endmill" | "bullnose_endmill"));
    let full_width_roughing = kind == "roughing" && !adaptive;
    let (cutting_profile, strategy) = match kind {
        "facing" => ("facing", "facing"),
        "roughing" if full_width_roughing => ("slotting", "slotting"),
        "roughing" | "adaptive" | "adaptive_pocket" => ("roughing", "adaptive_roughing"),
        "pocket" | "slot" => ("slotting", "slotting"),
        "bore" => ("boring", "slotting"),
        "contour" => ("wall_finishing", "profile_finishing"),
        "flat" | "parallel" if floor_finish => ("floor_finishing", "pocket_finishing"),
        "parallel" | "waterline" | "scallop" => ("surface_finishing", "profile_finishing"),
        "chamfer" => ("chamfering", "profile_finishing"),
        "drilling" => ("drilling", "standard"),
        "thread_mill" => ("thread_milling", "profile_finishing"),
        _ => return Err(format!("no cutting profile for operation kind {kind:?}")),
    };
    let snapshot = ProfileSnapshot {
        machine,
        tool: tool_profile,
        material,
        family: family.clone(),
        strategy: Some(profiles().strategies[strategy].clone()),
        provenance: BTreeMap::new(),
    };
    if kind == "thread_mill" {
        return thread_milling(&snapshot, operation, coolant);
    }

    let diameter = snapshot.tool.diameter_mm;
    let top = operation["top_z_mm"].as_f64().unwrap_or(0.0);
    let reach = snapshot
        .tool
        .flute_length_mm
        .unwrap_or(snapshot.tool.stickout_mm)
        .min(snapshot.tool.stickout_mm);
    let depth = operation["engagement_doc_mm"].as_f64().or_else(|| {
        operation["floor_z_mm"]
            .as_f64()
            .map(|floor| top - floor)
            .filter(|depth| *depth > 0.0)
    });
    let fixed_width = operation["engagement_woc_mm"].as_f64();

    if kind == "drilling" {
        let depth = top - required_number(operation, "depth_z_mm")?;
        if depth <= 0.0 {
            return Err("drilling depth must be below the hole entry plane".into());
        }
        let outcome = calculate_with_intent(
            &snapshot,
            &CalculationOptions {
                doc_mm: Range::fixed(depth),
                woc_mm: Range::fixed(diameter),
                restarts: 8,
                ..Default::default()
            },
            IntentRequest {
                coolant,
                ..Default::default()
            },
        )
        .map_err(|error| error.to_string())?;
        let (result, request, notes, explanations) = resolve(outcome)?;
        let mut cut = summarize(result, request, notes, explanations, diameter, 1.0);
        let tip_travel = if operation["depth_reference"] == "full_diameter" {
            depth + drill_tip_length(tool)?
        } else {
            depth
        };
        cut.values["peck_mm"] =
            json!((tip_travel + 1e-7 >= 3.0 * diameter).then_some(diameter.min(depth)));
        return Ok(cut);
    }

    let (max_doc, fixed_doc, max_woc, fixed_woc) = match kind {
        "facing" => (
            depth.unwrap_or(0.5).min(reach).min(diameter * 0.2),
            None,
            Some(diameter * 0.5),
            None,
        ),
        "roughing" if full_width_roughing => (
            depth.unwrap_or(reach).min(reach).min(diameter * 0.35)
                .min(operation["axial_step_limit_mm"].as_f64().unwrap_or(f64::INFINITY)),
            None,
            None,
            None,
        ),
        "roughing" | "adaptive" | "adaptive_pocket" => (
            depth.unwrap_or(reach).min(reach).min(diameter * 1.75),
            None,
            Some(
                operation["clearing"]["max_radial_engagement_mm"]
                    .as_f64()
                    .or_else(|| operation["engagement_cap_mm"].as_f64())
                    .unwrap_or(diameter * 0.22),
            ),
            fixed_width,
        ),
        "pocket" | "slot" => (
            depth.unwrap_or(reach).min(reach).min(diameter * 0.25),
            None,
            None,
            None,
        ),
        "bore" => (
            depth.unwrap_or(reach).min(reach).min(diameter * 0.12),
            None,
            None,
            None,
        ),
        "contour" => (
            depth.unwrap_or(reach).min(reach),
            operation["full_depth_finish"]
                .as_bool()
                .unwrap_or(false)
                .then_some(depth.unwrap_or(reach)),
            None,
            Some(fixed_width.unwrap_or(0.3).min(diameter)),
        ),
        "flat" | "parallel" if floor_finish => {
            let allowance = operation["engagement_doc_mm"].as_f64().unwrap_or(0.2);
            let overlap_width = (diameter - 2. * snapshot.tool.corner_radius_mm.unwrap_or(0.))
                .min(diameter * 0.99);
            (
                allowance,
                Some(allowance),
                Some(overlap_width),
                Some((diameter * 0.6).min(overlap_width)),
            )
        }
        "parallel" | "waterline" | "scallop" => {
            let allowance = operation["engagement_doc_mm"].as_f64().unwrap_or(0.2);
            (
                allowance,
                Some(allowance),
                Some(diameter * 0.12),
                fixed_width,
            )
        }
        "chamfer" => {
            let width = required_number(operation, "width_mm")?;
            let angle = required_number(tool, "angle")?.to_radians() / 2.0;
            let depth = width / angle.tan();
            (depth, Some(depth), Some(width), Some(width))
        }
        _ => unreachable!("operation kind checked above"),
    };
    let face_overrides = if family_name == "face_mill" {
        snapshot
            .tool
            .material_overrides
            .get(&snapshot.material.name)
    } else {
        None
    };
    let long = long_roughing(&snapshot.tool, kind);
    let authored_doc = operation["authored_stepdown_mm"].as_f64();
    let fixed_doc = authored_doc.map(|doc| doc.min(depth.unwrap_or(reach))).or(fixed_doc);
    let authored_width = operation["authored_stepover_mm"].as_f64();
    let min_doc_mm = if operation["profile_entry"].is_object() && fixed_doc.is_none() {
        // An exterior pass can open into the whole stock allowance. Let the
        // calculator find a shallow pass that meets the deflection limit.
        Some(max_doc.min(diameter * 0.025))
    } else {
        (adaptive && !long && fixed_doc.is_none()).then_some(max_doc.min(diameter * 1.5))
    };
    let mut options = ProfiledOptions {
        operation: kind.into(),
        cutting_profile: cutting_profile.into(),
        cut_load_percent: 100.0,
        min_doc_mm,
        max_doc_mm: Some(max_doc.max(authored_doc.unwrap_or(0.))),
        max_woc_mm: max_woc,
        fixed_doc_mm: fixed_doc,
        fixed_woc_mm: authored_width.or(fixed_woc),
        surface_speed: face_overrides.and_then(|limits| limits.surface_speed_m_min),
        facing_limits: tool.get("facing_limits").cloned(),
        radial_chip_thinning: Some(adaptive),
        max_deflection_mm: long.then_some(snapshot.tool.max_deflection_mm),
        restarts: 8,
        ..Default::default()
    };
    let recommend = |options: &ProfiledOptions| {
        resolve(calculate_profiled_with_coolant(&snapshot, options, coolant)
            .map_err(|error| error.to_string())?)
    };
    let cut = recommend(&options);
    let (result, request, mut notes, mut explanations) = if cut.is_err() && adaptive && options.min_doc_mm.is_some() {
        options.min_doc_mm = None;
        recommend(&options)?
    } else {
        cut?
    };
    let mut stepover = if full_width_roughing || matches!(kind, "bore" | "pocket" | "slot") {
        result.woc_mm.min(diameter / 2.0)
    } else {
        result.woc_mm
    };
    if long {
        let engagement = deflection_limited_engagement(&EngagementRequest {
            request: request.clone(),
            doc_mm: result.doc_mm,
            surface_speed_m_min: result.surface_speed_m_min,
            chipload_mm: result.chipload_mm,
            max_deflection_mm: options.max_deflection_mm.unwrap(),
            max_woc_mm: max_woc.or(Some(diameter)),
        })
        .map_err(|error| error.to_string())?;
        stepover = stepover.min(engagement.max_woc_mm);
        explanations.extend(engagement.explanations);
    }
    if full_width_roughing {
        notes.push(
            "Roughing feed models full-width engagement when the first pass opens material.".into(),
        );
    }
    let mut conversion_ratio = 1.0;
    if kind == "bore" {
        let target = required_number(operation, "diameter_mm")?
            - 2.0 * operation["radial_allowance_mm"].as_f64().unwrap_or(0.0)
            - operation["boundary_tolerance_mm"].as_f64().unwrap_or(0.01);
        let orbit = target.min(diameter + 2.0 * stepover);
        let conversion = planar_circular_feed(&PlanarFeedInput {
            feed_mm_min: result.feed_mm_min,
            input_reference: PlanarFeedReference::Contour,
            contour_diameter_mm: orbit,
            cutter_diameter_mm: diameter,
            side: Side::Internal,
            max_feed_mm_min: snapshot.machine.max_feed_mm_min,
        })
        .map_err(|error| error.to_string())?;
        conversion_ratio = conversion.tool_center_feed_mm_min / result.feed_mm_min;
        notes.push(format!(
            "The bore feed accounts for its smallest tool-center orbit ({:.3} mm diameter).",
            conversion.tool_center_diameter_mm
        ));
    }
    Ok(summarize(
        result,
        request,
        notes,
        explanations,
        stepover,
        conversion_ratio,
    ))
}

fn resolve(
    outcome: IntentOutcome,
) -> Result<
    (
        CutResult,
        RecommendationRequest,
        Vec<String>,
        Vec<chipwise_feeds::Explanation>,
    ),
    String,
> {
    let request = outcome.outcome.request.clone();
    let (result, mut notes) = recommendation(outcome.outcome)?;
    notes.extend(outcome.notes.into_iter().map(|note| note.text));
    Ok((result, request, notes, outcome.explanations))
}

fn summarize(
    result: CutResult,
    request: RecommendationRequest,
    notes: Vec<String>,
    explanations: Vec<chipwise_feeds::Explanation>,
    stepover: f64,
    conversion: f64,
) -> CutData {
    CutData {
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": result.feed_mm_min * conversion,
            "plunge_mm_min": result.plunge_mm_min,
            "stepdown_mm": result.doc_mm,
            "stepover_mm": stepover,
            "power_kw": result.power_kw,
            "chipload_mm": result.chipload_mm,
            "surface_speed_m_min": result.surface_speed_m_min,
            "mrr_cm3_min": result.mrr_cm3_min,
            "readouts": readouts(&result, &request.profiles.machine),
            "explanations": explanations,
            "notes": notes,
        }),
        model: Some((request, result, conversion)),
        tap: None,
    }
}

fn tapping(
    machine: &MachineProfile,
    material: &MaterialProfile,
    tool: &Value,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    let effect = coolant_effect(
        &material.name,
        tool["tool_material"].as_str().unwrap_or("hss"),
        coolant,
    );
    let pitch = operation["pitch_mm"]
        .as_f64()
        .unwrap_or(required_number(tool, "pitch_mm")?);
    let mut options = TappingOptions {
        nominal_diameter_mm: required_number(tool, "diameter")?,
        pitch_mm: pitch,
        tap_drill_mm: operation["tap_drill_mm"].as_f64(),
        metric_v_thread: true,
        tap_flutes: tool["flutes"].as_i64().unwrap_or(3) as i32,
        chamfer_threads: 3.0,
        rpm_cap: (material.name == "aluminum").then_some(800.),
        // The shared table uses commercially pure titanium. The CAM material is grade 5.
        surface_speed: (material.name == "titanium").then_some(Range {
            minimum: 10. * 0.3048,
            maximum: 25. * 0.3048,
        }),
        speed_fraction: 0.0,
    };
    let baseline =
        calculate_tapping(machine, material, &options).map_err(|error| error.to_string())?;
    let mut result = if effect.speed_scale == 1.0 {
        baseline
    } else {
        options.surface_speed = Some(
            baseline
                .surface_speed_range_m_min
                .scaled(effect.speed_scale),
        );
        calculate_tapping(machine, material, &options).map_err(|error| error.to_string())?
    };
    // LinuxCNC writes spindle speed in whole RPM. Calculate load and pitch feed
    // for the same speed, respecting the lower limit even at fractional RPM.
    let rpm = result.rpm.floor().max(machine.min_rpm.ceil());
    if rpm != result.rpm && rpm <= machine.max_rpm {
        let fixed_speed = MachineProfile { min_rpm: rpm, max_rpm: rpm, ..machine.clone() };
        let mut actual = calculate_tapping(&fixed_speed, material, &options)
            .map_err(|error| error.to_string())?;
        actual.warnings = result.warnings;
        result = actual;
    }
    Ok(CutData {
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": result.feed_mm_min,
            "plunge_mm_min": result.feed_mm_min,
            "explanations": effect.explanations,
            "readouts": tap_readouts(&result, machine),
            "notes": result.warnings,
        }),
        model: None,
        tap: Some(TapLoad {
            material: material.clone(),
            options,
            baseline: result,
        }),
    })
}

fn thread_milling(
    snapshot: &ProfileSnapshot,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    let effect = coolant_effect(
        &snapshot.material.name,
        &snapshot.tool.tool_material,
        coolant,
    );
    let mut snapshot = snapshot.clone();
    snapshot.machine.surface_speed_scale *= effect.speed_scale;
    snapshot.machine.chipload_scale *= effect.chipload_scale;
    let result = calculate_thread_milling(
        &snapshot,
        &ThreadMillOptions {
            major_diameter_mm: required_number(operation, "diameter_mm")?,
            pitch_mm: required_number(operation, "pitch_mm")?,
            internal: operation["internal"].as_bool().unwrap_or(true),
            engaged_length_mm: snapshot.tool.flute_length_mm,
            max_radial_passes: 4,
            surface_speed: None,
            chipload: None,
            max_cutting_force_n: None,
        },
    )
    .map_err(|error| error.to_string())?;
    if !result.valid {
        return Err(format!(
            "no feasible thread milling cut: {:?}",
            result.violations
        ));
    }
    Ok(CutData {
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": result.tool_center_feed_mm_min,
            "plunge_mm_min": result.tool_center_feed_mm_min,
            "radial_passes": result.radial_passes,
            "power_kw": result.power_kw,
            "explanations": effect.explanations,
            "readouts":{
                "chipLoad": result.feed_per_tooth_mm,
                "surfaceSpeed": result.surface_speed_m_min,
                "mrr":result.equivalent_woc_mm * snapshot.tool.flute_length_mm.unwrap_or(0.) * result.contour_feed_mm_min / 1000.,
                "powerKw":result.power_kw,
                "powerPct":100. * result.power_kw / snapshot.machine.spindle_power_kw,
            },
            "notes": result.warnings,
        }),
        model: None,
        tap: None,
    })
}
