//! Resolve feeds and speeds for an operation and its engagement inputs.

use crate::engine::spec::settings as setting;
use chipwise_feeds::{
    CalculationOptions, CalculationOutcome, CoolantMode, CutIntent, CutPoint, CutResult,
    ExplainRequest, Explanation, IntentOutcome, IntentRequest, LimitKind, MachineProfile,
    MaterialProfile, ProfileSnapshot, ProfiledOptions, Range, RecommendationRequest,
    StrategyProfile, TappingOptions, TappingResult, ThreadMillOptions, ToolFamilyProfile,
    ToolProfile, calculate_profiled_with_cam_defaults, calculate_tapping, calculate_thread_milling,
    calculate_with_intent, coolant_effect, evaluate_cut, explain_cut,
    path_feed::{PlanarFeedInput, PlanarFeedReference, Side, planar_circular_feed},
};
use chipwise_feeds::{
    Cause, CauseCode, CommandStatus, EngagementRequest, ProgrammedCut,
    deflection_limited_engagement, evaluate_programmed_cut,
};
use chipwise_ops_prismatic::holes::BoreOrbits;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, OnceLock},
};

mod recipe;
pub use recipe::{CutRecipe, RecipeName};

pub const DEFAULT_MATERIAL: &str = "aluminum";
pub const DEFAULT_MACHINE: &str = "generic-mill";
pub(crate) const DEFAULT_FLOOR_SKIN_MM: f64 = 0.2;
/// Largest authored stepdown for a flat finish, before stock-query tolerance.
pub const FLAT_FINISH_MAX_STEPDOWN_MM: f64 = 0.6;

macro_rules! cut_kinds {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum CutKind { $($variant),+ }

        impl CutKind {
            pub(crate) fn from_wire(kind: &str) -> Option<Self> {
                match kind {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

// Spellings shared by the calculator JSON and the feeds profile catalog.
cut_kinds! {
    Facing => "facing",
    Roughing => "roughing",
    Adaptive => "adaptive",
    AdaptivePocket => "adaptive_pocket",
    Pocket => "pocket",
    Slot => "slot",
    Bore => "bore",
    Contour => "contour",
    Swarf => "swarf",
    Flat => "flat",
    Parallel => "parallel",
    Waterline => "waterline",
    Scallop => "scallop",
    Chamfer => "chamfer",
    Drilling => "drilling",
    Reaming => "reaming",
    BoringCycle => "boring_cycle",
    Tapping => "tapping",
    ThreadMill => "thread_mill",
}

// The standalone calculator also accepts a clearing mode in its JSON input.
fn adaptive_clearing(operation: &Value) -> bool {
    operation["clearing"]["kind"] == CutKind::Adaptive.as_str()
}

/// The stepover must fit within the overlapping flat portion of the cutter.
pub fn flat_finish_max_stepover_mm(tool: &Value) -> Option<f64> {
    let diameter = tool["diameter"].as_f64()?;
    let corner = tool["corner_radius"].as_f64().unwrap_or(0.0);
    Some(floor_overlap_width(diameter, corner))
}

fn floor_overlap_width(diameter: f64, corner_radius: f64) -> f64 {
    (diameter - 2.0 * corner_radius).min(99.0 * diameter / 100.0)
}

const POWER_FRACTION: f64 = 0.85;
pub(crate) const SOLID_ENTRY_ROUGHING_STEP_RATIO: f64 = 0.35;
pub(crate) const PLASTIC_SPRING_PASS_NOTE: &str = "Spring passes retrace the finished surface at 0.0000 mm nominal chip thickness and may rub or heat the plastic.";

fn reserve_power(machine: &mut MachineProfile) {
    machine.power_scale = machine.power_scale.min(POWER_FRACTION);
    for range in &mut machine.speed_ranges {
        if let Some(power) = &mut range.spindle_power_kw {
            *power = power.min(machine.spindle_power_kw);
        }
    }
}

fn power_explanation(power: f64) -> Explanation {
    Explanation {
        field: "power_kw".into(),
        value: power,
        unit: "kW".into(),
        limited_by: LimitKind::SpindlePower,
        text: "This cut is limited by machine power. The planner reserves at least 15% of rated spindle power.".into(),
        source: "Chipwise CAM spindle budget".into(),
    }
}

fn long_roughing(tool: &ToolProfile, kind: CutKind) -> bool {
    matches!(
        kind,
        CutKind::Roughing | CutKind::Adaptive | CutKind::AdaptivePocket
    ) && tool.stickout_mm > 4. * tool.diameter_mm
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
        "machines": crate::catalogs::machines(),
        "tool_library": default_library(),
    })
}

/// Check the configured profile directory and return its cache fingerprint.
pub fn external_machine_fingerprint() -> Result<Option<&'static str>, String> {
    crate::catalogs::external_machine_fingerprint()
}

pub fn machine_profile(id: &str) -> Result<MachineProfile, String> {
    feeds_profile(crate::catalogs::machine_profile(id)?)
}

pub fn feeds_profile(machine: &chipwise_tools::Machine) -> Result<MachineProfile, String> {
    serde_json::from_value(json!(machine))
        .map_err(|error| format!("machine profile {:?}: {error}", machine.name))
}

/// Travel and rapid limits from the machine catalog.
pub fn machine(id: &str) -> Result<Value, String> {
    let profile = machine_profile(id)?;
    let machine = crate::catalogs::machine_profile(id)?;
    Ok(json!({
        "rapid_mm_min": machine.max_rapid_mm_min.unwrap_or(profile.max_feed_mm_min),
        "travel_mm": machine.travel.map(|travel| [travel.x, travel.y, travel.z]),
    }))
}

fn required_number(value: &Value, field: &str) -> Result<f64, String> {
    value[field]
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{field} must be a finite number for feeds and speeds"))
}

pub(crate) fn drill_tip_length(tool: &Value) -> Result<f64, String> {
    Ok(chipwise_ops_prismatic::holes::point_height(
        required_number(tool, "diameter")?,
        Some(required_number(tool, "point_angle")?.to_radians()),
    ))
}

/// An open through bore must also clear any stock backing the modeled exit.
/// Selection uses the blank as an upper bound. The planner measures the
/// actual backing at each hole. Only automatic travel can be shortened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BoreExit {
    Automatic(f64),
    Stop,
    Through(f64),
}

impl BoreExit {
    pub(crate) fn new(enabled: Option<bool>, depth: Option<f64>, allowance: f64) -> Self {
        match enabled {
            None => Self::Automatic(allowance),
            Some(false) => Self::Stop,
            Some(true) => Self::Through(depth.unwrap_or(allowance)),
        }
    }

    pub(crate) fn travel(self, exit: f64, clearance: Option<f64>, stock_bottom: f64) -> f64 {
        match self {
            Self::Stop => 0.,
            Self::Through(depth) if clearance.is_none() => (exit - stock_bottom).max(0.) + depth,
            Self::Through(depth) => depth,
            Self::Automatic(allowance) => {
                let extra = (exit - stock_bottom).max(0.);
                clearance.map_or(extra, |clear| extra.max(allowance).min(exit_room(clear)))
            }
        }
    }
}

pub(crate) fn exit_room(clearance: f64) -> f64 {
    (clearance - 0.2).max(0.)
}

pub(crate) fn through_drill_room(
    exit: f64,
    exit_clearance: Option<f64>,
    stock_bottom: f64,
    part_bottom: Option<f64>,
) -> f64 {
    let room = exit_clearance.map_or(f64::INFINITY, exit_room);
    // Only an exit at the underside can require travel into workholding.
    // A drill tip extending from an interior exit stays inside the blank.
    if part_bottom.is_some_and(|bottom| exit > bottom + 1e-4) {
        room.min((exit - stock_bottom).max(0.))
    } else {
        room
    }
}

pub(crate) fn chamfer_slope(tool: &Value) -> Result<f64, String> {
    // The catalog uses different angle fields for chamfer mills and drills.
    let field = match tool["type"].as_str() {
        Some("chamfer_mill") => "angle",
        Some("spot_drill" | "drill") => "point_angle",
        _ => return Err("Chamfering needs a cutter with a conical cutting segment.".into()),
    };
    let angle = required_number(tool, field)?;
    let diameter = required_number(tool, "diameter")?;
    let tip = tool["tip_diameter"].as_f64().unwrap_or(0.);
    if !(0.0 < angle && angle < 180.0 && 0.0 <= tip && tip < diameter) {
        return Err(
            "Chamfering needs a positive cone angle and a tip narrower than the cutter.".into(),
        );
    }
    Ok((0.5 * angle.to_radians()).tan())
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

/// Convert an app catalog row to the calculator's normalized tool and family.
pub fn resolve_tool(
    tool: &Value,
) -> Result<(&'static str, &'static ToolFamilyProfile, ToolProfile), String> {
    let family_name = match tool["type"].as_str() {
        Some("end_mill") if tool["flutes"].as_u64() == Some(1) => "single_flute_endmill",
        Some("end_mill" | "thread_mill" | "slot_mill" | "barrel_mill") => "flat_endmill",
        Some("ball_mill") => "ball_endmill",
        Some("bull_mill") => "bullnose_endmill",
        Some("drill" | "tap" | "reamer" | "boring_bar" | "counterbore") => "drill",
        Some("spot_drill") => "spot_drill",
        Some("face_mill") => "face_mill",
        Some("chamfer_mill") => "chamfer_mill",
        other => return Err(format!("no calculator family for tool type {other:?}")),
    };
    let family = &profiles().tool_families[family_name];
    Ok((family_name, family, tool_profile(tool, family)?))
}

/// Playback always probes the mounted cutter. Use analytical edge integrals
/// only where its geometry is fully specified by the feeds profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadGeometry {
    Analytic,
    Sampled,
}

fn load_tool(
    row: &Value,
) -> Result<(&'static ToolFamilyProfile, ToolProfile, LoadGeometry), String> {
    use chipwise_tools::ToolKind;

    // Use the playback importer for unit conventions and nested geometry.
    let library = crate::engine::environment::import_library(&json!({"tools":[row]}))?;
    let cutter = library.tools.first().ok_or("Missing playback cutter")?;
    let geometry = &cutter.geometry;
    let source = match cutter.kind {
        ToolKind::Tap | ToolKind::Reamer | ToolKind::BoringBar | ToolKind::Counterbore => {
            return Err(format!(
                "No cutting load geometry for {}",
                cutter.kind.label()
            ));
        }
        // Playback represents the cutting head, not individual thread teeth.
        // Without a reduced neck its fallback is just a flat cylinder.
        ToolKind::ThreadMill
            if !matches!(
                (geometry.neck_diameter, geometry.diameter, geometry.flute_length),
                (Some(neck), Some(diameter), Some(height)) if neck > 0.0 && neck < diameter && height > 0.0
            ) =>
        {
            return Err("Thread mill needs a defined cutting head and reduced neck".into());
        }
        ToolKind::Drill | ToolKind::SpotDrill if geometry.tip_angle.is_none() => {
            return Err("Load estimation requires a drill point angle".into());
        }
        // Slot, thread and barrel tools use end-mill cutting data, but their
        // actual meridians must come from the mounted assembly.
        ToolKind::SlotMill
        | ToolKind::ThreadMill
        | ToolKind::BarrelEndmill
        | ToolKind::Drill
        | ToolKind::SpotDrill => LoadGeometry::Sampled,
        ToolKind::FlatEndmill | ToolKind::SingleFluteEndmill | ToolKind::BallEndmill
            if geometry.taper_angle.is_some_and(|a| a > 0.0) =>
        {
            LoadGeometry::Sampled
        }
        _ => LoadGeometry::Analytic,
    };
    let (_, family, mut tool) = resolve_tool(row)?;
    tool.flutes = geometry
        .flutes
        .and_then(|n| i32::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or("Load estimation requires a positive flute or insert count")?;
    if matches!(cutter.kind, ToolKind::FaceMill | ToolKind::ChamferMill) {
        // The taper is a half angle measured from the axis. A face mill
        // without corner or cone data uses the catalog's square shoulder.
        tool.included_angle_deg = geometry
            .tip_angle
            .or_else(|| geometry.taper_angle.filter(|a| *a > 0.0).map(|a| 2.0 * a));
        tool.tip_diameter_mm = geometry.tip_diameter;
        tool.corner_radius_mm = geometry.corner_radius;
        if cutter.kind == ToolKind::FaceMill {
            tool.helix_angle_deg = geometry.helix_angle.unwrap_or(0.0);
            if tool.included_angle_deg.is_some()
                && (tool.tip_diameter_mm.is_none()
                    || tool.corner_radius_mm.unwrap_or_default() != 0.0)
            {
                return Err("Face mill sweep omits the incomplete insert profile".into());
            }
        } else if tool.tip_diameter_mm.is_none() {
            return Err("Load estimation requires a chamfer tip diameter".into());
        }
    }
    Ok((family, tool, source))
}

/// Resolve the same machine overrides, mounted tool and material as the
/// job's cutting calculator, without running a recommendation search.
/// Pair sampled geometry with `PreparedCut::from_profile` to avoid using
/// the recommendation family as a substitute for the mounted geometry.
pub fn load_profile(
    job: &crate::Job,
    number: u32,
) -> Result<(ProfileSnapshot, LoadGeometry), String> {
    validate_material(&job.material)?;
    let library = crate::effective_tool_library(job)?;
    let mut tools = library["tools"]
        .as_array()
        .ok_or("Missing job tool library")?
        .iter()
        .filter(|row| row["number"].as_u64() == Some(u64::from(number)));
    let row = tools
        .next()
        .ok_or_else(|| format!("Missing tool T{number}"))?;
    if tools.next().is_some() {
        return Err(format!("Ambiguous tool T{number}"));
    }
    let (family, tool, source) = load_tool(row).map_err(|error| format!("T{number}: {error}"))?;
    Ok((
        ProfileSnapshot {
            machine: job.machine_overrides.resolve(job.machine_definition()?)?,
            material: profiles().materials[&job.material].clone(),
            family: family.clone(),
            tool,
            strategy: None,
            provenance: BTreeMap::new(),
        },
        source,
    ))
}

/// A cut the user sized whose only fault is that the cutter bends more
/// than its limit is theirs to run (#358): the best one found is taken, and
/// its deflection readout shows by how much. Every other limit (power,
/// torque, breakage, reach) still refuses.
fn accept_deflection(outcome: &mut CalculationOutcome) {
    if outcome.result.as_ref().is_some_and(|result| result.valid) {
        return;
    }
    let Some(best) = outcome.best_attempt.as_ref().filter(|best| {
        !best.violations.is_empty() && best.violations.keys().all(|name| name == "deflection_max")
    }) else {
        return;
    };
    let mut taken = best.clone();
    taken.valid = true;
    taken.violations.clear();
    outcome.result = Some(taken);
    outcome.error = None;
}

/// A calculation's cut, its notes and the causes kept apart from them.
fn recommendation(
    outcome: CalculationOutcome,
) -> Result<(CutResult, Vec<String>, Vec<Cause>), String> {
    let notes = Cause::others(&outcome.warnings, &outcome.causes);
    if let Some(result) = outcome.result.filter(|result| result.valid) {
        return Ok((
            result,
            notes,
            outcome.causes.into_iter().map(Cause::standalone).collect(),
        ));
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
    kind: CutKind,
    model: Option<(RecommendationRequest, CutResult, f64)>,
    tap: Option<TapLoad>,
}

struct TapLoad {
    material: MaterialProfile,
    options: TappingOptions,
    baseline: TappingResult,
}

/// A speed-range restriction belongs to the selected profile. Load warnings
/// belong to the actual programmed cut. Keep the worst case over both the
/// opening slot and the adjacent passes, which share the same tool limits.
fn refresh_load_causes(causes: &mut Vec<Cause>, measured: impl IntoIterator<Item = Cause>) {
    causes.retain(|cause| {
        matches!(
            cause.code,
            CauseCode::SpindleTopSpeed | CauseCode::SpindleSlowed
        )
    });
    for cause in measured {
        let worse = match cause.code {
            CauseCode::ThinChip => f64::lt,
            CauseCode::Deflection => f64::gt,
            CauseCode::SpindleTopSpeed | CauseCode::SpindleSlowed => continue,
        };
        if let Some(old) = causes.iter_mut().find(|old| old.code == cause.code) {
            if worse(&cause.observed, &old.observed) {
                *old = cause.standalone();
            }
        } else {
            causes.push(cause.standalone());
        }
    }
}

impl CutData {
    /// Resolve effective readouts from the accepted feed and engagement overrides.
    pub fn readouts(
        &self,
        op: &Value,
        overrides: &Value,
        machine: &MachineProfile,
    ) -> (Value, bool, Option<Vec<Cause>>) {
        if let Some(tap) = &self.tap {
            let (readouts, exceeds) = tap.readouts(op, machine);
            return (readouts, exceeds, None);
        }
        let Some((request, base, conversion)) = &self.model else {
            let (readouts, exceeds) = self.holemaking_readouts(op, overrides);
            return (readouts, exceeds, None);
        };
        use CutKind::*;

        let kind = self.kind;
        let stepdown = op[setting::STEPDOWN.native].as_f64().unwrap_or(base.doc_mm);
        let doc = match kind {
            // A contour's geometric span may include air above the faced part.
            Contour if overrides.get(setting::STEPDOWN.native).is_none() => {
                stepdown.min(base.doc_mm)
            }
            Contour | Facing | Roughing | Adaptive | AdaptivePocket | Bore | Pocket | Slot => {
                stepdown
            }
            // Surface-finishing pass spacing does not set axial stock engagement.
            _ => base.doc_mm,
        };
        let width = if kind == AdaptivePocket {
            op["max_engagement_deg"].as_f64().map(|angle| {
                request.profiles.tool.diameter_mm * (1. - (angle.to_radians() / 2.).cos()) / 2.
            })
        } else if kind == Contour {
            // The width here is the incoming wall stock, independent of pass spacing.
            None
        } else {
            op["clearing"]["max_radial_engagement_mm"]
                .as_f64()
                .or_else(|| op["clearing"]["stepover_mm"].as_f64())
                .or_else(|| op["radial_stepover_mm"].as_f64())
                .or_else(|| op[setting::STEPOVER.native].as_f64())
        }
        .unwrap_or(base.woc_mm);
        let rpm = op[setting::SPINDLE_RPM.native].as_f64().unwrap_or(base.rpm);
        let command = ProgrammedCut {
            doc_mm: doc,
            woc_mm: width,
            rpm,
            feed_mm_min: op[setting::FEED.native]
                .as_f64()
                .unwrap_or(base.feed_mm_min * conversion),
            contour_to_center: *conversion,
        };
        let result = evaluate_programmed_cut(request, command);
        let mut values = readouts(&result, machine);
        let check_deflection = long_roughing(&request.profiles.tool, kind);
        let mut exceeds = exceeds_load(&result, check_deflection);
        let opens_slot =
            matches!(kind, Bore | Pocket | Slot) || (kind == Roughing && !adaptive_clearing(op));
        let mut peak_causes = Vec::new();
        if opens_slot && width < base.woc_mm {
            // Adjacent passes see the programmed stepover. A new passage still
            // has to open at full width, so keep its separate limit check.
            let peak = evaluate_programmed_cut(
                request,
                ProgrammedCut {
                    woc_mm: base.woc_mm,
                    ..command
                },
            );
            values["peakPowerKw"] = json!(peak.power_kw);
            values["peakPowerPct"] = json!(100. * peak.power_kw / machine.spindle_power_kw);
            values["cuttingLoad"]["peakResultantN"] =
                json!(result.peak_cutting_force_n.max(peak.peak_cutting_force_n));
            values["cuttingLoad"]["torqueNm"] = json!(result.torque_nm.max(peak.torque_nm));
            exceeds |= exceeds_load(&peak, check_deflection);
            peak_causes = peak.causes;
        }
        let mut causes = serde_json::from_value(self.values["causes"].clone()).unwrap_or_default();
        refresh_load_causes(&mut causes, result.causes.into_iter().chain(peak_causes));
        (values, exceeds, Some(causes))
    }

    fn holemaking_readouts(&self, operation: &Value, overrides: &Value) -> (Value, bool) {
        let mut readouts = self.values["readouts"].clone();
        let number = |field: &str| self.values[field].as_f64().unwrap_or_default();
        let baseline_feed = number("feed_mm_min");
        let baseline_rpm = number("spindle_rpm");
        let feed = operation[setting::FEED.native]
            .as_f64()
            .unwrap_or(baseline_feed);
        let rpm = operation[setting::SPINDLE_RPM.native]
            .as_f64()
            .unwrap_or(baseline_rpm);
        let radial_passes = operation[setting::RADIAL_PASSES.native]
            .as_u64()
            .unwrap_or(0);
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
        for (key, ratio) in [("chipLoad", chip_ratio), ("surfaceSpeed", rpm_ratio)] {
            if let Some(value) = readouts[key].as_f64() {
                readouts[key] = json!(value * ratio);
            }
        }
        // Keep the conservative modeled power bound for a lower-speed cut.
        (readouts, false)
    }
}

fn exceeds_load(cut: &CutResult, deflection: bool) -> bool {
    // Respect manually sized cuts (#358). The calculator still reports
    // deflection; the policy for the STEP load notice is operation-specific.
    cut.command_status() == CommandStatus::Unmodeled
        || cut
            .command_violations()
            .any(|(key, excess)| excess > 1e-7 && (deflection || key != "deflection_max"))
}

impl TapLoad {
    fn readouts(&self, operation: &Value, machine: &MachineProfile) -> (Value, bool) {
        let rpm = operation[setting::SPINDLE_RPM.native]
            .as_f64()
            .unwrap_or(self.baseline.rpm);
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
            Ok(mut result) => {
                check_tap_power(&mut result, machine);
                (tap_readouts(&result, machine), !result.valid)
            }
            Err(_) => (Value::Null, true),
        }
    }
}

fn tap_power(tap: &TappingResult) -> f64 {
    tap.torque_nm * tap.rpm * std::f64::consts::TAU / 60_000.
}

fn tap_power_limit(tap: &TappingResult, machine: &MachineProfile) -> f64 {
    let rated = machine
        .speed_ranges
        .iter()
        .find(|range| tap.spindle_range.as_ref() == Some(&range.name))
        .and_then(|range| range.spindle_power_kw)
        .unwrap_or(machine.spindle_power_kw);
    rated.min(machine.spindle_power_kw) * machine.power_scale.min(POWER_FRACTION)
}

fn check_tap_power(tap: &mut TappingResult, machine: &MachineProfile) {
    let available = tap_power_limit(tap, machine);
    let power = tap_power(tap);
    if power > available * (1. + 1e-7) {
        tap.violations
            .insert("power_max".into(), power / available - 1.);
        tap.valid = false;
    }
}

fn tap_readouts(tap: &TappingResult, machine: &MachineProfile) -> Value {
    let power = tap_power(tap);
    json!({
        "chipLoad": tap.pitch_mm,
        "surfaceSpeed": tap.surface_speed_m_min,
        "powerKw": power,
        "powerPct": 100. * power / machine.spindle_power_kw,
        "torqueNm": tap.torque_nm,
        "cuttingLoad":{"torqueNm":tap.torque_nm},
        "availableTorqueNm": tap.available_torque_nm,
        "tappingLimits": tap.violations.keys().collect::<Vec<_>>(),
    })
}

fn readouts(result: &CutResult, machine: &MachineProfile) -> Value {
    json!({
        "chipLoad": result.chipload_mm,
        "surfaceSpeed": result.surface_speed_m_min,
        "powerKw": result.power_kw,
        "powerPct": result.power_kw / machine.spindle_power_kw * 100.0,
        "cuttingLoad":{
            "torqueNm":result.torque_nm, "peakResultantN":result.peak_cutting_force_n,
            "thrustN":result.thrust_force_n, "axialEngagementMm":result.doc_mm,
            "radialEngagementMm":result.woc_mm,
            "effectiveDiameterMm":result.effective_diameter_mm,
        },
    })
}

/// Fresh cutting data for one operation, before applying stored overrides.
pub fn calculate(
    material: &str,
    machine_id: &str,
    tool: &Value,
    operation: &Value,
) -> Result<Value, String> {
    let cut = calculate_with_kind(
        material,
        machine_profile(machine_id)?,
        tool,
        operation["kind"].as_str().and_then(CutKind::from_wire),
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

/// Cutting data for one of a job's operations. The calculation depends on
/// nothing but its inputs, so a replan that asks again, which is every
/// replan for the operations an edit did not touch, gets the earlier answer
/// instead of running the solver again.
pub(crate) fn calculate_for_job(
    material: &str,
    machine: MachineProfile,
    tool: &Value,
    kind: CutKind,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<Arc<CutData>, String> {
    /// Answers kept; past this the memo starts again.
    const REMEMBERED: usize = 4096;
    static CUTS: OnceLock<Mutex<HashMap<[u8; 32], Arc<CutData>>>> = OnceLock::new();
    let key = serde_json::to_vec(&(material, &machine, tool, kind.as_str(), operation))
        .map(|bytes| {
            let mut digest = Sha256::new();
            digest.update(&bytes);
            digest.update(format!("{coolant:?}"));
            <[u8; 32]>::from(digest.finalize())
        })
        .ok();
    let cuts = CUTS.get_or_init(Mutex::default);
    if let Some(key) = key
        && let Some(data) = cuts.lock().ok().and_then(|cuts| cuts.get(&key).cloned())
    {
        return Ok(data);
    }
    let data = Arc::new(calculate_with_kind(
        material,
        machine,
        tool,
        Some(kind),
        operation,
        coolant,
    )?);
    if let Some(key) = key
        && let Ok(mut cuts) = cuts.lock()
    {
        if cuts.len() >= REMEMBERED {
            cuts.clear();
        }
        cuts.insert(key, data.clone());
    }
    Ok(data)
}

fn calculate_with_kind(
    material: &str,
    machine: MachineProfile,
    tool: &Value,
    kind: Option<CutKind>,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    validate_material(material)?;
    if tool["type"] == "slot_mill" {
        return Err("The calculator does not model a reduced-neck slot mill. Set the cutting recipe on the tool or edit the Groove feeds and increments.".into());
    }
    let mut profile = profiles().materials[material].clone();
    if material == "titanium"
        && tool["tool_material"].as_str().unwrap_or("carbide") == "carbide"
        && !matches!(kind, Some(CutKind::Drilling | CutKind::Tapping))
    {
        let diameter = required_number(tool, "diameter")?;
        let carbide = profile
            .tooling
            .get_mut("carbide")
            .expect("titanium carbide profile");
        // The grade-5 CAM catalog uses the conservative part of the broader titanium band.
        // Smaller mills also use a smaller chipload-to-diameter ratio. A constant ratio
        // cancels out the diameter term in RPM and makes unrelated mills run at one feed.
        carbide.surface_speed_m_min = Range {
            minimum: 45.,
            maximum: 66.5,
        };
        let scale = (0.6 + 0.4 * (diameter / 12.).sqrt()).clamp(0.7, 1.2);
        carbide.chipload_ratio = carbide.chipload_ratio.scaled(scale);
    }
    let Some(kind) = kind else {
        // Preserve standalone input errors in the order they were validated.
        let input = operation["kind"]
            .as_str()
            .ok_or("operation kind must be a string")?;
        resolve_tool(tool)?;
        return Err(format!("no cutting profile for operation kind {input:?}"));
    };
    let mut cut = if kind == CutKind::Contour {
        calculate_contour(profile, machine, tool, operation, coolant)?
    } else if matches!(
        kind,
        CutKind::Parallel
            | CutKind::Waterline
            | CutKind::Scallop
            | CutKind::Flat
            | CutKind::Facing
            | CutKind::Chamfer
            | CutKind::Swarf
            | CutKind::Roughing
            | CutKind::Adaptive
            | CutKind::AdaptivePocket
    ) {
        let mut cut = calculate_cut(
            profile.clone(),
            machine.clone(),
            tool,
            kind,
            operation,
            coolant,
            adaptive_clearing(operation),
        )?;
        add_slotting_reference(&mut cut, profile, machine, tool, operation, coolant);
        cut
    } else {
        calculate_cut(
            profile,
            machine,
            tool,
            kind,
            operation,
            coolant,
            adaptive_clearing(operation),
        )?
    };
    if let Some(capable) = tool["ramp_capable"].as_bool() {
        cut.values[setting::RAMP_CAPABLE.native] = json!(capable);
    }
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

/// The full-width slot feed for this cutter, which entry ramps and helices
/// are fed from: a ramp loads the cutter like a shallow slot, not a plunge.
fn add_slotting_reference(
    cut: &mut CutData,
    material: MaterialProfile,
    machine: MachineProfile,
    tool: &Value,
    operation: &Value,
    coolant: CoolantMode,
) {
    let slot = json!({
        "top_z_mm":operation["top_z_mm"],
        "floor_z_mm":operation[setting::FLOOR_Z.native],
        "engagement_doc_mm":operation["engagement_doc_mm"],
        "cut_intent":operation["cut_intent"],
    });
    if let Ok(data) = calculate_cut(
        material,
        machine,
        tool,
        CutKind::Roughing,
        &slot,
        coolant,
        false,
    ) {
        for field in ["feed_mm_min", "spindle_rpm"] {
            cut.values[format!("slotting_{field}")] = data.values[field].clone();
        }
    }
}

fn calculate_contour(
    material: MaterialProfile,
    machine: MachineProfile,
    tool: &Value,
    operation: &Value,
    coolant: CoolantMode,
) -> Result<CutData, String> {
    let mut finish = calculate_cut(
        material.clone(),
        machine.clone(),
        tool,
        CutKind::Contour,
        operation,
        coolant,
        adaptive_clearing(operation),
    )?;
    // Resolve opening and side cuts with the roughing models, using the same
    // selected assembly and material as the wall finishing cut.
    for (prefix, adaptive, material, machine) in [
        (
            CutKind::Roughing.as_str(),
            true,
            material.clone(),
            machine.clone(),
        ),
        ("slotting", false, material, machine),
    ] {
        let roughing = json!({
            "top_z_mm":operation["top_z_mm"],
            "floor_z_mm":operation[setting::FLOOR_Z.native],
            "engagement_doc_mm":operation["engagement_doc_mm"],
            "cut_intent":operation["cut_intent"],
        });
        match calculate_cut(
            material,
            machine,
            tool,
            CutKind::Roughing,
            &roughing,
            coolant,
            adaptive,
        ) {
            Ok(data) => {
                for field in ["stepdown_mm", "feed_mm_min", "plunge_mm_min", "spindle_rpm"] {
                    finish.values[format!("{prefix}_{field}")] = data.values[field].clone();
                }
                if adaptive {
                    finish.values["roughing_stepover_mm"] = data.values["stepover_mm"].clone();
                }
            }
            Err(message) => finish.values[format!("{prefix}_error")] = json!(message),
        }
    }
    Ok(finish)
}

/// The job's feeds feel for this cut, as the feeds engine's intent:
/// "conservative" (Gentle), "aggressive" (Push), else Normal.
fn cut_intent(operation: &Value) -> CutIntent {
    serde_json::from_value(operation["cut_intent"].clone()).unwrap_or_default()
}

fn calculate_cut(
    material: MaterialProfile,
    machine: MachineProfile,
    tool: &Value,
    kind: CutKind,
    operation: &Value,
    coolant: CoolantMode,
    adaptive_clearing: bool,
) -> Result<CutData, String> {
    use CutKind::*;

    if kind == Tapping {
        return tapping(&machine, &material, tool, operation, coolant);
    }
    // A spot or twist drill used laterally engages its conical point. The
    // chamfer feed model sizes this engagement using the effective diameter.
    // Keep the original catalog row for physical assembly and tool reporting.
    let (family_name, family, tool_profile) =
        if kind == Chamfer && matches!(tool["type"].as_str(), Some("spot_drill" | "drill")) {
            let family = &profiles().tool_families["chamfer_mill"];
            let mut cone = tool_profile(tool, family)?;
            cone.tip_diameter_mm.get_or_insert(0.0);
            if tool["flutes"].is_null() {
                cone.flutes = 2;
            }
            ("chamfer_mill", family, cone)
        } else {
            resolve_tool(tool)?
        };
    let adaptive = matches!(kind, Adaptive | AdaptivePocket) || adaptive_clearing;
    let floor_finish = kind == Flat
        || (kind == Parallel
            && operation["selected_finish_flat"] == true
            && matches!(
                family_name,
                "flat_endmill" | "single_flute_endmill" | "bullnose_endmill"
            ));
    let full_width_roughing = kind == Roughing && !adaptive;
    let engagement_kind = if floor_finish { Flat } else { kind };
    // Keys in the feeds catalog's cutting and strategy profile tables.
    let (cutting_profile, strategy) = match engagement_kind {
        Facing => ("facing", "facing"),
        Roughing if full_width_roughing => ("slotting", "slotting"),
        Roughing | Adaptive | AdaptivePocket => ("roughing", "adaptive_roughing"),
        Pocket | Slot => ("slotting", "slotting"),
        Bore => ("boring", "slotting"),
        Contour | Swarf => ("wall_finishing", "profile_finishing"),
        Flat => ("floor_finishing", "pocket_finishing"),
        Parallel | Waterline | Scallop => ("surface_finishing", "profile_finishing"),
        Chamfer => ("chamfering", "profile_finishing"),
        Drilling | Reaming | BoringCycle => ("drilling", "standard"),
        ThreadMill => ("thread_milling", "profile_finishing"),
        Tapping => unreachable!("handled by the tapping calculator"),
    };
    let snapshot = ProfileSnapshot {
        machine,
        tool: tool_profile,
        material,
        family: family.clone(),
        strategy: Some(profiles().strategies[strategy].clone()),
        provenance: BTreeMap::new(),
    };
    if kind == ThreadMill {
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
        operation[setting::FLOOR_Z.native]
            .as_f64()
            .map(|floor| top - floor)
            .filter(|depth| *depth > 0.0)
    });
    let fixed_width = operation["engagement_woc_mm"].as_f64();
    let full_depth_finish = kind == Contour && operation[setting::FULL_DEPTH_FINISH.native] == true;
    if full_depth_finish && let Some(depth) = depth.filter(|depth| *depth > reach + 1e-7) {
        return Err(format!(
            "Full-depth wall finishing needs {depth:.2} mm of axial engagement, but the selected tool has {reach:.2} mm of usable flute length at its mounted reach."
        ));
    }

    if matches!(kind, Drilling | Reaming | BoringCycle) {
        let depth = top - required_number(operation, setting::DEPTH_Z.native)?;
        if depth <= 0.0 {
            return Err("drilling depth must be below the hole entry plane".into());
        }
        let options = CalculationOptions {
            doc_mm: Range::fixed(depth),
            woc_mm: Range::fixed(diameter),
            restarts: 8,
            ..Default::default()
        };
        let recommended = budgeted_cut(&snapshot, coolant, false, |profiles, _| {
            calculate_with_intent(
                profiles,
                &options,
                IntentRequest {
                    coolant,
                    intent: cut_intent(operation),
                },
            )
            .map_err(|error| error.to_string())
        })?;
        let mut cut = summarize(kind, recommended, diameter, 1.0);
        let tip_travel = if operation[setting::DEPTH_REFERENCE.native] == "full_diameter" {
            depth + drill_tip_length(tool)?
        } else {
            depth
        };
        cut.values["peck_mm"] = json!(
            (kind == Drilling
                && (operation["peck_drill"] == true || tip_travel + 1e-7 >= 3.0 * diameter))
                .then_some(diameter.min(depth))
        );
        return Ok(cut);
    }

    let (max_doc, fixed_doc, max_woc, fixed_woc) = match engagement_kind {
        Facing => (
            depth.unwrap_or(0.5).min(reach).min(diameter * 0.2),
            None,
            Some(diameter * 0.5),
            None,
        ),
        Roughing if full_width_roughing => (
            depth
                .unwrap_or(reach)
                .min(reach)
                .min(diameter * SOLID_ENTRY_ROUGHING_STEP_RATIO)
                .min(
                    operation["axial_step_limit_mm"]
                        .as_f64()
                        .unwrap_or(f64::INFINITY),
                ),
            None,
            None,
            None,
        ),
        Roughing | Adaptive | AdaptivePocket => (
            depth.unwrap_or(reach).min(reach).min(diameter * 1.75).min(
                operation["axial_step_limit_mm"]
                    .as_f64()
                    .unwrap_or(f64::INFINITY),
            ),
            None,
            Some(
                operation["clearing"]["max_radial_engagement_mm"]
                    .as_f64()
                    .or_else(|| operation["engagement_cap_mm"].as_f64())
                    .unwrap_or(diameter * 0.22),
            ),
            fixed_width,
        ),
        Pocket | Slot => (
            depth.unwrap_or(reach).min(reach).min(diameter * 0.25),
            None,
            None,
            None,
        ),
        Bore => (
            depth.unwrap_or(reach).min(reach).min(diameter * 0.12),
            None,
            None,
            None,
        ),
        Contour => (
            depth.unwrap_or(reach).min(reach).min(
                operation["axial_step_limit_mm"]
                    .as_f64()
                    .unwrap_or(f64::INFINITY),
            ),
            full_depth_finish.then_some(depth.unwrap_or(reach).min(reach)),
            None,
            Some(fixed_width.unwrap_or(0.3).min(diameter)),
        ),
        Swarf => (
            reach,
            Some(reach),
            None,
            Some(fixed_width.unwrap_or(0.2).min(diameter)),
        ),
        Flat => {
            let allowance = operation["engagement_doc_mm"]
                .as_f64()
                .unwrap_or(DEFAULT_FLOOR_SKIN_MM);
            let overlap_width =
                floor_overlap_width(diameter, snapshot.tool.corner_radius_mm.unwrap_or(0.0));
            (
                allowance,
                Some(allowance),
                Some(overlap_width),
                Some((diameter * 0.6).min(overlap_width)),
            )
        }
        Parallel | Waterline | Scallop => {
            let allowance = operation["engagement_doc_mm"].as_f64().unwrap_or(0.2);
            (
                allowance,
                Some(allowance),
                Some(diameter * 0.12),
                fixed_width,
            )
        }
        Chamfer => {
            let width = required_number(operation, setting::CHAMFER_WIDTH.native)?;
            let depth = width / chamfer_slope(tool)?;
            (depth, Some(depth), Some(width), Some(width))
        }
        Drilling | Reaming | BoringCycle | Tapping | ThreadMill => {
            unreachable!("handled by the holemaking calculators")
        }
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
    let fixed_doc = authored_doc
        .map(|doc| doc.min(depth.unwrap_or(reach)))
        .or(fixed_doc);
    let authored_width = operation["authored_stepover_mm"].as_f64();
    let min_doc_mm = if operation[setting::PROFILE_ENTRY.native].is_object() && fixed_doc.is_none()
    {
        // An exterior pass can open into the whole stock allowance. Let the
        // calculator find a shallow pass that meets the deflection limit.
        Some(max_doc.min(diameter * 0.025))
    } else if long && operation["adaptive_rest"] == true && fixed_doc.is_none() {
        // Rest clearing around small corners can require a slender cutter
        // at full setup reach. It takes the deepest pass its deflection
        // limit allows under the ordinary roughing cap, down to a shallow
        // one.
        Some(max_doc.min(diameter * 0.025))
    } else {
        (adaptive && !long && fixed_doc.is_none()).then_some(max_doc.min(diameter * 1.5))
    };
    let options = ProfiledOptions {
        operation: kind.as_str().into(),
        cutting_profile: cutting_profile.into(),
        cut_load_percent: 100.0,
        min_doc_mm,
        max_doc_mm: Some(max_doc.max(authored_doc.unwrap_or(0.))),
        // A typed stepover is used as given; it only widens the solver's
        // recommended cap, while the tool's own limits still apply.
        max_woc_mm: max_woc.map(|cap| cap.max(authored_width.unwrap_or(0.))),
        fixed_doc_mm: fixed_doc,
        fixed_woc_mm: authored_width.or(fixed_woc),
        surface_speed: face_overrides.and_then(|limits| limits.surface_speed_m_min),
        facing_limits: tool.get("facing_limits").cloned(),
        max_deflection_mm: long.then_some(snapshot.tool.max_deflection_mm),
        restarts: 8,
        intent: cut_intent(operation),
        ..Default::default()
    };
    let recommend = |profiles: &ProfileSnapshot, preserve_doc| {
        let mut options = options.clone();
        if let Some(doc) = preserve_doc {
            options.fixed_doc_mm = Some(doc);
            options.min_doc_mm = None;
        }
        // The job's own first ask, not the budget's narrower retries, which
        // need a cut that is valid as it stands.
        let first = std::ptr::eq(profiles, &snapshot) && preserve_doc.is_none();
        let shallow =
            first && long && options.fixed_doc_mm.is_none() && options.min_doc_mm.is_none();
        let mut outcome =
            calculate_profiled_with_cam_defaults(profiles, options.clone(), coolant, adaptive);
        // A slender cutter no cut at an ordinary depth suits, such as a
        // long-reach 3 mm one into a narrow slot (#358), takes the deepest
        // pass its deflection limit allows, down to a shallow one, as rest
        // clearing does.
        if shallow
            && !outcome
                .as_ref()
                .is_ok_and(|outcome| outcome.outcome.result.as_ref().is_some_and(|cut| cut.valid))
        {
            options.min_doc_mm = Some(max_doc.min(diameter * 0.025));
            outcome = calculate_profiled_with_cam_defaults(profiles, options, coolant, adaptive);
        }
        outcome
            .map(|mut outcome| {
                if first && (authored_doc.is_some() || authored_width.is_some()) {
                    accept_deflection(&mut outcome.outcome);
                }
                outcome
            })
            .map_err(|error| error.to_string())
    };
    let can_reduce_width =
        adaptive && options.fixed_doc_mm.is_none() && options.fixed_woc_mm.is_none();
    let (result, request, mut notes, causes, mut explanations) =
        budgeted_cut(&snapshot, coolant, can_reduce_width, recommend)?;
    if let (Some(width), Some(cap)) = (authored_width, max_woc)
        && width > cap + 1e-9
    {
        notes.push(format!(
            "Stepover {width:.2} mm is above the recommended {cap:.2} mm for this cut."
        ));
    }
    let mut stepover = if full_width_roughing || matches!(kind, Bore | Pocket | Slot) {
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
        // The feeds already hold a typed width within the bend limit.
        if authored_width.is_none() {
            stepover = stepover.min(engagement.max_woc_mm);
        }
        explanations.extend(engagement.explanations);
    }
    if full_width_roughing {
        notes.push(
            "Roughing feed models full-width engagement when the first pass opens material.".into(),
        );
    }
    let mut conversion_ratio = 1.0;
    let mut bore_ramp_feed = None;
    if kind == Bore {
        let target = required_number(operation, "diameter_mm")?
            - 2.0
                * operation[setting::LEAVE_WALLS.native]
                    .as_f64()
                    .unwrap_or(0.0);
        let planned_bore = operation
            .get(setting::BORE_FINISH_ALLOWANCE.native)
            .is_some();
        if target <= diameter {
            return Err("Helical boring requires a cutter smaller than the requested bore after wall allowance.".into());
        }
        let contour_diameter_mm = if planned_bore {
            let allowance = required_number(operation, setting::BORE_FINISH_ALLOWANCE.native)?;
            let orbits =
                BoreOrbits::new((target - diameter) / 2.0, diameter / 2.0, Some(allowance)).ok_or(
                    "The bore finish allowance must be smaller than the tool-center orbit radius.",
                )?;
            diameter + 2.0 * orbits.smallest_radius()
        } else {
            // The standalone calculator also accepts the original
            // engagement and boundary tolerance inputs.
            let target = target - operation["boundary_tolerance_mm"].as_f64().unwrap_or(0.01);
            target.min(diameter + 2.0 * stepover)
        };
        let conversion = planar_circular_feed(&PlanarFeedInput {
            feed_mm_min: result.feed_mm_min,
            input_reference: PlanarFeedReference::Contour,
            contour_diameter_mm,
            cutter_diameter_mm: diameter,
            side: Side::Internal,
            max_feed_mm_min: snapshot.machine.max_feed_mm_min,
        })
        .map_err(|error| error.to_string())?;
        conversion_ratio = conversion.tool_center_feed_mm_min / result.feed_mm_min;
        bore_ramp_feed =
            planned_bore.then(|| result.plunge_mm_min.min(conversion.tool_center_feed_mm_min));
        notes.push(format!(
            "The bore feed accounts for its smallest tool-center orbit ({:.3} mm diameter).",
            conversion.tool_center_diameter_mm
        ));
    }
    let mut cut = summarize(
        kind,
        (result, request, notes, causes, explanations),
        stepover,
        conversion_ratio,
    );
    if let Some(feed) = bore_ramp_feed {
        cut.values["plunge_mm_min"] = json!(feed);
    }
    Ok(cut)
}

type RecommendedCut = (
    CutResult,
    RecommendationRequest,
    Vec<String>,
    Vec<Cause>,
    Vec<Explanation>,
);

fn resolve(outcome: IntentOutcome) -> Result<RecommendedCut, String> {
    let request = outcome.outcome.request.clone();
    let (result, mut notes, causes) = recommendation(outcome.outcome)?;
    notes.extend(outcome.notes.into_iter().map(|note| note.text));
    Ok((result, request, notes, causes, outcome.explanations))
}

fn budgeted_cut(
    profiles: &ProfileSnapshot,
    coolant: CoolantMode,
    can_reduce_width: bool,
    recommend: impl Fn(&ProfileSnapshot, Option<f64>) -> Result<IntentOutcome, String>,
) -> Result<RecommendedCut, String> {
    let mut outcome = recommend(profiles, None)?;
    let Some(normal) = outcome.outcome.result.as_ref().filter(|cut| cut.valid) else {
        return resolve(outcome);
    };
    reserve_power(&mut outcome.outcome.request.profiles.machine);
    let request = &outcome.outcome.request;
    let mut point = CutPoint {
        doc_mm: normal.doc_mm,
        woc_mm: normal.woc_mm,
        chipload_mm: normal.chipload_mm,
        surface_speed_m_min: normal.surface_speed_m_min,
    };
    let nominal = evaluate_cut(request, &point);
    if !exceeds_load(&nominal, false) {
        return resolve(outcome);
    }

    // Try less feed at the same speed and engagement before changing the
    // path. Respect the tool/material chip-load floor to avoid rubbing.
    point.chipload_mm = request.constraints.chipload_mm.minimum;
    let minimum = evaluate_cut(request, &point);
    if minimum.valid {
        let mut accepted = minimum;
        let mut upper = normal.chipload_mm;
        for _ in 0..32 {
            point.chipload_mm = (accepted.chipload_mm + upper) / 2.;
            let evaluated = evaluate_cut(request, &point);
            if evaluated.valid {
                accepted = evaluated;
            } else {
                upper = point.chipload_mm;
            }
        }
        let explanation_options = CalculationOptions {
            doc_mm: request.constraints.doc_mm,
            woc_mm: request.constraints.woc_mm,
            ..Default::default()
        };
        outcome.outcome.result = Some(accepted);
        outcome
            .explanations
            .retain(|hint| hint.limited_by == LimitKind::Coolant);
        outcome.explanations.extend(
            explain_cut(&ExplainRequest {
                outcome: Some(outcome.outcome.clone()),
                result: None,
                profiles: profiles.clone(),
                options: explanation_options,
                intent: None,
                coolant: Some(coolant),
            })
            .map_err(|error| error.to_string())?,
        );
    } else {
        let mut limited = profiles.clone();
        reserve_power(&mut limited.machine);
        // With adaptive engagement the optimizer can take a narrower radial
        // bite at the same depth. Shorten the axial pass only if needed.
        let holder = can_reduce_width.then(|| recommend(&limited, Some(normal.doc_mm)));
        outcome = match holder {
            Some(Ok(cut))
                if cut
                    .outcome
                    .result
                    .as_ref()
                    .is_some_and(|result| result.valid) =>
            {
                cut
            }
            _ => recommend(&limited, None)?,
        };
    }
    let (result, request, notes, causes, mut explanations) = resolve(outcome)?;
    explanations.push(power_explanation(result.power_kw));
    Ok((result, request, notes, causes, explanations))
}

fn summarize(
    kind: CutKind,
    (result, request, notes, causes, explanations): RecommendedCut,
    stepover: f64,
    conversion: f64,
) -> CutData {
    CutData {
        kind,
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": result.feed_mm_min * conversion,
            "plunge_mm_min": result.plunge_mm_min,
            "stepdown_mm": result.doc_mm,
            "stepover_mm": stepover,
            "power_kw": result.power_kw,
            "chipload_mm": result.chipload_mm,
            "surface_speed_m_min": result.surface_speed_m_min,
            "readouts": readouts(&result, &request.profiles.machine),
            "explanations": explanations,
            "notes": notes,
            "causes": causes,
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
    let pitch = operation[setting::PITCH.native]
        .as_f64()
        .unwrap_or(required_number(tool, "pitch_mm")?);
    let mut options = TappingOptions {
        nominal_diameter_mm: required_number(tool, "diameter")?,
        pitch_mm: pitch,
        tap_drill_mm: operation[setting::TAP_DRILL.native].as_f64(),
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
    let power = tap_power(&result);
    let budget = tap_power_limit(&result, machine);
    let limited = power > budget;
    let mut explanations = effect.explanations;
    // LinuxCNC writes spindle speed in whole RPM. Calculate load and pitch feed
    // for the same speed, respecting the lower limit even at fractional RPM.
    let rpm = (result.rpm * if limited { budget / power } else { 1. })
        .floor()
        .max(machine.min_rpm.ceil());
    if rpm != result.rpm && rpm <= machine.max_rpm {
        let fixed_speed = MachineProfile {
            min_rpm: rpm,
            max_rpm: rpm,
            ..machine.clone()
        };
        let mut actual = calculate_tapping(&fixed_speed, material, &options)
            .map_err(|error| error.to_string())?;
        actual.warnings = result.warnings;
        result = actual;
    }
    check_tap_power(&mut result, machine);
    if limited {
        explanations.push(power_explanation(tap_power(&result)));
    }
    Ok(CutData {
        kind: CutKind::Tapping,
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": result.feed_mm_min,
            "plunge_mm_min": result.feed_mm_min,
            "explanations": explanations,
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
    reserve_power(&mut snapshot.machine);
    let thread = chipwise_camcore::feeds::ThreadFeed {
        major_diameter_mm: required_number(operation, "diameter_mm")?,
        cutter_diameter_mm: snapshot.tool.diameter_mm,
        pitch_mm: required_number(operation, setting::PITCH.native)?,
        internal: operation["internal"].as_bool().unwrap_or(true),
    };
    let result = calculate_thread_milling(
        &snapshot,
        &ThreadMillOptions {
            major_diameter_mm: thread.major_diameter_mm,
            pitch_mm: thread.pitch_mm,
            internal: thread.internal,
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
    let mut explanations = effect.explanations;
    if result
        .constraint_utilization
        .get("power")
        .is_some_and(|fraction| *fraction >= 0.95)
    {
        explanations.push(power_explanation(result.power_kw));
    }
    let feed = thread
        .nominal(result.contour_feed_mm_min, snapshot.machine.max_feed_mm_min)
        .map_err(|error| error.to_string())?;
    Ok(CutData {
        kind: CutKind::ThreadMill,
        values: json!({
            "spindle_rpm": result.rpm,
            "feed_mm_min": feed,
            "plunge_mm_min": feed,
            "radial_passes": result.radial_passes,
            "power_kw": result.power_kw,
            "explanations": explanations,
            "readouts":{
                "chipLoad": result.feed_per_tooth_mm,
                "surfaceSpeed": result.surface_speed_m_min,
                "powerKw":result.power_kw,
                "powerPct":100. * result.power_kw / snapshot.machine.spindle_power_kw,
                "cuttingLoad":{
                    "peakResultantN":result.peak_cutting_force_n,
                    "axialEngagementMm":snapshot.tool.flute_length_mm,
                    "effectiveDiameterMm":snapshot.tool.diameter_mm,
                },
            },
            "notes": Cause::others(&result.warnings, &result.causes),
            "causes": result.causes.into_iter().map(Cause::standalone).collect::<Vec<_>>(),
        }),
        model: None,
        tap: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programmed_load_causes_replace_estimates_and_keep_worst_pass() {
        let cause = |code: &str, observed: f64| {
            serde_json::from_value::<Cause>(json!({
            "code":code, "observed":observed,"limit":0.01,"unit":if code.starts_with("feeds.spindle") {"m/min"} else {"mm"},"text":"Same wording"
        })).unwrap()
        };
        let speed = cause("feeds.spindle_top_speed", 0.008);
        let mut causes = vec![speed.clone(), cause("feeds.deflection", 0.1)];
        let samples = [
            cause("feeds.deflection", 0.03),
            cause("feeds.thin_chip", 0.002),
            cause("feeds.deflection", 0.06),
            cause("feeds.thin_chip", 0.007),
        ];
        for measured in [samples.to_vec(), samples.into_iter().rev().collect()] {
            refresh_load_causes(&mut causes, measured);
            assert_eq!(causes.len(), 3);
            assert!(causes.contains(&cause("feeds.deflection", 0.06)));
            assert!(causes.contains(&cause("feeds.thin_chip", 0.002)));
        }
        refresh_load_causes(&mut causes, []);
        assert_eq!(causes, [speed]);
    }

    #[test]
    fn load_profiles_keep_catalog_geometry_and_face_insert_data() {
        let job = crate::Job::default();
        let analytic = |number| {
            let (profile, source) = load_profile(&job, number).unwrap();
            assert_eq!(source, LoadGeometry::Analytic);
            chipwise_feeds::physics::PreparedCut::new(&profile, None).unwrap();
            profile
        };
        assert_eq!(analytic(4).family.geometry, "flat");
        let face = analytic(31);
        assert_eq!(face.family.geometry, "face");
        assert_eq!(face.tool.flutes, 3);
        assert_eq!(face.tool.helix_angle_deg, 0.0);
        let chamfer = analytic(11);
        assert_eq!(chamfer.family.geometry, "chamfer");
        assert_eq!(chamfer.tool.tip_diameter_mm, Some(0.5));
        assert_eq!(chamfer.tool.included_angle_deg, Some(90.0));
        let ball = analytic(9);
        assert_eq!(ball.family.geometry, "ball");
        assert!(ball.tool.ballnose);
        let bull = analytic(10);
        assert_eq!(bull.family.geometry, "bullnose");
        assert_eq!(bull.tool.corner_radius_mm, Some(1.0));
        let sampled = |number| {
            let (profile, source) = load_profile(&job, number).unwrap();
            assert_eq!(source, LoadGeometry::Sampled);
            chipwise_feeds::physics::PreparedCut::from_profile(&profile, None).unwrap();
            profile
        };
        assert_eq!(sampled(19).family.geometry, "drill");
        assert_eq!(sampled(13).family.name, "spot_drill");
        let thread = sampled(32);
        assert_eq!(thread.tool.flute_length_mm, Some(0.8));
        assert_eq!(thread.tool.flutes, 3);
        for number in [24, 45] {
            assert!(load_profile(&job, number).is_err());
        }

        let mut face = json!({
            "id":"inserts", "type":"face_mill", "diameter":25, "stickout":20,
            "flutes":4, "helix_angle_deg":12.0
        });
        let inserts = load_tool(&face).unwrap().1;
        assert_eq!(inserts.helix_angle_deg, 12.0);
        assert_eq!(inserts.included_angle_deg, None);
        face["geometry"] = json!({"taper_angle":35.0,"tip_diameter":15.0});
        let cone = load_tool(&face).unwrap().1;
        assert_eq!(cone.included_angle_deg, Some(70.0));
        assert_eq!(cone.tip_diameter_mm, Some(15.0));
        face["geometry"] = json!({"corner_radius":0.8, "taper_angle":0.0});
        let rounded = load_tool(&face).unwrap().1;
        assert_eq!(rounded.included_angle_deg, None);
        assert_eq!(rounded.corner_radius_mm, Some(0.8));
        for missing in [Value::Null, json!(0), json!(-1)] {
            face["flutes"] = missing;
            assert!(load_tool(&face).is_err());
        }
    }

    #[test]
    fn load_profiles_do_not_use_surrogate_flat_cutters() {
        let mut job = crate::Job::default();
        job.tool_library.tools.push(json!({
            "id":"special", "type":"barrel_mill", "number":99, "stickout":20, "flutes":3,
            "tip_diameter":4.0, "taper_angle":12.0, "flute_length":8.0,
            "barrel":{"form":"taper","profile_radius":50.0,"contact_zone_length":5.0}
        }));
        let (barrel, source) = load_profile(&job, 99).unwrap();
        assert_eq!(source, LoadGeometry::Sampled);
        assert!(barrel.tool.diameter_mm > 4.0);
        let mut row = json!({
            "id":"taper", "type":"end_mill", "diameter":6, "stickout":20, "flutes":3,
            "flute_length":8.0, "geometry":{"taper_angle":5.0}
        });
        assert_eq!(load_tool(&row).unwrap().2, LoadGeometry::Sampled);
        row["type"] = json!("ball_mill");
        assert_eq!(load_tool(&row).unwrap().2, LoadGeometry::Sampled);
        let slot = json!({
            "id":"keyseat","type":"slot_mill","diameter":10.,"stickout":18.,"flutes":4,
            "flute_length":2.,"neck_length":8.,"neck_diameter":4.,"shank_diameter":9.
        });
        assert_eq!(load_tool(&slot).unwrap().2, LoadGeometry::Sampled);
        assert!(
            calculate(
                DEFAULT_MATERIAL,
                DEFAULT_MACHINE,
                &slot,
                &json!({"kind":"slot"})
            )
            .unwrap_err()
            .contains("reduced-neck")
        );
        row["type"] = json!("thread_mill");
        assert!(load_tool(&row).unwrap_err().contains("cutting head"));
        row["type"] = json!("drill");
        assert!(load_tool(&row).unwrap_err().contains("point angle"));
        row["type"] = json!("face_mill");
        assert!(load_tool(&row).unwrap_err().contains("incomplete insert"));
    }

    /// A job's cut asked again with the same inputs is the earlier answer,
    /// and one input changed is a new calculation.
    #[test]
    fn a_repeated_job_cut_is_answered_from_memory() {
        let library = default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em3")
            .unwrap();
        let machine = || machine_profile(DEFAULT_MACHINE).unwrap();
        let cut = |floor: f64| json!({"kind": CutKind::Adaptive.as_str(), "top_z_mm": 0.0, "floor_z_mm": floor});
        let ask = |floor: f64| {
            calculate_for_job(
                DEFAULT_MATERIAL,
                machine(),
                tool,
                CutKind::Adaptive,
                &cut(floor),
                CoolantMode::Flood,
            )
            .unwrap()
        };
        let first = ask(-3.0);
        assert!(Arc::ptr_eq(&first, &ask(-3.0)));
        let deeper = ask(-4.0);
        assert!(!Arc::ptr_eq(&first, &deeper));
        let fresh = calculate_with_kind(
            DEFAULT_MATERIAL,
            machine(),
            tool,
            Some(CutKind::Adaptive),
            &cut(-3.0),
            CoolantMode::Flood,
        )
        .unwrap();
        assert_eq!(first.values, fresh.values);
    }

    #[test]
    fn full_depth_wall_finish_explains_insufficient_flute_length_or_reach() {
        let library = default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em12")
            .unwrap();
        let cut = json!({
            "kind": CutKind::Contour.as_str(), "top_z_mm": -1.0, "floor_z_mm": -31.0,
            "full_depth_finish": true,
        });
        for limit in ["flute_length", "stickout"] {
            let mut short = tool.clone();
            short[limit] = json!(20.0);
            let error = calculate("acetal", DEFAULT_MACHINE, &short, &cut).unwrap_err();
            assert!(
                error.contains("needs 30.00 mm of axial engagement"),
                "{error}"
            );
            assert!(error.contains("20.00 mm of usable flute length"), "{error}");
        }
    }

    #[test]
    fn a_typed_roughing_stepover_is_used_with_a_note_above_the_recommendation() {
        let job = crate::Job::default();
        let library = default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em3")
            .unwrap();
        let cut = json!({
            "kind": CutKind::Adaptive.as_str(), "top_z_mm": 0.0, "floor_z_mm": -3.0,
            "authored_stepover_mm": 1.2,
        });
        let values = calculate(&job.material, &job.machine, tool, &cut).unwrap();
        assert_eq!(values["stepover_mm"], json!(1.2), "{values}");
        assert!(values["feed_mm_min"].as_f64().is_some_and(|f| f > 0.0));
        assert!(
            values["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note.as_str().unwrap().contains("above the recommended")),
            "{values}"
        );
    }

    /// Dev's GoPro mount (#358): a 3 mm long-reach cutter (21 mm stickout)
    /// into 3.3 mm slots. Left to itself it takes a shallow cut within its
    /// deflection limit; sized by hand past that limit it still cuts.
    #[test]
    fn a_long_reach_cutter_cuts_shallow_or_as_sized() {
        let job = crate::Job::default();
        let library = default_library();
        let mut tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em3")
            .unwrap()
            .clone();
        tool["stickout"] = json!(21.0);
        tool["flute_length"] = json!(18.0);
        let slot = json!({"kind": CutKind::Adaptive.as_str(), "top_z_mm": 0.0, "floor_z_mm": -8.5});
        let auto = calculate(&job.material, &job.machine, &tool, &slot).unwrap();
        let doc = auto["stepdown_mm"].as_f64().unwrap();
        assert!(doc > 0.0 && doc < 1.0, "{auto}");
        assert!(auto["feed_mm_min"].as_f64().is_some_and(|feed| feed > 0.0));

        let mut sized = slot.clone();
        sized["authored_stepdown_mm"] = json!(1.0);
        sized["authored_stepover_mm"] = json!(0.45);
        let values = calculate(&job.material, &job.machine, &tool, &sized).unwrap();
        assert_eq!(values["stepdown_mm"], json!(1.0), "{values}");
        assert!(
            values["feed_mm_min"]
                .as_f64()
                .is_some_and(|feed| feed > 0.0)
        );
    }

    #[test]
    fn chamfer_feeds_use_the_spot_drill_cone() {
        let job = crate::Job::default();
        let library = crate::catalogs::default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "spot1")
            .unwrap();
        let values = calculate(
            &job.material,
            &job.machine,
            tool,
            &json!({"kind": CutKind::Chamfer.as_str(), "width_mm": 0.25}),
        )
        .unwrap();
        assert!(values["spindle_rpm"].as_f64().is_some_and(|rpm| rpm > 0.0));
        assert!(
            values["feed_mm_min"]
                .as_f64()
                .is_some_and(|feed| feed > 0.0)
        );
    }
}

#[cfg(test)]
mod programmed_tests {
    use super::*;

    #[test]
    fn edited_cuts_report_limit_failures_outside_search_bounds() {
        let mut cut = CutResult {
            rpm: 1000.0,
            feed_mm_min: 100.0,
            ..Default::default()
        };
        cut.violations.insert("doc_mm_max".into(), 1.0);
        assert!(!exceeds_load(&cut, false));
        cut.violations.insert("deflection_max".into(), 1.0);
        assert!(!exceeds_load(&cut, false));
        assert!(exceeds_load(&cut, true));
        for key in [
            "feed_max",
            "rpm_min",
            "rpm_max",
            "bending_stress_max",
            "cutting_force_max",
            "doc_vs_flute_length",
        ] {
            cut.violations.insert(key.into(), 1.0);
            assert!(exceeds_load(&cut, false), "{key}");
            cut.violations.remove(key);
        }
    }
}
