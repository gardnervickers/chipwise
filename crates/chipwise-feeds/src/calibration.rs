//! Fit measured straight cuts and static deflections using the same model as the planner.
use crate::{
    calculator::builtin_tool_family,
    engine::{
        tool_modulus_gpa, Cantilever, Evaluator, MIN_KIENZLE_CHIP_THICKNESS_MM,
        REFERENCE_CHIP_THICKNESS_MM, TOOL_WEAR_POWER_FACTOR,
    },
    models::*,
    ProgrammedCut,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Deserialize)]
pub struct PowerInput {
    pub machine: MachineProfile,
    pub material: MaterialProfile,
    pub tool: ToolProfile,
    pub rpm: f64,
    pub doc_mm: f64,
    pub woc_mm: f64,
    pub idle_w: f64,
    /// (feed in mm/min, measured electrical power in W) at constant spindle speed.
    pub cuts: Vec<(f64, f64)>,
    pub efficiency: f64,
}

#[derive(Serialize)]
pub struct PowerReading {
    pub feed_mm_min: f64,
    pub cutting_w: f64,
    pub chip_mm: f64,
    pub mrr_cm3_min: f64,
    pub measured_kw: f64,
    pub model_kw: f64,
    pub measured_energy_n_mm2: f64,
    pub model_energy_n_mm2: f64,
    pub ratio: f64,
}

#[derive(Serialize)]
pub struct PowerCalibration {
    pub material: String,
    pub readings: Vec<PowerReading>,
    pub energy_factor: f64,
    pub measured_exponent: Option<f64>,
    pub profile_exponent: f64,
    pub efficiency: f64,
    pub tool_wear_factor: f64,
    pub min_chip_mm: f64,
    pub reference_chip_mm: f64,
    pub wide_spread: bool,
}

fn positive(value: f64, label: &str) -> Result<f64, FeedsError> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(FeedsError::new(format!(
            "{label} must be finite and positive"
        )))
    }
}

fn slope(points: impl Iterator<Item = (f64, f64)>) -> Result<f64, FeedsError> {
    let (xy, xx) = points.fold((0.0, 0.0), |(xy, xx), (x, y)| (xy + x * y, xx + x * x));
    let result = xy / xx;
    if result.is_finite() && xx.is_finite() {
        Ok(result)
    } else {
        Err(FeedsError::new("Calibration is outside the numeric range"))
    }
}

/// Fit log(kc) against log(h). Rubbing cuts are excluded. Above the reference,
/// observations anchor the intercept without increasing the fitted span.
fn fitted_exponent(readings: &[PowerReading]) -> Result<Option<f64>, FeedsError> {
    let points = readings
        .iter()
        .filter(|r| r.chip_mm >= MIN_KIENZLE_CHIP_THICKNESS_MM)
        .map(|r| {
            (
                chipwise_trig::ln(r.chip_mm.min(REFERENCE_CHIP_THICKNESS_MM)),
                chipwise_trig::ln(r.measured_energy_n_mm2),
            )
        })
        .collect::<Vec<_>>();
    let lo = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let hi = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    if points.len() < 3 || hi - lo < chipwise_trig::ln(1.5_f64) {
        return Ok(None);
    }
    let x = points.iter().map(|p| p.0).sum::<f64>() / points.len() as f64;
    let y = points.iter().map(|p| p.1).sum::<f64>() / points.len() as f64;
    Ok(Some(-slope(
        points.into_iter().map(|(a, b)| (a - x, b - y)),
    )?))
}

/// Fit an absolute energy multiplier. Each measured command is evaluated without
/// the old multiplier. The tool wear allowance stays separate from the fit.
pub fn calibrate_power(input: PowerInput) -> Result<PowerCalibration, FeedsError> {
    let PowerInput {
        mut machine,
        material,
        tool,
        rpm,
        doc_mm,
        woc_mm,
        idle_w,
        cuts,
        efficiency,
    } = input;
    positive(rpm, "RPM")?;
    positive(doc_mm, "Stepdown")?;
    positive(woc_mm, "WOC")?;
    positive(efficiency, "Efficiency")?;
    if efficiency > 1.0 {
        return Err(FeedsError::new("Efficiency must be at most 1"));
    }
    if !idle_w.is_finite() || idle_w < 0.0 {
        return Err(FeedsError::new("Idle power must be finite and nonnegative"));
    }
    if woc_mm > tool.diameter_mm {
        return Err(FeedsError::new("WOC cannot exceed the cutter diameter"));
    }
    if cuts.is_empty() {
        return Err(FeedsError::new("Give at least one cut as FEED:WATTS"));
    }
    let family = builtin_tool_family(&tool.family)
        .filter(|family| {
            family.geometry == "flat"
                && !tool.ballnose
                && tool.corner_radius_mm.unwrap_or(0.0) == 0.0
        })
        .ok_or_else(|| FeedsError::new("Power calibration requires a flat end mill"))?;
    machine.energy_factors.clear();
    let profiles = ProfileSnapshot {
        machine,
        tool,
        material,
        family,
        strategy: None,
        provenance: Default::default(),
    };
    profiles.validate()?;
    let mut low = f64::INFINITY;
    let mut high: f64 = 0.0;
    for &(feed, watts) in &cuts {
        positive(feed, "Cut feed")?;
        if !watts.is_finite() || watts <= idle_w {
            return Err(FeedsError::new(format!(
                "The reading at {feed} mm/min ({watts} W) is not above idle ({idle_w} W)"
            )));
        }
        low = low.min(feed);
        high = high.max(feed);
    }
    let teeth = rpm * profiles.tool.flutes as f64;
    let request = RecommendationRequest {
        constraints: CutConstraints {
            doc_mm: Range::fixed(doc_mm),
            woc_mm: Range::fixed(woc_mm),
            surface_speed_m_min: Range::fixed(PI * profiles.tool.diameter_mm * rpm / 1000.0),
            chipload_mm: Range::new(low / teeth, high / teeth)?,
            adaptive: false,
            plunge_rate_scale: 1.0,
            max_deflection_mm: None,
            radial_chip_thinning: Some(false),
            enforce_min_chip_thickness: false,
            max_cutting_force_n: None,
            max_cusp_height_mm: None,
            min_relative_tool_life: None,
            deflection_policy: "report".into(),
            max_bending_stress_mpa: None,
            pilot_diameter_mm: None,
        },
        profiles,
        restarts: 0,
        initialization_tries: 0,
        seed: 0,
        workholding_mode: "normal".into(),
    };
    let mut evaluator = Evaluator::new(&request);
    let mut readings = Vec::with_capacity(cuts.len());
    for (feed_mm_min, cutting_w) in cuts {
        let cut = evaluator.programmed(ProgrammedCut {
            doc_mm,
            woc_mm,
            rpm,
            feed_mm_min,
            contour_to_center: 1.0,
        });
        let chip_mm = cut
            .feed_diagnostics
            .and_then(|d| d.mean_chip_thickness_mm)
            .ok_or_else(|| {
                FeedsError::new(format!(
                    "The model cannot evaluate the cut at {feed_mm_min} mm/min"
                ))
            })?;
        let model_kw = positive(cut.power_kw / TOOL_WEAR_POWER_FACTOR, "Modeled power")?;
        let measured_kw = positive((cutting_w - idle_w) / 1000.0 * efficiency, "Measured power")?;
        let energy = |kw| positive(kw * 60000.0 / cut.mrr_cm3_min, "Cutting energy");
        readings.push(PowerReading {
            feed_mm_min,
            cutting_w,
            chip_mm,
            mrr_cm3_min: cut.mrr_cm3_min,
            measured_kw,
            model_kw,
            measured_energy_n_mm2: energy(measured_kw)?,
            model_energy_n_mm2: energy(model_kw)?,
            ratio: positive(measured_kw / model_kw, "Energy ratio")?,
        });
    }
    let minimum = readings
        .iter()
        .map(|r| r.ratio)
        .fold(f64::INFINITY, f64::min);
    Ok(PowerCalibration {
        material: request.profiles.material.name,
        profile_exponent: request.profiles.material.chip_thickness_exponent,
        efficiency,
        energy_factor: positive(
            slope(readings.iter().map(|r| (r.model_kw, r.measured_kw)))?,
            "Energy factor",
        )?,
        measured_exponent: fitted_exponent(&readings)?,
        wide_spread: readings.iter().any(|r| r.ratio / minimum > 1.3),
        readings,
        tool_wear_factor: TOOL_WEAR_POWER_FACTOR,
        min_chip_mm: MIN_KIENZLE_CHIP_THICKNESS_MM,
        reference_chip_mm: REFERENCE_CHIP_THICKNESS_MM,
    })
}

#[derive(Deserialize)]
pub struct DeflectionInput {
    pub tool: ToolProfile,
    /// (applied force N, tip displacement mm, optional nut displacement mm).
    pub readings: Vec<(f64, f64, Option<f64>)>,
    #[serde(default)]
    pub load_from_tip_mm: f64,
}

#[derive(Serialize)]
pub struct DeflectionCalibration {
    pub force_n: Vec<f64>,
    pub tip_mm: Vec<f64>,
    pub model_tool_mm_per_n: f64,
    pub measured_tip_mm_per_n: f64,
    pub holder_compliance_um_per_n: f64,
    pub nut_mm_per_n: Option<f64>,
    pub tool_ratio: Option<f64>,
    pub check_tool: bool,
}

pub fn calibrate_deflection(input: DeflectionInput) -> Result<DeflectionCalibration, FeedsError> {
    let DeflectionInput {
        tool,
        readings,
        load_from_tip_mm,
    } = input;
    if readings.is_empty() {
        return Err(FeedsError::new(
            "Give at least one reading as FORCE:TIP[:NUT]",
        ));
    }
    tool.validate_geometry()?;
    positive(tool.diameter_mm, "Diameter")?;
    positive(tool.stickout_mm, "Stickout")?;
    if let Some(length) = tool.flute_length_mm {
        positive(length, "Flute length")?;
    }
    if !(0.0..tool.stickout_mm).contains(&load_from_tip_mm) {
        return Err(FeedsError::new(
            "Load position must lie within the stickout",
        ));
    }
    if tool.modulus_gpa.is_none()
        && !["carbide", "hss"].contains(&tool.tool_material.to_ascii_lowercase().as_str())
    {
        return Err(FeedsError::new(
            "tool.modulus_gpa is required for this tool material",
        ));
    }
    let modulus = positive(tool_modulus_gpa(&tool), "Modulus")?;
    let model = positive(
        Cantilever::new(&tool).compliance(load_from_tip_mm) / (1000.0 * modulus),
        "Tool compliance",
    )?;
    for &(force, tip, nut) in &readings {
        positive(force, "Force")?;
        positive(tip, "Tip displacement")?;
        if nut.is_some_and(|n| !n.is_finite()) {
            return Err(FeedsError::new("Nut displacement must be finite"));
        }
    }
    let tip = slope(readings.iter().map(|&(force, tip, _)| (force, tip)))?;
    let nut = readings
        .iter()
        .any(|r| r.2.is_some())
        .then(|| {
            slope(
                readings
                    .iter()
                    .filter_map(|&(force, _, nut)| nut.map(|n| (force, n))),
            )
        })
        .transpose()?;
    let ratio = nut.map(|n| (tip - n) / model);
    let compliance = (tip - model).max(0.0) * 1000.0;
    if !compliance.is_finite() || ratio.is_some_and(|r| !r.is_finite()) {
        return Err(FeedsError::new("Compliance is outside the numeric range"));
    }
    Ok(DeflectionCalibration {
        force_n: readings.iter().map(|r| r.0).collect(),
        tip_mm: readings.iter().map(|r| r.1).collect(),
        model_tool_mm_per_n: model,
        measured_tip_mm_per_n: tip,
        holder_compliance_um_per_n: compliance,
        nut_mm_per_n: nut,
        tool_ratio: ratio,
        check_tool: ratio.is_some_and(|r| (r - 1.0).abs() > 0.25),
    })
}
