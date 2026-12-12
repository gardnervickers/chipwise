//! Holemaking policies. Table-derived adjustments and modeled quantities remain
//! separately labeled in every result.
use crate::calculator::{
    DefaultOptions, RangeAdjustment, resolve_adjusted_surface_speed, resolve_defaults,
};
use crate::cutting_speed::{AutomaticSpeedOptions, resolve_automatic_surface_speed};
use crate::drill_feeds::python_g;
use crate::engine::{
    evaluate_cut, spindle_capability, MIN_KIENZLE_CHIP_THICKNESS_MM, REFERENCE_CHIP_THICKNESS_MM,
    TOOL_WEAR_POWER_FACTOR, TORQUE_CONSTANT,
};
use crate::models::*;
use crate::path_feed::{planar_circular_feed, PlanarFeedInput, PlanarFeedReference, Side};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, f64::consts::PI, sync::OnceLock};

pub const DEEP_HOLE_REFERENCE: &str =
    "https://images.toolsid.com/unibit/items/pdf/reference-guide.pdf";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeepHoleDerating {
    pub depth_to_diameter: f64,
    pub surface_speed_scale: f64,
    pub feed_scale: f64,
    pub beyond_table: bool,
    pub reference_url: String,
}
pub fn deep_hole_derating(depth_mm: f64, diameter_mm: f64) -> Result<DeepHoleDerating, FeedsError> {
    if !depth_mm.is_finite() || depth_mm <= 0.0 || !diameter_mm.is_finite() || diameter_mm <= 0.0 {
        return Err(FeedsError::new(
            "depth and diameter must be finite and positive",
        ));
    }
    let ratio = depth_mm / diameter_mm;
    if !ratio.is_finite() {
        return Err(FeedsError::new(
            "deep-hole ratio is outside the finite numeric range",
        ));
    }
    let (speed, feed) = [
        (6.0, 0.60, 0.80),
        (5.0, 0.70, 0.80),
        (4.0, 0.80, 0.90),
        (3.0, 0.90, 0.90),
    ]
    .into_iter()
    .find(|(threshold, _, _)| ratio >= *threshold)
    .map(|(_, speed, feed)| (speed, feed))
    .unwrap_or((1.0, 1.0));
    Ok(DeepHoleDerating {
        depth_to_diameter: ratio,
        surface_speed_scale: speed,
        feed_scale: feed,
        beyond_table: ratio > 6.0,
        reference_url: DEEP_HOLE_REFERENCE.into(),
    })
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PilotPlan {
    pub diameter_mm: f64,
    pub pilot_range_mm: Option<Range>,
    pub steps_mm: Vec<f64>,
}
impl PilotPlan {
    pub fn text(&self) -> String {
        if let Some(range) = self.pilot_range_mm {
            return format!(
                "drill a {:.1}-{:.1} mm pilot hole first and open it up with this drill",
                range.minimum, range.maximum
            );
        }
        if self.steps_mm.is_empty() {
            return "no pilot steps are specified".into();
        }
        let mut sizes = self.steps_mm[..self.steps_mm.len() - 1]
            .iter()
            .map(|value| format!("{value:.1}"))
            .collect::<Vec<_>>()
            .join(", ");
        sizes.push_str(&format!(" and {:.1}", self.steps_mm.last().unwrap()));
        format!(
            "step the hole up through {sizes} mm drills to this {} mm drill",
            python_g(self.diameter_mm)
        )
    }
}
pub fn pilot_plan(
    machine: &MachineProfile,
    diameter_mm: f64,
    torque_nm: f64,
    rpm: f64,
    pilot_diameter_mm: Option<f64>,
    max_drills: usize,
) -> Option<PilotPlan> {
    if validate_machine(machine).is_err()
        || [diameter_mm, torque_nm, rpm]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        || pilot_diameter_mm.is_some_and(|v| !v.is_finite() || v <= 0.0 || v >= diameter_mm)
    {
        return None;
    }
    let solid_need = torque_nm * diameter_mm.powi(2)
        / (diameter_mm.powi(2) - pilot_diameter_mm.unwrap_or(0.0).powi(2));
    let speed = rpm * PI * diameter_mm;
    if !solid_need.is_finite() || solid_need <= 0.0 || !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    // Each step runs at its own RPM. A power derating can bind before
    // the nominal torque curve, including in the constant-torque band.
    let usable_torque = |rpm: f64| {
        let (torque, power, _, gap) = spindle_capability(machine, rpm);
        if gap > 0.0 {
            return 0.0;
        }
        torque.min(power * machine.power_scale * TORQUE_CONSTANT / rpm)
    };
    let fits = |outer: f64, inner: f64| {
        let outer_rpm = (speed / (PI * outer)).clamp(machine.min_rpm, machine.max_rpm);
        let need = solid_need * (outer.powi(2) - inner.powi(2)) / diameter_mm.powi(2);
        need.is_finite() && need <= usable_torque(outer_rpm)
    };
    let have = usable_torque(rpm);
    if have >= solid_need {
        return None;
    }
    let low = ((diameter_mm * (1.0 - have / solid_need).sqrt()).max(0.15 * diameter_mm) * 10.0
        - 1e-9)
        .ceil()
        / 10.0;
    let (mut small, mut large) = (0.0, diameter_mm);
    for _ in 0..40 {
        let middle = (small + large) / 2.0;
        if fits(middle, 0.0) {
            small = middle;
        } else {
            large = middle;
        }
    }
    let high = (small.min(0.85 * diameter_mm) * 10.0 + 1e-9).floor() / 10.0;
    if low <= high {
        return Some(PilotPlan {
            diameter_mm,
            pilot_range_mm: Some(Range {
                minimum: low,
                maximum: high,
            }),
            steps_mm: vec![],
        });
    }
    for drills in 3..=max_drills {
        // Formatting rounds the actual binary value to one decimal with ties
        // to even, matching CPython round(value, 1), unlike scaled .round().
        let steps: Vec<f64> = (1..drills)
            .map(|i| {
                format!("{:.1}", diameter_mm * (i as f64 / drills as f64).sqrt())
                    .parse()
                    .expect("finite decimal")
            })
            .collect();
        let mut inner = 0.0;
        let all = steps.iter().copied().chain([diameter_mm]).all(|outer| {
            let fit = fits(outer, inner);
            inner = outer;
            fit
        });
        if all {
            return Some(PilotPlan {
                diameter_mm,
                pilot_range_mm: None,
                steps_mm: steps,
            });
        }
    }
    None
}

fn validate_machine(machine: &MachineProfile) -> Result<(), FeedsError> {
    for (name, value) in [
        ("min_rpm", machine.min_rpm),
        ("max_rpm", machine.max_rpm),
        ("peak_torque_rpm", machine.peak_torque_rpm),
        ("max_feed_mm_min", machine.max_feed_mm_min),
        ("spindle_power_kw", machine.spindle_power_kw),
        ("power_scale", machine.power_scale),
        ("torque_scale", machine.torque_scale),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(FeedsError::new(format!(
                "machine.{name} must be finite and positive"
            )));
        }
    }
    if machine.min_rpm > machine.max_rpm {
        return Err(FeedsError::new("machine.min_rpm exceeds machine.max_rpm"));
    }
    for range in &machine.speed_ranges {
        if [range.min_rpm, range.max_rpm, range.peak_torque_rpm]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
            || range.min_rpm > range.max_rpm
            || range
                .spindle_power_kw
                .is_some_and(|v| !v.is_finite() || v <= 0.0)
        {
            return Err(FeedsError::new("invalid machine spindle range"));
        }
    }
    if machine
        .energy_factors
        .iter()
        .any(|(_, v)| !v.is_finite() || *v <= 0.0)
    {
        return Err(FeedsError::new(
            "machine energy factors must be finite and positive",
        ));
    }
    Ok(())
}
fn validate_material(material: &MaterialProfile) -> Result<(), FeedsError> {
    if !material.unit_power_kw_per_cm3_min.is_finite() || material.unit_power_kw_per_cm3_min <= 0.0
    {
        return Err(FeedsError::new(
            "material unit power must be finite and positive",
        ));
    }
    if !material.chip_thickness_exponent.is_finite() || material.chip_thickness_exponent < 0.0 {
        return Err(FeedsError::new(
            "material chip-thickness exponent must be finite and nonnegative",
        ));
    }
    Ok(())
}
fn finite(values: &[f64]) -> Result<(), FeedsError> {
    if values.iter().any(|v| !v.is_finite()) {
        Err(FeedsError::new(
            "holemaking calculation is outside the finite numeric range",
        ))
    } else {
        Ok(())
    }
}
fn positive_range(range: Range) -> Result<(), FeedsError> {
    if [range.minimum, range.maximum]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
        || range.minimum > range.maximum
    {
        Err(FeedsError::new(
            "surface-speed bounds must be finite, positive and ordered",
        ))
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TappingOptions {
    pub nominal_diameter_mm: f64,
    pub pitch_mm: f64,
    #[serde(default)]
    pub tap_drill_mm: Option<f64>,
    /// Use the basic 60-degree metric thread form to estimate removed volume.
    #[serde(default)]
    pub metric_v_thread: bool,
    #[serde(default = "three")]
    pub tap_flutes: i32,
    #[serde(default = "three_float")]
    pub chamfer_threads: f64,
    #[serde(default)]
    pub rpm_cap: Option<f64>,
    #[serde(default)]
    pub surface_speed: Option<Range>,
    #[serde(default)]
    pub speed_fraction: f64,
}
fn three() -> i32 {
    3
}
fn three_float() -> f64 {
    3.0
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TappingResult {
    pub rpm: f64,
    pub power_kw: f64,
    pub feed_mm_min: f64,
    pub pitch_mm: f64,
    pub surface_speed_m_min: f64,
    pub surface_speed_range_m_min: Range,
    pub torque_nm: f64,
    pub available_torque_nm: f64,
    pub spindle_range: Option<String>,
    pub valid: bool,
    pub violations: BTreeMap<String, f64>,
    pub warnings: Vec<String>,
    pub reference_url: String,
    pub basis: String,
}
fn tapping_data() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("tables/tapping_speeds.json"))
            .expect("bundled tapping table")
    })
}
pub fn calculate_tapping(
    machine: &MachineProfile,
    material: &MaterialProfile,
    options: &TappingOptions,
) -> Result<TappingResult, FeedsError> {
    for (name, value) in [
        ("nominal_diameter_mm", options.nominal_diameter_mm),
        ("pitch_mm", options.pitch_mm),
        ("chamfer_threads", options.chamfer_threads),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(FeedsError::new(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    if options.tap_flutes < 1 {
        return Err(FeedsError::new("tap_flutes must be at least 1"));
    }
    let diameter = options.nominal_diameter_mm;
    let pitch = options.pitch_mm;
    let drill = options.tap_drill_mm.unwrap_or(diameter - pitch);
    if !drill.is_finite() || drill <= 0.0 || drill >= diameter {
        return Err(FeedsError::new(
            "tap drill must be smaller than the nominal diameter",
        ));
    }
    validate_machine(machine)?;
    validate_material(material)?;
    if options.rpm_cap.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(FeedsError::new("rpm_cap must be finite and positive"));
    }
    if !options.speed_fraction.is_finite() {
        return Err(FeedsError::new("speed_fraction must be finite"));
    }
    let data = tapping_data();
    let mut warnings = Vec::new();
    let range = if let Some(range) = options.surface_speed {
        range
    } else {
        let row = &data["materials"][material.name.to_lowercase()];
        if row.is_null() {
            return Err(FeedsError::new(format!(
                "no tapping speed data for {}",
                material.name
            )));
        }
        if let Some(note) = data["proxies"][material.name.to_lowercase()].as_str() {
            warnings.push(note.into());
        }
        Range {
            minimum: row[0].as_f64().unwrap(),
            maximum: row[1].as_f64().unwrap(),
        }
    };
    positive_range(range)?;
    let top = options
        .rpm_cap
        .map_or(machine.max_rpm, |cap| machine.max_rpm.min(cap));
    let low = range.minimum * 1000.0 / (PI * diameter);
    let high = range.maximum * 1000.0 / (PI * diameter);
    finite(&[low, high])?;
    if low <= 0.0 || high <= 0.0 {
        return Err(FeedsError::new(
            "holemaking calculation is outside the finite numeric range",
        ));
    }
    let fraction = options.speed_fraction.clamp(0.0, 1.0);
    let target = (low + (high - low) * fraction).min(top);
    let rpm = machine.min_rpm.max(target);
    let mut violations = BTreeMap::new();
    if rpm > target * (1.0 + 1e-9) {
        warnings.push(format!(
            "The calculated tap speed is {target:.0} rpm. The machine minimum sets {rpm:.0} rpm."
        ));
    }
    if rpm > high * (1.0 + 1e-9) {
        violations.insert("surface_speed_max".into(), (rpm - high) / high);
        warnings.push("Spindle minimum exceeds the tap speed range for this size.".into());
    }
    if rpm < low * (1.0 - 1e-9) {
        warnings.push("Spindle limit is below the tap speed range; tapping slower is safe.".into());
    }
    let feed = pitch * rpm;
    if feed > machine.max_feed_mm_min {
        violations.insert(
            "feed_max".into(),
            (feed - machine.max_feed_mm_min) / machine.max_feed_mm_min,
        );
    }
    let groove = if options.metric_v_thread {
        // Integrate a 60-degree V groove over the measured pilot's annulus.
        // The basic thread profile has a pitch/8 flat at its major diameter.
        let outer = diameter / 2.0;
        let inner = drill / 2.0;
        let slope = 2.0 / (3.0_f64.sqrt() * pitch);
        let full_width = inner.max(outer - (7.0 / 8.0) / slope);
        let section = |radius| 2.0 * PI * radius * (1.0 / 8.0 + slope * (outer - radius));
        let middle = (full_width + outer) / 2.0;
        // Simpson's rule integrates the quadratic section exactly.
        PI * (full_width.powi(2) - inner.powi(2))
            + (outer - full_width) / 6.0
                * (section(full_width) + 4.0 * section(middle) + section(outer))
    } else {
        // Retain the generic half-annulus estimate when no thread form is known.
        0.5 * PI / 4.0 * (diameter.powi(2) - drill.powi(2))
    };
    let chip = (diameter - drill) / 2.0 / (options.chamfer_threads * options.tap_flutes as f64);
    let chip_factor = (REFERENCE_CHIP_THICKNESS_MM / chip.max(MIN_KIENZLE_CHIP_THICKNESS_MM))
        .powf(material.chip_thickness_exponent)
        .max(1.0);
    // kW / (cm³/min) converts to N/mm² by multiplying by 60,000.
    let specific = material.unit_power_kw_per_cm3_min
        * 60000.0
        * chip_factor
        * TOOL_WEAR_POWER_FACTOR
        * machine.energy_factor(&material.name);
    // The volume cut in one revolution times specific energy gives N·mm;
    // dividing by one turn and by 1000 gives N·m.
    let torque = specific * groove * pitch / (2.0 * PI) / 1000.0;
    let (available, spindle_power, spindle_range, gap) = spindle_capability(machine, rpm);
    finite(&[
        rpm,
        feed,
        groove,
        chip,
        chip_factor,
        specific,
        torque,
        available,
        gap,
    ])?;
    if available <= 0.0 {
        return Err(FeedsError::new(
            "holemaking calculation is outside the finite numeric range",
        ));
    }
    if torque > available {
        violations.insert("torque_max".into(), (torque - available) / available);
    }
    if gap != 0.0 {
        violations.insert("rpm_range_gap".into(), gap);
    }
    warnings.push("Rigid tapping or a tension/compression holder is assumed; feed must equal pitch x rpm exactly.".into());
    let surface = PI * diameter * rpm / 1000.0;
    let power_kw = torque * rpm / TORQUE_CONSTANT;
    let power_limit = spindle_power * machine.power_scale;
    finite(&[surface, power_kw, power_limit])?;
    if power_kw > power_limit {
        violations.insert("power_max".into(), (power_kw - power_limit) / power_limit);
    }
    finite(&violations.values().copied().collect::<Vec<_>>())?;
    Ok(TappingResult {
        rpm,
        power_kw,
        feed_mm_min: feed,
        pitch_mm: pitch,
        surface_speed_m_min: surface,
        surface_speed_range_m_min: range,
        torque_nm: torque,
        available_torque_nm: available,
        spindle_range,
        valid: violations.is_empty(),
        violations,
        warnings,
        reference_url: data["reference"].as_str().unwrap().into(),
        basis: "tap_speed_table_feed_equals_pitch".into(),
    })
}

/// Find a lower-speed range that can carry this torque and synchronized feed.
/// Reuse the spindle envelope so overlapping ranges obey both power and torque.
pub fn tapping_alternative(
    machine: &MachineProfile,
    tap: &TappingResult,
) -> Result<Option<(String, f64, f64)>, FeedsError> {
    validate_machine(machine)?;
    let mut best = None;
    for range in &machine.speed_ranges {
        let rpm = tap.rpm.min(range.max_rpm).min(machine.max_rpm);
        if rpm < machine.min_rpm.max(range.min_rpm) || rpm * tap.pitch_mm > machine.max_feed_mm_min
        {
            continue;
        }
        let (torque, power, name, _) = spindle_capability(machine, rpm);
        if torque >= tap.torque_nm
            && power * machine.power_scale >= tap.torque_nm * rpm / TORQUE_CONSTANT
            && best.as_ref().is_none_or(|&(_, previous, _)| rpm > previous)
        {
            best = name.map(|name| (name, rpm, torque));
        }
    }
    Ok(best)
}

pub const REAMING_RULE:&str="Reaming speed 1/2-2/3 of drilling speed and feed 2-3x drilling feed per revolution (common machining rule of thumb).";
pub fn reaming_ranges(speed: Range, feed: Range) -> (Range, Range) {
    (
        Range {
            minimum: speed.minimum * 0.5,
            maximum: speed.maximum * (2.0 / 3.0),
        },
        Range {
            minimum: feed.minimum * 2.0,
            maximum: feed.maximum * 3.0,
        },
    )
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReamingOptions {
    pub reamer_diameter_mm: f64,
    pub pilot_diameter_mm: f64,
    #[serde(default = "hss")]
    pub tool_material: String,
    #[serde(default)]
    pub depth_mm: Option<f64>,
    #[serde(default = "one")]
    pub speed_fraction: f64,
    #[serde(default = "half")]
    pub feed_fraction: f64,
}
fn one() -> f64 {
    1.0
}
fn half() -> f64 {
    0.5
}
fn hss() -> String {
    "hss".into()
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReamingResult {
    pub rpm: f64,
    pub feed_mm_min: f64,
    pub feed_per_rev_mm: f64,
    pub surface_speed_m_min: f64,
    pub surface_speed_range_m_min: Range,
    pub feed_per_rev_range_mm: Range,
    pub stock_per_side_mm: f64,
    pub torque_nm: f64,
    pub available_torque_nm: f64,
    pub power_kw: f64,
    pub spindle_range: Option<String>,
    pub valid: bool,
    pub violations: BTreeMap<String, f64>,
    pub warnings: Vec<String>,
    pub basis: String,
}
pub fn calculate_reaming(
    machine: &MachineProfile,
    material: &MaterialProfile,
    options: &ReamingOptions,
) -> Result<ReamingResult, FeedsError> {
    for (name, fraction) in [
        ("speed_fraction", options.speed_fraction),
        ("feed_fraction", options.feed_fraction),
    ] {
        if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
            return Err(FeedsError::new(format!(
                "{name} must be between zero and one"
            )));
        }
    }
    let diameter = options.reamer_diameter_mm;
    let pilot = options.pilot_diameter_mm;
    if !pilot.is_finite() || !diameter.is_finite() || pilot <= 0.0 || pilot >= diameter {
        return Err(FeedsError::new(
            "pilot hole must be smaller than the reamer",
        ));
    }
    validate_machine(machine)?;
    validate_material(material)?;
    let stock = (diameter - pilot) / 2.0;
    let mut warnings = Vec::new();
    if !(0.05..=0.3).contains(&stock) {
        warnings.push(format!("Stock per side {stock:.3} mm is outside the usual reaming allowance of roughly 0.1-0.2 mm."));
    }
    finite(&[diameter * 4.0])?;
    let tool:ToolProfile=serde_json::from_value(json!({"name":"reamer-equivalent drill","tool_material":options.tool_material.to_lowercase(),"diameter_mm":diameter,"flutes":2,"stickout_mm":diameter*4.0,"family":"drill"})).map_err(|e|FeedsError::new(e.to_string()))?;
    let strategy: StrategyProfile = serde_json::from_value(json!({"name":"reaming"}))
        .map_err(|e| FeedsError::new(e.to_string()))?;
    let profiles = ProfileSnapshot {
        machine: machine.clone(),
        material: material.clone(),
        tool,
        family: ToolFamilyProfile {
            name: "drill".into(),
            geometry: "drill".into(),
            ballnose: false,
            description: String::new(),
            material_adjustments: BTreeMap::new(),
        },
        strategy: Some(strategy),
        provenance: BTreeMap::new(),
    };
    let source = resolve_automatic_surface_speed(&profiles, &AutomaticSpeedOptions::default())?;
    let ratio = material
        .tooling
        .get(&options.tool_material.to_lowercase())
        .ok_or_else(|| {
            FeedsError::new(format!(
                "no {} data for {}",
                options.tool_material, material.name
            ))
        })?
        .chipload_ratio;
    positive_range(ratio)?;
    let drill_feed = Range {
        minimum: ratio.minimum * diameter * 2.0,
        maximum: ratio.maximum * diameter * 2.0,
    };
    let (mut speed, feed_range) = reaming_ranges(source.source_range_m_min, drill_feed);
    if let Some(depth) = options.depth_mm {
        speed = speed.scaled(deep_hole_derating(depth, diameter)?.surface_speed_scale);
    }
    let factor = PI * diameter / 1000.0;
    let selected_speed = if options.speed_fraction == 1.0 {
        speed.maximum
    } else {
        speed.minimum + (speed.maximum - speed.minimum) * options.speed_fraction
    };
    let mut rpm = (selected_speed / factor).min(machine.max_rpm);
    let mut violations = BTreeMap::new();
    if rpm < machine.min_rpm {
        violations.insert("rpm_min".into(), (machine.min_rpm - rpm) / machine.min_rpm);
        rpm = machine.min_rpm;
    }
    if rpm * factor < speed.minimum {
        warnings.push(
            "Spindle maximum is below the reaming speed range; reaming slower is safe.".into(),
        );
    }
    let feed_per_rev = if options.feed_fraction == 0.5 {
        feed_range.midpoint()
    } else {
        feed_range.minimum + (feed_range.maximum - feed_range.minimum) * options.feed_fraction
    };
    let feed = feed_per_rev * rpm;
    if feed > machine.max_feed_mm_min {
        violations.insert(
            "feed_max".into(),
            (feed - machine.max_feed_mm_min) / machine.max_feed_mm_min,
        );
    }
    let mrr = feed * PI / 4.0 * (diameter.powi(2) - pilot.powi(2)) / 1000.0;
    let power = mrr
        * material.unit_power_kw_per_cm3_min
        * TOOL_WEAR_POWER_FACTOR
        * machine.energy_factor(&material.name)
        * (REFERENCE_CHIP_THICKNESS_MM / MIN_KIENZLE_CHIP_THICKNESS_MM)
            .powf(material.chip_thickness_exponent);
    let torque = power * TORQUE_CONSTANT / rpm;
    let (available, spindle_power, spindle_range, gap) = spindle_capability(machine, rpm);
    finite(&[
        factor,
        rpm,
        feed_per_rev,
        feed,
        mrr,
        power,
        torque,
        available,
        spindle_power,
        gap,
    ])?;
    if available <= 0.0 || spindle_power <= 0.0 {
        return Err(FeedsError::new(
            "holemaking calculation is outside the finite numeric range",
        ));
    }
    if torque > available {
        violations.insert("torque_max".into(), (torque - available) / available);
    }
    if power > spindle_power * machine.power_scale {
        violations.insert(
            "power_max".into(),
            power / (spindle_power * machine.power_scale) - 1.0,
        );
    }
    if gap != 0.0 {
        violations.insert("rpm_range_gap".into(), gap);
    }
    warnings.extend(source.warnings);
    finite(&[rpm * factor])?;
    finite(&violations.values().copied().collect::<Vec<_>>())?;
    Ok(ReamingResult {
        rpm,
        feed_mm_min: feed,
        feed_per_rev_mm: feed_per_rev,
        surface_speed_m_min: rpm * factor,
        surface_speed_range_m_min: speed,
        feed_per_rev_range_mm: feed_range,
        stock_per_side_mm: stock,
        torque_nm: torque,
        available_torque_nm: available,
        power_kw: power,
        spindle_range,
        valid: violations.is_empty(),
        violations,
        warnings,
        basis: REAMING_RULE.into(),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThreadMillOptions {
    pub major_diameter_mm: f64,
    pub pitch_mm: f64,
    #[serde(default = "yes")]
    pub internal: bool,
    #[serde(default)]
    pub engaged_length_mm: Option<f64>,
    #[serde(default = "four")]
    pub max_radial_passes: usize,
    #[serde(default)]
    pub surface_speed: Option<Range>,
    #[serde(default)]
    pub chipload: Option<Range>,
    #[serde(default)]
    pub max_cutting_force_n: Option<f64>,
}
fn yes() -> bool {
    true
}
fn four() -> usize {
    4
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadMillResult {
    pub rpm: f64,
    pub surface_speed_m_min: f64,
    pub feed_per_tooth_mm: f64,
    pub contour_feed_mm_min: f64,
    pub tool_center_feed_mm_min: f64,
    pub radial_passes: usize,
    pub radial_depth_per_pass_mm: f64,
    pub engagement_angle_deg: f64,
    pub equivalent_woc_mm: f64,
    pub deflection_mm: f64,
    pub power_kw: f64,
    pub torque_nm: f64,
    pub valid: bool,
    pub violations: BTreeMap<String, f64>,
    pub warnings: Vec<String>,
    /// The warnings the user can act on, as numbers. Adapters in this
    /// process read them; the native protocol keeps its frozen fields.
    #[serde(default, skip_serializing)]
    pub causes: Vec<Cause>,
    pub constraint_utilization: BTreeMap<String, f64>,
    pub cutting_force_n: f64,
    pub peak_cutting_force_n: f64,
}
pub fn circular_engagement_deg(
    cut_radius_mm: f64,
    wall_radius_mm: f64,
    cutter_diameter_mm: f64,
    internal: bool,
) -> Result<f64, FeedsError> {
    if [cut_radius_mm, wall_radius_mm, cutter_diameter_mm]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err(FeedsError::new(
            "circular engagement dimensions must be finite and positive",
        ));
    }
    let r = cutter_diameter_mm / 2.0;
    let cosine = if internal {
        let path = cut_radius_mm - r;
        if path <= 0.0 || wall_radius_mm >= cut_radius_mm {
            return Err(FeedsError::new(
                "thread mill must be smaller than the thread minor diameter",
            ));
        }
        (wall_radius_mm.powi(2) - path.powi(2) - r.powi(2)) / (2.0 * path * r)
    } else {
        let path = cut_radius_mm + r;
        if wall_radius_mm <= cut_radius_mm {
            return Err(FeedsError::new(
                "external wall must lie outside the cut radius",
            ));
        }
        (path.powi(2) + r.powi(2) - wall_radius_mm.powi(2)) / (2.0 * path * r)
    };
    finite(&[cosine])?;
    Ok(cosine.clamp(-1.0, 1.0).acos().to_degrees())
}
pub fn calculate_thread_milling(
    profiles: &ProfileSnapshot,
    options: &ThreadMillOptions,
) -> Result<ThreadMillResult, FeedsError> {
    if options
        .max_cutting_force_n
        .is_some_and(|force| !force.is_finite() || force <= 0.0)
    {
        return Err(FeedsError::new(
            "max_cutting_force_n must be finite and positive",
        ));
    }
    if [options.major_diameter_mm, options.pitch_mm]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err(FeedsError::new(
            "major diameter and pitch must be finite and positive",
        ));
    }
    profiles.validate()?;
    let depth = (if options.internal { 0.5413 } else { 0.6134 }) * options.pitch_mm;
    let length = options.engaged_length_mm.unwrap_or(options.pitch_mm);
    if !length.is_finite() || length <= 0.0 {
        return Err(FeedsError::new(
            "engaged_length_mm must be finite and positive",
        ));
    }
    let defaults = resolve_defaults(
        profiles,
        &DefaultOptions {
            surface_speed: options.surface_speed,
            chipload: options.chipload,
        },
    )?;
    let resolved = resolve_adjusted_surface_speed(
        profiles,
        &defaults,
        options.surface_speed,
        RangeAdjustment::default(),
    );
    let mut causes = resolved.causes;
    let (speed, mut warnings) = resolved.effective?;
    let chip = options.chipload.unwrap_or(defaults["chipload"].final_range);
    positive_range(speed)?;
    positive_range(chip)?;
    let strategy = profiles
        .strategy
        .as_ref()
        .ok_or_else(|| FeedsError::new("thread milling requires an explicit strategy"))?;
    let mut last = None;
    for passes in 1..=options.max_radial_passes.max(1) {
        let per_pass = depth / passes as f64;
        let major_r = options.major_diameter_mm / 2.0;
        let mut angle: f64 = 0.0;
        for pass in 0..passes {
            let (cut_r, wall_r) = if options.internal {
                (
                    major_r - depth + per_pass * (pass + 1) as f64,
                    major_r - depth + per_pass * pass as f64,
                )
            } else {
                (
                    major_r - per_pass * (pass + 1) as f64,
                    major_r - per_pass * pass as f64,
                )
            };
            angle = angle.max(circular_engagement_deg(
                cut_r,
                wall_r,
                profiles.tool.diameter_mm,
                options.internal,
            )?);
        }
        let woc = profiles.tool.diameter_mm / 2.0 * (1.0 - angle.to_radians().cos());
        let constraints = CutConstraints {
            doc_mm: Range::fixed(length),
            woc_mm: Range::fixed(woc),
            surface_speed_m_min: speed,
            chipload_mm: chip,
            adaptive: true,
            radial_chip_thinning: Some(true),
            enforce_min_chip_thickness: false,
            max_deflection_mm: Some(
                profiles.tool.max_deflection_mm * strategy.resolved_deflection_scale(),
            ),
            plunge_rate_scale: 1.0,
            max_cutting_force_n: options.max_cutting_force_n,
            max_cusp_height_mm: None,
            min_relative_tool_life: None,
            deflection_policy: "limit".into(),
            max_bending_stress_mpa: None,
            pilot_diameter_mm: None,
        };
        let request = RecommendationRequest {
            profiles: profiles.clone(),
            constraints,
            restarts: 48,
            initialization_tries: 64,
            seed: 0,
            workholding_mode: "normal".into(),
        };
        let mut best = None;
        for fraction in [1.0, 0.75, 0.5, 0.25, 0.0] {
            let fz = chip.minimum + (chip.maximum - chip.minimum) * fraction;
            let cut = evaluate_cut(
                &request,
                &CutPoint {
                    surface_speed_m_min: speed.maximum,
                    chipload_mm: fz,
                    woc_mm: woc,
                    doc_mm: length,
                },
            );
            if cut.valid {
                best = Some(cut);
                break;
            }
            if best.is_none() {
                best = Some(cut);
            }
        }
        let cut = best.expect("nonempty feed candidates");
        let valid = cut.valid;
        last = Some((passes, per_pass, angle, woc, cut));
        if valid {
            break;
        }
    }
    let (passes, per_pass, angle, woc, cut) = last.expect("at least one radial pass");
    let circular = planar_circular_feed(&PlanarFeedInput {
        feed_mm_min: if cut.feed_mm_min > 0.0 {
            cut.feed_mm_min
        } else {
            1e-9
        },
        input_reference: PlanarFeedReference::Contour,
        contour_diameter_mm: options.major_diameter_mm,
        cutter_diameter_mm: profiles.tool.diameter_mm,
        side: if options.internal {
            Side::Internal
        } else {
            Side::External
        },
        max_feed_mm_min: profiles.machine.max_feed_mm_min,
    })?;
    Cause::append(&mut warnings, &mut causes, &cut);
    let mut violations = cut.violations;
    if !circular.within_feed_limit {
        violations.insert(
            "feed_max".into(),
            circular.tool_center_feed_mm_min / profiles.machine.max_feed_mm_min - 1.0,
        );
    }
    warnings.push("Feed is converted to the tool-centre path; confirm whether your CAM/controller expects centre or contour feed.".into());
    Ok(ThreadMillResult {
        rpm: cut.rpm,
        surface_speed_m_min: cut.surface_speed_m_min,
        feed_per_tooth_mm: cut
            .feed_diagnostics
            .and_then(|d| d.feed_per_tooth_mm)
            .unwrap_or(0.0),
        contour_feed_mm_min: circular.contour_feed_mm_min,
        tool_center_feed_mm_min: circular.tool_center_feed_mm_min,
        radial_passes: passes,
        radial_depth_per_pass_mm: per_pass,
        engagement_angle_deg: angle,
        equivalent_woc_mm: woc,
        deflection_mm: cut.deflection_mm,
        power_kw: cut.power_kw,
        torque_nm: cut.torque_nm,
        valid: violations.is_empty(),
        violations,
        warnings,
        causes,
        constraint_utilization: cut.constraint_utilization,
        cutting_force_n: cut.cutting_force_n,
        peak_cutting_force_n: cut.peak_cutting_force_n,
    })
}
