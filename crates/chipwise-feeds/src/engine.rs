//! Python steady-cut model port. Search order, arithmetic order, penalty order
//! and tie rules intentionally follow the reference rather than a new solver.
use crate::models::*;
use crate::ProgrammedCut;
use serde_json::json;
use std::collections::BTreeMap;
use std::f64::consts::PI;

pub const TORQUE_CONSTANT: f64 = 9_549.296_585_513_72;
pub const REFERENCE_CHIP_THICKNESS_MM: f64 = 0.1;
pub const MIN_KIENZLE_CHIP_THICKNESS_MM: f64 = 0.02;
pub const TOOL_WEAR_POWER_FACTOR: f64 = 1.25;
pub const FLUTED_CORE_DIAMETER_RATIO: f64 = 0.8;
pub const DEFAULT_DRILL_POINT_ANGLE_DEG: f64 = 118.0;
// Correctly rounded hypot(1.0, 0.4), where 0.4 is this model's fixed radial /
// tangential force ratio. Python's hypot gives bits 0x3ff13b86ea20ae5c. Some
// target libm implementations instead round sqrt(1 + 0.4 * 0.4) one ULP up;
// that changes strict deflection-boundary feasibility. Freeze the coefficient,
// not the comparison, so native and WASM use the same physical model.
pub const RESULTANT_FORCE_FACTOR: f64 = f64::from_bits(0x3ff13b86ea20ae5c);
const REFINED_STARTS: usize = 12;
const POLISH_ROUNDS: usize = 20;
pub const SEARCH_VERSION: &str = "python-mt19937-boundary-simplex-v1";
const POINT_NAMES: [&str; 4] = ["surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm"];

pub fn evaluate_cut(request: &RecommendationRequest, point: &CutPoint) -> CutResult {
    Evaluator::new(request).evaluate(*point, true)
}

pub fn recommend_cut(request: &RecommendationRequest) -> Result<CutResult, FeedsError> {
    search(request)
}

/// Profile policy changes the utility, never the physical feasibility checks.
/// The compatibility entry point keeps its original MRR objective.
pub(crate) fn recommend_profile_cut(
    request: &RecommendationRequest,
    depth_preference_weight: f64,
    depth_boundary_utility_tolerance_fraction: f64,
) -> Result<CutResult, FeedsError> {
    let mut search_result = search_with_objective(request, depth_preference_weight);
    let mut boundary_diagnostics = serde_json::Value::Null;
    if depth_preference_weight > 0.0 && !request.constraints.doc_mm.is_fixed() {
        // Solve the exact native depth boundary with the other dimensions
        // free. A four-dimensional simplex may stop arbitrarily close to the
        // boundary, which is a materially different pass plan in CAM.
        let mut boundary_request = request.clone();
        boundary_request.constraints.doc_mm = Range::fixed(request.constraints.doc_mm.maximum);
        match search_with_objective(&boundary_request, depth_preference_weight) {
            Ok(candidate) => {
                let variable_utility = search_result.as_ref().ok().map(|result| -result.score);
                let boundary_utility = -candidate.score;
                let selected = variable_utility.is_none_or(|utility| {
                    boundary_utility >= utility * (1.0 - depth_boundary_utility_tolerance_fraction)
                });
                let relative_loss = variable_utility
                    .map(|utility| ((utility - boundary_utility) / utility).max(0.0));
                boundary_diagnostics = json!({
                    "status":"feasible","selected":selected,"doc_mm":candidate.doc_mm,
                    "variable_depth_utility":variable_utility,"boundary_utility":boundary_utility,
                    "relative_utility_loss":relative_loss,
                    "utility_tolerance_fraction":depth_boundary_utility_tolerance_fraction,
                    "same_hard_limits_and_load_budget":true,
                    "reason":if !selected {"utility_loss_exceeds_profile_tolerance"} else if variable_utility.is_some_and(|utility| boundary_utility < utility) {"profile_depth_tie"} else {"higher_utility_or_only_feasible_candidate"}
                });
                if selected {
                    search_result = Ok(candidate);
                }
            }
            Err(error) => {
                boundary_diagnostics = json!({
                    "status":"no_feasible_candidate_found","selected":false,"doc_mm":request.constraints.doc_mm.maximum,
                    "reason":error.message,"same_hard_limits_and_load_budget":true,
                    "utility_tolerance_fraction":depth_boundary_utility_tolerance_fraction
                });
            }
        }
    }
    // Attribute the selected point to the user's original free/fixed inputs,
    // not the temporary fixed-DOC request used to search one solver boundary.
    let mut result = explain(request, search_result?);
    if let Some(diagnostics) = result.recommendation_diagnostics.as_mut() {
        diagnostics["objective"] = json!(if depth_preference_weight > 0.0 {
            "maximize_mrr_with_depth_preference"
        } else {
            "maximize_mrr"
        });
        diagnostics["depth_preference_weight"] = json!(depth_preference_weight);
        diagnostics["utility_formula"] = json!("mrr * (doc / maximum_doc)^depth_preference_weight");
        diagnostics["profile_search_version"] = json!("joint-exact-depth-boundary-v1");
        diagnostics["maximum_depth_candidate"] = boundary_diagnostics;
    }
    Ok(result)
}

pub(crate) fn input_error(request: &RecommendationRequest) -> Option<String> {
    let p = &request.profiles;
    let c = &request.constraints;
    if !["normal", "gentle", "very_gentle"].contains(&request.workholding_mode.as_str()) {
        return Some("workholding_mode must be normal, gentle or very_gentle".into());
    }
    for (name, value) in [
        ("max_cutting_force_n", c.max_cutting_force_n),
        ("max_cusp_height_mm", c.max_cusp_height_mm),
        ("min_relative_tool_life", c.min_relative_tool_life),
    ] {
        if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            return Some(format!("{name} must be finite and positive"));
        }
    }
    if !["limit", "report"].contains(&c.deflection_policy.as_str()) {
        return Some("deflection_policy must be limit or report".into());
    }
    if c.max_bending_stress_mpa
        .is_some_and(|v| !v.is_finite() || v <= 0.0)
    {
        return Some("max_bending_stress_mpa must be finite and positive".into());
    }
    if c.min_relative_tool_life.is_some_and(|v| v > 1.0) {
        return Some("min_relative_tool_life must not exceed 1".into());
    }
    if let Some(pilot) = c.pilot_diameter_mm {
        if !pilot.is_finite() || pilot <= 0.0 {
            return Some("pilot_diameter_mm must be finite and positive".into());
        }
        if p.tool.family != "drill" {
            return Some("pilot_diameter_mm is for twist drills".into());
        }
        if pilot >= p.tool.diameter_mm {
            return Some("pilot_diameter_mm must be smaller than the drill".into());
        }
    }
    for (name, bounds) in POINT_NAMES.iter().zip(ranges(c)) {
        if !bounds.minimum.is_finite()
            || !bounds.maximum.is_finite()
            || bounds.minimum <= 0.0
            || bounds.maximum <= 0.0
        {
            return Some((*name).into());
        }
        if bounds.minimum > bounds.maximum {
            return Some(format!(
                "invalid range: {} > {}",
                bounds.minimum, bounds.maximum
            ));
        }
    }
    for (name, value) in [
        ("tool.diameter_mm", p.tool.diameter_mm),
        ("tool.flutes", p.tool.flutes as f64),
        ("tool.stickout_mm", p.tool.stickout_mm),
        ("tool.max_deflection_mm", p.tool.max_deflection_mm),
        ("machine.min_rpm", p.machine.min_rpm),
        ("machine.max_rpm", p.machine.max_rpm),
        ("machine.peak_torque_rpm", p.machine.peak_torque_rpm),
        ("machine.max_feed_mm_min", p.machine.max_feed_mm_min),
        ("machine.spindle_power_kw", p.machine.spindle_power_kw),
        ("machine.power_scale", p.machine.power_scale),
        ("machine.torque_scale", p.machine.torque_scale),
        ("constraints.plunge_rate_scale", c.plunge_rate_scale),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Some(name.into());
        }
    }
    for (name, value) in [
        ("tool.modulus_gpa", p.tool.modulus_gpa),
        ("tool.flute_length_mm", p.tool.flute_length_mm),
        ("constraints.max_deflection_mm", c.max_deflection_mm),
    ] {
        if value.is_some_and(|v| !v.is_finite() || v <= 0.0) {
            return Some(name.into());
        }
    }
    if let Err(error) = p.validate() {
        return Some(error.message);
    }
    if p.tool.modulus_gpa.is_none()
        && !["hss", "carbide"].contains(&p.tool.tool_material.to_lowercase().as_str())
    {
        return Some("tool.modulus_gpa is required for this tool material".into());
    }
    None
}

pub(crate) struct Evaluator<'a> {
    request: &'a RecommendationRequest,
    tool: ToolProfile,
    error: Option<String>,
    beam: Cantilever,
    depth_preference_weight: f64,
}
impl<'a> Evaluator<'a> {
    pub(crate) fn new(request: &'a RecommendationRequest) -> Self {
        let mut tool = request.profiles.tool.clone();
        if tool.modulus_gpa.is_none() {
            tool.modulus_gpa = Some(tool_modulus_gpa(&tool));
        }
        let error =
            if !tool.helix_angle_deg.is_finite() || !(0.0..90.0).contains(&tool.helix_angle_deg) {
                Some("helix_angle".into())
            } else if !request
                .profiles
                .material
                .unit_power_kw_per_cm3_min
                .is_finite()
                || request.profiles.material.unit_power_kw_per_cm3_min <= 0.0
            {
                Some("unit_power".into())
            } else {
                input_error(request)
            };
        let beam = Cantilever::new(&tool);
        Self {
            request,
            tool,
            error,
            beam,
            depth_preference_weight: 0.0,
        }
    }
    pub(crate) fn programmed(&mut self, command: ProgrammedCut) -> CutResult {
        let point = CutPoint {
            doc_mm: command.doc_mm,
            woc_mm: command.woc_mm,
            // Rates are derived after the contact geometry is resolved.
            surface_speed_m_min: 0.0,
            chipload_mm: 0.0,
        };
        for (name, value) in [
            ("rpm", command.rpm),
            ("feed_mm_min", command.feed_mm_min),
            ("contour_to_center", command.contour_to_center),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return invalid(point, name);
            }
        }
        self.evaluate_rates(point, true, Some(command))
    }

    pub(crate) fn evaluate(&mut self, point: CutPoint, full: bool) -> CutResult {
        self.evaluate_rates(point, full, None)
    }

    fn evaluate_rates(
        &mut self,
        mut point: CutPoint,
        full: bool,
        command: Option<ProgrammedCut>,
    ) -> CutResult {
        if let Some(error) = &self.error {
            return invalid(point, error);
        }
        for (name, value) in POINT_NAMES.iter().zip(point.values()) {
            if command.is_some() && matches!(*name, "surface_speed_m_min" | "chipload_mm") {
                continue;
            }
            if !value.is_finite() || value <= 0.0 {
                return invalid(point, name);
            }
        }
        let tool = &self.tool;
        let profiles = &self.request.profiles;
        let machine = &profiles.machine;
        let material = &profiles.material;
        let constraints = &self.request.constraints;
        let geometry = profiles.family.geometry.as_str();
        let drill_like = geometry == "drill";
        let radius = tool.diameter_mm / 2.0;
        if radius <= 0.0 {
            return invalid(point, "geometry");
        }
        let (effective_diameter_mm, axial_factor) = engaged_geometry(tool, geometry, point.doc_mm);
        if effective_diameter_mm <= 0.0 || axial_factor <= 0.0 {
            return invalid(point, "effective_diameter");
        }
        let radial_enabled = !drill_like
            && constraints
                .radial_chip_thinning
                .unwrap_or(constraints.adaptive);
        // Use the same contact radius for compensation and physical loads.
        // sin²(phi/2) = w/D avoids losing small widths to 1 - cos(phi).
        let immersion = if drill_like {
            1.0
        } else {
            (point.woc_mm / effective_diameter_mm).min(1.0)
        };
        // Retain the established angle conversion for ordinary cuts, including
        // exact machine-limit comparisons. Switch before cancellation consumes
        // half the significand at extremely small engagements.
        let engagement = if immersion < f64::EPSILON.sqrt() {
            2.0 * chipwise_trig::asin(immersion.sqrt()).to_degrees()
        } else {
            (1.0 - 2.0 * immersion).acos().to_degrees()
        };
        let engagement_rad = engagement.to_radians();
        let radial_geometry = if immersion >= 0.5 {
            1.0
        } else {
            2.0 * (immersion * (1.0 - immersion)).sqrt()
        };
        let radial_factor = if radial_enabled { radial_geometry } else { 1.0 };
        let feed_factor = axial_factor * radial_factor;
        if feed_factor <= 0.0 {
            return invalid(point, "feed_factor");
        }
        let (rpm, adjusted, feed) = if let Some(command) = command {
            // A command fixes both rates. Invert the target compensation only
            // for reporting and range checks, never to change the actual fz.
            let feed = command.feed_mm_min / command.contour_to_center;
            let teeth = if drill_like { 1.0 } else { tool.flutes as f64 };
            let adjusted = feed / (command.rpm * teeth);
            point.surface_speed_m_min = command.rpm * PI * effective_diameter_mm / 1000.0;
            point.chipload_mm = adjusted * feed_factor;
            if !point.surface_speed_m_min.is_finite()
                || point.surface_speed_m_min <= 0.0
                || !point.chipload_mm.is_finite()
                || point.chipload_mm <= 0.0
            {
                return invalid(point, "numeric_range");
            }
            (command.rpm, adjusted, feed)
        } else {
            let mut rpm = point.surface_speed_m_min * 1000.0 / (PI * effective_diameter_mm);
            for limit in [machine.min_rpm, machine.max_rpm] {
                if rpm.is_finite() && (rpm - limit).abs() <= 1e-9 * rpm.abs().max(limit.abs()) {
                    rpm = limit;
                }
            }
            let adjusted = point.chipload_mm / feed_factor;
            let feed = if drill_like {
                adjusted * rpm
            } else {
                adjusted * tool.flutes as f64 * rpm
            };
            (rpm, adjusted, feed)
        };
        let center_feed = command.map_or(feed, |cut| cut.feed_mm_min);
        let pilot_radius = constraints.pilot_diameter_mm.unwrap_or(0.0) / 2.0;
        let sin_half_point = (tool
            .included_angle_deg
            .filter(|v| *v != 0.0)
            .unwrap_or(DEFAULT_DRILL_POINT_ANGLE_DEG)
            / 2.0)
            .to_radians()
            .sin();
        let (plunge, mrr, max_chip, mean_chip) = if drill_like {
            let chip = adjusted / tool.flutes.max(1) as f64 * sin_half_point;
            (
                feed * constraints.plunge_rate_scale,
                feed * PI * (radius.powi(2) - pilot_radius.powi(2)) / 1000.0,
                chip,
                chip,
            )
        } else {
            let tooth_feed = adjusted * axial_factor;
            (
                rpm * point.chipload_mm * constraints.plunge_rate_scale,
                feed * point.woc_mm * point.doc_mm / 1000.0,
                tooth_feed * radial_geometry,
                tooth_feed * (2.0 * immersion) / engagement_rad,
            )
        };
        let unit_power = specific_energy(
            material,
            machine,
            mean_chip,
            if drill_like {
                None
            } else {
                Some(tool.helix_angle_deg)
            },
        );
        let power = mrr * unit_power;
        let torque = power * TORQUE_CONSTANT / rpm;
        let (available_torque, spindle_power, spindle_range, range_gap) =
            spindle_capability(machine, rpm);
        let force = 60000.0 * power / point.surface_speed_m_min;
        let stress_limit = stress_limit(self.request);
        let (deflection, stress, peak_force, thrust) = if drill_like {
            (
                0.0,
                0.0,
                force,
                Some(
                    0.5 * (unit_power * 60000.0)
                        * (radius - pilot_radius)
                        * adjusted
                        * sin_half_point,
                ),
            )
        } else {
            let lag = 2.0 * point.doc_mm * tool.helix_angle_deg.to_radians().tan()
                / effective_diameter_mm;
            if !lag.is_finite() {
                return invalid(point, "numeric_range");
            }
            let ratio = peak_ratio(tool.flutes, engagement_rad, lag);
            let peak = force * ratio * RESULTANT_FORCE_FACTOR;
            let load_from_tip = point.doc_mm / 2.0;
            (
                peak / (tool.modulus_gpa.unwrap() * 1000.0) * self.beam.compliance(load_from_tip)
                    + peak * machine.holder_compliance_um_per_n / 1000.0,
                if full || stress_limit.is_some() {
                    self.beam.stress(peak, load_from_tip)
                } else {
                    0.0
                },
                peak,
                None,
            )
        };
        let effective_power = spindle_power * machine.power_scale;
        if [
            effective_diameter_mm,
            axial_factor,
            radial_factor,
            feed_factor,
            engagement,
            rpm,
            adjusted,
            feed,
            plunge,
            mrr,
            max_chip,
            mean_chip,
            unit_power,
            power,
            torque,
            available_torque,
            spindle_power,
            range_gap,
            force,
            deflection,
            stress,
            peak_force,
            effective_power,
        ]
        .iter()
        .any(|value| !value.is_finite())
            || thrust.is_some_and(|value| !value.is_finite())
        {
            return invalid(point, "numeric_range");
        }
        // Vec retains the reference's penalty summation and stable display ties.
        let mut violations = Vec::<(String, f64)>::new();
        for ((name, value), bounds) in POINT_NAMES
            .iter()
            .zip(point.values())
            .zip(ranges(constraints))
        {
            if value < bounds.minimum {
                violations.push((
                    format!("{name}_min"),
                    (bounds.minimum - value) / bounds.minimum.max(1.0),
                ));
            }
            if value > bounds.maximum {
                violations.push((
                    format!("{name}_max"),
                    (value - bounds.maximum) / bounds.maximum.max(1.0),
                ));
            }
        }
        // Python's fixed penalty order is speed, chipload, DOC, WOC.
        let doc_first = |name: &str| {
            if name.starts_with("doc_mm") {
                2
            } else if name.starts_with("woc_mm") {
                3
            } else if name.starts_with("chipload") {
                1
            } else {
                0
            }
        };
        violations.sort_by_key(|(name, _)| doc_first(name));
        let chip_below_minimum =
            !drill_like && max_chip < constraints.chipload_mm.minimum * (1.0 - 1e-9);
        if constraints.enforce_min_chip_thickness && chip_below_minimum {
            violations.push((
                "max_chip_thickness_min".into(),
                (constraints.chipload_mm.minimum - max_chip) / constraints.chipload_mm.minimum,
            ));
        }
        if rpm < machine.min_rpm {
            violations.push((
                "rpm_min".into(),
                (machine.min_rpm - rpm) / machine.min_rpm.max(1.0),
            ));
        }
        push_upper(&mut violations, "rpm_max", rpm, Some(machine.max_rpm), true);
        push_upper(
            &mut violations,
            "feed_max",
            center_feed,
            Some(machine.max_feed_mm_min),
            true,
        );
        push_upper(
            &mut violations,
            "power_max",
            power,
            Some(effective_power),
            true,
        );
        push_upper(
            &mut violations,
            "torque_max",
            torque,
            Some(available_torque),
            true,
        );
        let deflection_limit = deflection_limit(constraints, tool);
        if let Some(limit) = deflection_limit {
            if deflection > limit {
                violations.push((
                    "deflection_max".into(),
                    (deflection - limit) / limit.max(1e-6),
                ));
            }
        }
        push_upper(
            &mut violations,
            "woc_vs_tool",
            point.woc_mm,
            Some(tool.diameter_mm),
            true,
        );
        push_upper(
            &mut violations,
            "doc_vs_stickout",
            point.doc_mm,
            Some(tool.stickout_mm),
            true,
        );
        push_upper(
            &mut violations,
            "doc_vs_flute_length",
            point.doc_mm,
            tool.flute_length_mm,
            true,
        );
        push_upper(
            &mut violations,
            "cutting_force_max",
            force,
            constraints.max_cutting_force_n,
            false,
        );
        if !drill_like {
            push_upper(
                &mut violations,
                "bending_stress_max",
                stress,
                stress_limit,
                false,
            );
        }
        if let Some(thrust) = thrust {
            push_upper(
                &mut violations,
                "thrust_max",
                thrust,
                machine.max_thrust_n,
                false,
            );
        }
        if range_gap != 0.0 {
            violations.push(("rpm_range_gap".into(), range_gap));
        }
        let Some(surface) = surface_diagnostics(
            tool,
            effective_diameter_mm,
            if drill_like {
                None
            } else {
                Some(adjusted * axial_factor)
            },
            point,
            constraints.surface_speed_m_min.minimum,
            center_feed,
            machine,
        ) else {
            return invalid(point, "numeric_range");
        };
        let cusp = surface
            .get("max_cusp_height_mm")
            .and_then(|value| value.as_f64());
        let life = surface["relative_tool_life"].as_f64().unwrap();
        if let Some(cusp) = cusp {
            push_upper(
                &mut violations,
                "cusp_max",
                cusp,
                constraints.max_cusp_height_mm,
                false,
            );
        }
        if let Some(floor) = constraints.min_relative_tool_life {
            if life < floor {
                violations.push(("tool_life_min".into(), (floor - life) / floor));
            }
        }
        let valid = violations.is_empty();
        let score = if valid {
            if self.depth_preference_weight == 0.0 {
                -mrr
            } else {
                -mrr * (point.doc_mm / constraints.doc_mm.maximum)
                    .powf(self.depth_preference_weight)
            }
        } else {
            1.0 + violations.iter().map(|(_, value)| value).sum::<f64>()
        };
        if !full {
            return CutResult {
                valid,
                score,
                ..CutResult::default()
            };
        }
        let mut utilization = vec![
            (
                "rpm".to_string(),
                (rpm / machine.max_rpm.max(1.0)).max(machine.min_rpm / rpm.max(1.0)),
            ),
            (
                "feed".into(),
                center_feed / machine.max_feed_mm_min.max(1.0),
            ),
            ("power".into(), power / effective_power.max(1e-6)),
            ("torque".into(), torque / available_torque.max(1e-6)),
        ];
        if let Some(limit) = deflection_limit {
            utilization.push(("deflection".into(), deflection / limit.max(1e-6)));
        }
        for (_, value) in &mut utilization {
            *value = value.max(0.0);
        }
        if let Some(limit) = constraints.max_cutting_force_n {
            utilization.push(("cutting_force".into(), force / limit));
        }
        if let Some(limit) = stress_limit {
            if !drill_like {
                utilization.push(("bending_stress".into(), stress / limit));
            }
        }
        if let (Some(thrust), Some(limit)) = (thrust, machine.max_thrust_n) {
            utilization.push(("thrust".into(), thrust / limit));
        }
        if let (Some(cusp), Some(limit)) = (cusp, constraints.max_cusp_height_mm) {
            utilization.push(("cusp".into(), cusp / limit));
        }
        if let Some(limit) = constraints.min_relative_tool_life {
            utilization.push(("tool_life".into(), limit / life.max(1e-12)));
        }
        let mut sorted_utilization = utilization.clone();
        sorted_utilization.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut warnings = vec![];
        let mut causes = vec![];
        if let Some(radius) = surface
            .get("min_full_feed_arc_radius_mm")
            .and_then(|v| v.as_f64())
        {
            if radius > tool.diameter_mm {
                warnings.push(format!("At {:.0} mm/s^2 the machine holds {center_feed:.0} mm/min only on arcs of radius >= {radius:.1} mm; tighter corners and adaptive arcs will run slower than programmed.", machine.max_accel_mm_s2.unwrap()));
            }
        }
        if constraints.deflection_policy == "report"
            && !drill_like
            && deflection > ROUGHING_DEFLECTION_WARNING_SCALE * tool.max_deflection_mm
        {
            let text = format!(
                "The tool deflects about {deflection:.3} mm, {:.1}x its {:.3} mm limit{}. Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.",
                deflection / tool.max_deflection_mm,
                tool.max_deflection_mm,
                constraints
                    .max_deflection_mm
                    .map(|cap| format!(" (roughing allows up to {cap:.3} mm)"))
                    .unwrap_or_default()
            );
            Cause::new(
                CauseCode::Deflection,
                deflection,
                tool.max_deflection_mm,
                None,
                text,
            )
            .emit(&mut warnings, &mut causes);
        }
        if chip_below_minimum {
            let minimum = constraints.chipload_mm.minimum;
            let text = format!(
                "Actual maximum chip thickness {max_chip:.4} mm is below the chipload range minimum {minimum:.4} mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed."
            );
            Cause::new(CauseCode::ThinChip, max_chip, minimum, None, text)
                .emit(&mut warnings, &mut causes);
        }
        CutResult {
            rpm,
            feed_mm_min: feed,
            plunge_mm_min: plunge,
            doc_mm: point.doc_mm,
            woc_mm: point.woc_mm,
            surface_speed_m_min: point.surface_speed_m_min,
            chipload_mm: point.chipload_mm,
            adjusted_chipload_mm: adjusted,
            mrr_cm3_min: mrr,
            power_kw: power,
            torque_nm: torque,
            available_torque_nm: available_torque,
            cutting_force_n: force,
            deflection_mm: deflection,
            effective_diameter_mm,
            tool_engagement_angle_deg: engagement,
            axial_chip_thinning_factor: axial_factor,
            radial_chip_thinning_factor: radial_factor,
            feed_correction_factor: feed_factor,
            valid,
            violations: violations.into_iter().collect(),
            constraint_utilization: utilization.into_iter().collect(),
            limiting_constraints: sorted_utilization
                .iter()
                .take(3)
                .map(|(name, _)| name.clone())
                .collect(),
            score,
            feed_diagnostics: Some(FeedDiagnostics {
                feed_per_revolution_mm: feed / rpm,
                feed_per_tooth_mm: if drill_like {
                    None
                } else {
                    Some(feed / (rpm * tool.flutes as f64))
                },
                radial_chip_thinning_enabled: radial_enabled,
                radial_feed_multiplier: 1.0 / radial_factor,
                axial_feed_multiplier: 1.0 / axial_factor,
                max_chip_thickness_mm: Some(max_chip),
                mean_chip_thickness_mm: Some(mean_chip),
            }),
            peak_cutting_force_n: peak_force,
            bending_stress_mpa: stress,
            specific_cutting_energy_kw_per_cm3_min: unit_power,
            thrust_force_n: thrust,
            warnings,
            causes,
            spindle_range,
            surface_diagnostics: Some(surface),
            ..CutResult::default()
        }
    }
}

fn push_upper(
    metrics: &mut Vec<(String, f64)>,
    name: &str,
    value: f64,
    limit: Option<f64>,
    normalize_to_one: bool,
) {
    if let Some(limit) = limit {
        if value > limit {
            metrics.push((
                name.into(),
                (value - limit)
                    / if normalize_to_one {
                        limit.max(1.0)
                    } else {
                        limit
                    },
            ));
        }
    }
}
fn invalid(point: CutPoint, key: &str) -> CutResult {
    CutResult {
        doc_mm: point.doc_mm,
        woc_mm: point.woc_mm,
        surface_speed_m_min: point.surface_speed_m_min,
        chipload_mm: point.chipload_mm,
        score: 2.0,
        violations: BTreeMap::from([(key.into(), 1.0)]),
        ..CutResult::default()
    }
}
pub(crate) fn deflection_limit(c: &CutConstraints, tool: &ToolProfile) -> Option<f64> {
    if c.deflection_policy == "limit" {
        Some(
            c.max_deflection_mm
                .filter(|value| *value != 0.0)
                .unwrap_or(tool.max_deflection_mm),
        )
    } else {
        c.max_deflection_mm
    }
}
pub(crate) fn stress_limit(request: &RecommendationRequest) -> Option<f64> {
    request.constraints.max_bending_stress_mpa.or_else(|| {
        if request.constraints.deflection_policy == "report" {
            Some(
                if request
                    .profiles
                    .tool
                    .tool_material
                    .eq_ignore_ascii_case("carbide")
                {
                    875.0
                } else {
                    750.0
                },
            )
        } else {
            None
        }
    })
}

pub(crate) fn engaged_geometry(tool: &ToolProfile, geometry: &str, doc: f64) -> (f64, f64) {
    if geometry == "chamfer" && tool.included_angle_deg.is_some_and(|value| value != 0.0) {
        let half = (tool.included_angle_deg.unwrap() / 2.0).to_radians();
        return (
            tool.diameter_mm
                .min(tool.tip_diameter_mm.unwrap_or(0.0) + 2.0 * doc * half.tan()),
            half.cos(),
        );
    }
    let corner = if tool.ballnose {
        tool.diameter_mm / 2.0
    } else {
        tool.corner_radius_mm.unwrap_or(0.0)
    };
    if corner <= 0.0 || doc >= corner {
        return (tool.diameter_mm, 1.0);
    }
    let local = (corner.powi(2) - (corner - doc).powi(2)).max(0.0).sqrt();
    (
        tool.diameter_mm - 2.0 * corner + 2.0 * local,
        (local / corner).min(1.0),
    )
}
pub(crate) fn spindle_capability(
    machine: &MachineProfile,
    rpm: f64,
) -> (f64, f64, Option<String>, f64) {
    if machine.speed_ranges.is_empty() {
        return (
            torque_at(
                machine,
                rpm,
                machine.spindle_power_kw,
                machine.peak_torque_rpm,
            ),
            machine.spindle_power_kw,
            None,
            0.0,
        );
    }
    let mut best: Option<(f64, f64, Option<String>, f64)> = None;
    let mut best_kw = f64::NEG_INFINITY;
    for range in &machine.speed_ranges {
        if range.min_rpm <= rpm && rpm <= range.max_rpm {
            let power = range
                .spindle_power_kw
                .filter(|v| *v != 0.0)
                .unwrap_or(machine.spindle_power_kw);
            let torque = torque_at(machine, rpm, power, range.peak_torque_rpm);
            // A range with more torque may hit its scaled power ceiling sooner.
            let usable_kw = (power * machine.power_scale).min(torque * rpm / TORQUE_CONSTANT);
            if usable_kw > best_kw {
                best_kw = usable_kw;
                best = Some((torque, power, Some(range.name.clone()), 0.0));
            }
        }
    }
    if let Some(best) = best {
        return best;
    }
    let nearest = machine
        .speed_ranges
        .iter()
        .min_by(|a, b| distance_to_range(rpm, a).total_cmp(&distance_to_range(rpm, b)))
        .unwrap();
    let gap = distance_to_range(rpm, nearest) / nearest.max_rpm.max(1.0);
    let power = nearest
        .spindle_power_kw
        .filter(|v| *v != 0.0)
        .unwrap_or(machine.spindle_power_kw);
    (
        torque_at(machine, rpm, power, nearest.peak_torque_rpm),
        power,
        Some(nearest.name.clone()),
        if machine.min_rpm <= rpm && rpm <= machine.max_rpm {
            gap
        } else {
            0.0
        },
    )
}
fn distance_to_range(rpm: f64, range: &SpindleRange) -> f64 {
    (rpm - range.min_rpm).abs().min((rpm - range.max_rpm).abs())
}
fn torque_at(machine: &MachineProfile, rpm: f64, power: f64, peak: f64) -> f64 {
    (peak / rpm).min(1.0) * (power * TORQUE_CONSTANT / peak) * machine.torque_scale
}

fn surface_diagnostics(
    tool: &ToolProfile,
    diameter: f64,
    tooth_feed: Option<f64>,
    point: CutPoint,
    speed_floor: f64,
    feed: f64,
    machine: &MachineProfile,
) -> Option<serde_json::Value> {
    let mut result = serde_json::Map::new();
    if let Some(tooth_feed) = tooth_feed {
        let mark = tooth_feed.powi(2) / (4.0 * diameter);
        let corner = if tool.ballnose {
            tool.diameter_mm / 2.0
        } else {
            tool.corner_radius_mm.unwrap_or(0.0)
        };
        // Parallel passes on a plane. Only the gap between the flat lands
        // spans the corner. At a full diameter the two arcs meet at height R.
        let scallop = (corner > 0.0).then(|| {
            let flat = tool.diameter_mm - 2.0 * corner;
            let half_gap = (point.woc_mm - flat).max(0.0) / 2.0;
            corner - (corner.powi(2) - half_gap.powi(2)).max(0.0).sqrt()
        });
        if !mark.is_finite() || scallop.is_some_and(|value| !value.is_finite()) {
            return None;
        }
        result.insert("feed_mark_height_mm".into(), json!(mark));
        result.insert("stepover_scallop_height_mm".into(), json!(scallop));
        result.insert(
            "max_cusp_height_mm".into(),
            json!(mark.max(scallop.unwrap_or(0.0))),
        );
    }
    let exponent = if tool.tool_material.eq_ignore_ascii_case("hss") {
        0.125
    } else {
        0.25
    };
    result.insert("taylor_exponent".into(), json!(exponent));
    let life = (speed_floor / point.surface_speed_m_min)
        .min(1.0)
        .powf(1.0 / exponent);
    if !life.is_finite() {
        return None;
    }
    result.insert("relative_tool_life".into(), json!(life));
    if let Some(accel) = machine.max_accel_mm_s2.filter(|v| *v != 0.0) {
        let radius = (feed / 60.0).powi(2) / accel;
        if !radius.is_finite() {
            return None;
        }
        result.insert("min_full_feed_arc_radius_mm".into(), json!(radius));
    }
    Some(serde_json::Value::Object(result))
}

pub(crate) fn tool_modulus_gpa(tool: &ToolProfile) -> f64 {
    tool.modulus_gpa.unwrap_or_else(|| {
        if tool.tool_material.eq_ignore_ascii_case("hss") {
            186.0
        } else {
            517.0
        }
    })
}

/// Shared by recommendation search, programmed replay and lateral contact.
pub(crate) fn specific_energy(
    material: &MaterialProfile,
    machine: &MachineProfile,
    mean_chip: f64,
    helix_deg: Option<f64>,
) -> f64 {
    let helix = helix_deg.map_or(1.0, |angle| 1.0 - 0.01 * (angle - 14.0));
    material.unit_power_kw_per_cm3_min
        * helix
        * chip_thickness_power_factor(mean_chip, material.chip_thickness_exponent)
        * TOOL_WEAR_POWER_FACTOR
        * machine.energy_factor(&material.name)
}

pub(crate) fn chip_thickness_power_factor(mean_chip: f64, exponent: f64) -> f64 {
    (REFERENCE_CHIP_THICKNESS_MM / mean_chip.max(MIN_KIENZLE_CHIP_THICKNESS_MM))
        .powf(exponent)
        .max(1.0)
}

pub(crate) struct Cantilever {
    length: f64,
    segments: [(f64, f64, f64); 3],
    sections: [(f64, f64); 3],
}
impl Cantilever {
    pub(crate) fn new(tool: &ToolProfile) -> Self {
        let length = tool.stickout_mm;
        let fluted = length.min(tool.flute_length_mm.filter(|v| *v != 0.0).unwrap_or(length));
        let shoulder = length.min(
            fluted.max(
                tool.shoulder_length_mm
                    .filter(|v| *v != 0.0)
                    .unwrap_or(fluted),
            ),
        );
        let shank = tool
            .shank_diameter_mm
            .filter(|v| *v != 0.0)
            .unwrap_or(tool.diameter_mm);
        let core = FLUTED_CORE_DIAMETER_RATIO * tool.diameter_mm;
        Self {
            length,
            segments: [
                (0.0, length - shoulder, PI * shank.powi(4) / 64.0),
                (
                    length - shoulder,
                    length - fluted,
                    PI * tool.diameter_mm.powi(4) / 64.0,
                ),
                (length - fluted, length, PI * core.powi(4) / 64.0),
            ],
            sections: [
                (fluted, PI * core.powi(3)),
                (shoulder, PI * tool.diameter_mm.powi(3)),
                (length, PI * shank.powi(3)),
            ],
        }
    }
    pub(crate) fn compliance(&self, load_from_tip: f64) -> f64 {
        let load = self.length - load_from_tip.clamp(0.0, self.length);
        let times = load * self.length;
        let plus = load + self.length;
        let primitive = |x: f64| times * x - plus * x.powi(2) / 2.0 + x.powi(3) / 3.0;
        let mut compliance = 0.0;
        for (start, end, inertia) in self.segments {
            let end = end.min(load);
            if end > start {
                compliance += (primitive(end) - primitive(start)) / inertia;
            }
        }
        compliance
    }
    pub(crate) fn stress(&self, force: f64, load_from_tip: f64) -> f64 {
        let load = load_from_tip.clamp(0.0, self.length);
        self.sections
            .iter()
            .map(|(distance, section)| {
                if distance - load > 0.0 {
                    force * (distance - load) * 32.0 / section
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max)
    }
}

// Reflect the immersed arc to [0, engagement]. Over one pitch, the straight
// flutes contribute sum(sin(x + j*pitch)), with one change of tooth count.
// A helical edge averages that periodic function over a window of length lag.
pub(crate) fn peak_ratio(flutes: i32, engagement: f64, lag: f64) -> f64 {
    let pitch = 2.0 * PI / f64::from(flutes);
    let area = 2.0 * chipwise_trig::sin(engagement / 2.0).powi(2);
    let mean = area / pitch;
    let split = engagement % pitch;
    let count = (engagement / pitch).floor();
    // Finite sine progression as amplitude and phase.
    let wave = |n: f64| {
        let amplitude = if n <= 1.0 {
            n
        } else {
            chipwise_trig::sin(n * pitch / 2.0) / chipwise_trig::sin(pitch / 2.0)
        };
        (amplitude, (n - 1.0) * pitch / 2.0)
    };
    let left = wave(count + 1.0);
    let right = wave(count);
    let pieces = [(0.0, split, left), (split, pitch, right)];
    // At machine precision a vanishing window is bounded above by the
    // straight peak. Include the one-sided limit at the contact edge.
    if lag <= 1e-10 * pitch.min(engagement) {
        let mut peak = 0.0_f64;
        for (lo, hi, (amp, phase)) in pieces {
            if hi > lo {
                let x = (PI / 2.0 - phase).clamp(lo, hi);
                peak = peak.max(amp * chipwise_trig::sin(x + phase));
            }
        }
        return (peak / mean).max(1.0);
    }

    // Complete pitches contribute exactly their mean, regardless of phase.
    let width = lag % pitch;
    if width == 0.0 {
        return 1.0;
    }
    let integral = |x: f64| {
        let mut total = 0.0;
        for offset in [0.0, pitch] {
            for (lo, hi, (amp, phase)) in pieces {
                let a = (lo + offset - x).max(0.0);
                let b = (hi + offset - x).min(width);
                if b > a {
                    // Difference of cosines in a form stable for thin slices.
                    total += 2.0
                        * amp
                        * chipwise_trig::sin((b - a) / 2.0)
                        * chipwise_trig::sin(x - offset + (a + b) / 2.0 + phase);
                }
            }
        }
        total
    };
    let value_slope = |t: f64| {
        let x = t % pitch;
        let (amp, phase) = if x < split { left } else { right };
        (
            amp * chipwise_trig::sin(x + phase),
            amp * chipwise_trig::cos(x + phase),
        )
    };
    // Between entry/exit events of either end, the derivative of the
    // integral is a sinusoid g(x+width)-g(x). Check its maximum crossing.
    let mut events = [
        0.0,
        split,
        pitch - width,
        (split - width).rem_euclid(pitch),
        pitch,
    ];
    events.sort_by(f64::total_cmp);
    let mut best = integral(0.0);
    for pair in events.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        if hi <= lo {
            continue;
        }
        best = best.max(integral(hi));
        let mid = (lo + hi) / 2.0;
        let (a, da) = value_slope(mid);
        let (b, db) = value_slope(mid + width);
        let x = mid + chipwise_trig::atan2(b - a, da - db);
        if x > lo && x < hi {
            best = best.max(integral(x));
        }
    }
    (1.0 + (best / mean - width) / lag).max(1.0)
}
fn ranges(c: &CutConstraints) -> [Range; 4] {
    [c.surface_speed_m_min, c.chipload_mm, c.woc_mm, c.doc_mm]
}
fn fixed_point(c: &CutConstraints) -> CutPoint {
    CutPoint::from_values(ranges(c).map(Range::midpoint))
}

fn active_variables(c: &CutConstraints) -> Vec<usize> {
    ranges(c)
        .iter()
        .enumerate()
        .filter(|(_, bounds)| bounds.span() > 1e-9)
        .map(|(index, _)| index)
        .collect()
}

fn search(request: &RecommendationRequest) -> Result<CutResult, FeedsError> {
    search_with_objective(request, 0.0)
}

fn search_with_objective(
    request: &RecommendationRequest,
    depth_preference_weight: f64,
) -> Result<CutResult, FeedsError> {
    if let Some(error) = input_error(request) {
        return Err(FeedsError::no_valid_cut(
            format!("invalid input: {error}"),
            Some(invalid(fixed_point(&request.constraints), &error)),
        ));
    }
    if request.workholding_mode != "normal" {
        return recommend_workholding(request);
    }
    let active = active_variables(&request.constraints);
    let fixed = fixed_point(&request.constraints);
    let mut evaluator = Evaluator::new(request);
    evaluator.depth_preference_weight = depth_preference_weight;
    if active.is_empty() {
        let result = evaluator.evaluate(fixed, true);
        if !result.valid {
            return Err(FeedsError::no_valid_cut(
                "fixed inputs do not satisfy machine constraints",
                Some(result),
            ));
        }
        return Ok(explain(request, result));
    }
    let mut rng = PythonRandom::new(request.seed);
    let mut starts = boundary_starts(request, &mut evaluator);
    for _ in 0..request.restarts {
        for _ in 0..request.initialization_tries {
            let point = CutPoint::from_values(ranges(&request.constraints).map(|range| {
                if range.is_fixed() {
                    range.minimum
                } else {
                    range.minimum + rng.random() * range.span()
                }
            }));
            if evaluator.evaluate(point, false).valid {
                starts.push(point);
                break;
            }
        }
    }
    let mut best: Option<(CutPoint, f64)> = None;
    let mut invalid_best: Option<(CutPoint, f64)> = None;
    let mut valid_starts = vec![];
    for point in starts {
        let trial = evaluator.evaluate(point, false);
        if !trial.valid {
            keep_invalid(&mut invalid_best, point, trial.score);
            continue;
        }
        keep_best(&mut best, point, trial.score);
        valid_starts.push((trial.score, valid_starts.len(), point));
    }
    valid_starts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    valid_starts.truncate(REFINED_STARTS);
    valid_starts.sort_by_key(|entry| entry.1);
    for (_, _, start) in valid_starts {
        let candidate = amoeba(&active, start, fixed, request, &mut evaluator);
        let trial = evaluator.evaluate(candidate, false);
        if trial.valid {
            keep_best(&mut best, candidate, trial.score);
        } else {
            keep_invalid(&mut invalid_best, candidate, trial.score);
        }
    }
    if let Some((mut point, mut mrr)) = best {
        for _ in 0..POLISH_ROUNDS {
            let candidate = amoeba(&active, point, fixed, request, &mut evaluator);
            let trial = evaluator.evaluate(candidate, false);
            if !(trial.valid && -trial.score > mrr) {
                break;
            }
            point = candidate;
            mrr = -trial.score;
        }
        return Ok(explain(request, evaluator.evaluate(point, true)));
    }
    if invalid_best
        .as_ref()
        .is_none_or(|(_, score)| evaluator.evaluate(fixed, false).score < *score)
    {
        invalid_best = Some((fixed, 0.0));
    }
    Err(FeedsError::no_valid_cut(
        "no valid cut found for the requested machine/tool/material envelope",
        Some(evaluator.evaluate(invalid_best.unwrap().0, true)),
    ))
}
fn keep_best(best: &mut Option<(CutPoint, f64)>, point: CutPoint, score: f64) {
    if best.as_ref().is_none_or(|(_, mrr)| -score > *mrr) {
        *best = Some((point, -score));
    }
}
fn keep_invalid(best: &mut Option<(CutPoint, f64)>, point: CutPoint, score: f64) {
    if best.as_ref().is_none_or(|(_, old)| score < *old) {
        *best = Some((point, score));
    }
}
fn sorted_unique(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    values.dedup_by(|a, b| a == b);
    values
}
fn samples(range: Range) -> Vec<f64> {
    sorted_unique(vec![range.minimum, range.midpoint(), range.maximum])
}
fn boundary_starts(
    request: &RecommendationRequest,
    evaluator: &mut Evaluator<'_>,
) -> Vec<CutPoint> {
    let c = &request.constraints;
    let tool = &request.profiles.tool;
    let machine = &request.profiles.machine;
    let doc_high = c.doc_mm.maximum.min(tool.stickout_mm).min(
        tool.flute_length_mm
            .filter(|v| *v != 0.0)
            .unwrap_or(tool.stickout_mm),
    );
    let woc_high = c.woc_mm.maximum.min(tool.diameter_mm);
    if doc_high < c.doc_mm.minimum || woc_high < c.woc_mm.minimum {
        return vec![];
    }
    let mut docs = vec![
        c.doc_mm.minimum,
        (c.doc_mm.minimum + doc_high) / 2.0,
        doc_high,
    ];
    let widths = sorted_unique(vec![
        c.woc_mm.minimum,
        (c.woc_mm.minimum + woc_high) / 2.0,
        woc_high,
    ]);
    if tool.ballnose {
        let radius = tool.diameter_mm / 2.0;
        for speed in samples(c.surface_speed_m_min) {
            for rpm in [machine.min_rpm, machine.max_rpm] {
                let effective_radius = speed * 1000.0 / (2.0 * PI * rpm);
                if 0.0 < effective_radius && effective_radius <= radius {
                    let depth = effective_radius.powi(2)
                        / (radius + (radius.powi(2) - effective_radius.powi(2)).max(0.0).sqrt());
                    if c.doc_mm.minimum <= depth && depth <= doc_high {
                        docs.push(depth);
                    }
                }
            }
        }
        if c.doc_mm.minimum <= radius && radius <= doc_high {
            docs.push(radius);
        }
        let knots = sorted_unique(docs.clone());
        docs.extend(knots.windows(2).map(|pair| (pair[0] + pair[1]) / 2.0));
    }
    let mut starts = vec![];
    for doc in sorted_unique(docs) {
        for woc in &widths {
            for chip in samples(c.chipload_mm) {
                let (diameter, _) = engaged_geometry(tool, &request.profiles.family.geometry, doc);
                if diameter <= 0.0 {
                    continue;
                }
                let low = c
                    .surface_speed_m_min
                    .minimum
                    .max(machine.min_rpm * PI * diameter / 1000.0);
                let high = c
                    .surface_speed_m_min
                    .maximum
                    .min(machine.max_rpm * PI * diameter / 1000.0);
                if low > high {
                    continue;
                }
                let mut speeds = vec![low, (low + high) / 2.0, high];
                if c.enforce_min_chip_thickness {
                    // A compensated cut can need a narrow speed window. Seed
                    // the edges of each available RPM range and its torque knee.
                    speeds.extend(machine.speed_ranges.iter().flat_map(|range| {
                        [range.min_rpm, range.peak_torque_rpm, range.max_rpm]
                            .map(|rpm| (rpm * PI * diameter / 1000.0).clamp(low, high))
                    }));
                    speeds
                        .push((machine.peak_torque_rpm * PI * diameter / 1000.0).clamp(low, high));
                }
                for speed in sorted_unique(speeds) {
                    let point = CutPoint {
                        surface_speed_m_min: speed,
                        chipload_mm: chip,
                        woc_mm: *woc,
                        doc_mm: doc,
                    };
                    starts.push(point);
                    if let Some(limit) = c.max_cutting_force_n {
                        if !tool.ballnose {
                            let trial = evaluator.evaluate(point, true);
                            if trial.cutting_force_n > limit {
                                let depth = doc * limit / trial.cutting_force_n * (1.0 - 1e-10);
                                if c.doc_mm.minimum <= depth && depth <= doc_high {
                                    starts.push(CutPoint {
                                        doc_mm: depth,
                                        ..point
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    starts
}
fn amoeba(
    active: &[usize],
    start: CutPoint,
    fixed: CutPoint,
    request: &RecommendationRequest,
    evaluator: &mut Evaluator<'_>,
) -> CutPoint {
    let dimension = active.len();
    let start_values = start.values();
    let point: Vec<f64> = active.iter().map(|index| start_values[*index]).collect();
    let mut simplex = vec![point.clone(); dimension + 1];
    let bounds = ranges(&request.constraints);
    for (index, slot) in active.iter().enumerate() {
        let delta = (bounds[*slot].span() / 100.0).max(point[index].abs().max(1.0) * 0.01);
        simplex[index][index] += delta;
    }
    let objective = |vector: &[f64], evaluator: &mut Evaluator<'_>| {
        let mut values = fixed.values();
        for (slot, value) in active.iter().zip(vector) {
            values[*slot] = *value;
        }
        evaluator
            .evaluate(CutPoint::from_values(values), false)
            .score
    };
    let mut fx: Vec<f64> = simplex
        .iter()
        .map(|vertex| objective(vertex, evaluator))
        .collect();
    for _ in 0..100 {
        let (mut hi, mut lo, mut nhi) = if fx[0] > fx[1] { (0, 1, 1) } else { (1, 0, 0) };
        for index in 2..=dimension {
            if fx[index] <= fx[lo] {
                lo = index;
            } else if fx[index] > fx[hi] {
                nhi = hi;
                hi = index;
            } else if fx[index] > fx[nhi] {
                nhi = index;
            }
        }
        let mut midpoint = vec![0.0; dimension];
        for (index, row) in simplex.iter().enumerate() {
            if index != hi {
                for col in 0..dimension {
                    midpoint[col] += row[col];
                }
            }
        }
        for value in &mut midpoint {
            *value /= dimension as f64;
        }
        let line: Vec<f64> = (0..dimension)
            .map(|col| simplex[hi][col] - midpoint[col])
            .collect();
        if (fx[hi] - fx[lo]).abs() < (fx[hi].abs() + fx[lo].abs()) * 1e-5 + 1e-6 {
            break;
        }
        let update = |scale: f64,
                      simplex: &mut Vec<Vec<f64>>,
                      fx: &mut Vec<f64>,
                      evaluator: &mut Evaluator<'_>| {
            let next: Vec<f64> = (0..dimension)
                .map(|index| midpoint[index] + scale * line[index])
                .collect();
            let value = objective(&next, evaluator);
            if value < fx[hi] {
                simplex[hi] = next;
                fx[hi] = value;
                true
            } else {
                false
            }
        };
        update(-1.0, &mut simplex, &mut fx, evaluator);
        if fx[hi] < fx[lo] {
            update(-2.0, &mut simplex, &mut fx, evaluator);
        } else if fx[hi] >= fx[nhi] && !update(0.5, &mut simplex, &mut fx, evaluator) {
            let lowest = simplex[lo].clone();
            for (row, vertex) in simplex.iter_mut().enumerate() {
                if row != lo {
                    for (anchor, value) in lowest.iter().zip(vertex.iter_mut()) {
                        *value = (anchor + *value) / 2.0;
                    }
                    fx[row] = objective(vertex, evaluator);
                }
            }
        }
    }
    // Python min selects the first equal-scoring vertex.
    let mut best = 0;
    for index in 1..fx.len() {
        if fx[index] < fx[best] {
            best = index;
        }
    }
    let mut result = fixed.values();
    for (slot, value) in active.iter().zip(&simplex[best]) {
        result[*slot] = *value;
    }
    CutPoint::from_values(result)
}

fn explain(request: &RecommendationRequest, mut result: CutResult) -> CutResult {
    let c = &request.constraints;
    let p = &request.profiles;
    let mut limits = serde_json::Map::new();
    let mut add = |name: &str,
                   value: f64,
                   lower: Option<f64>,
                   upper: f64,
                   unit: &str,
                   source: &str| {
        let fixed = lower == Some(upper);
        let scale = if let Some(lower) = lower.filter(|_| !fixed) {
            upper - lower
        } else {
            upper
        };
        let tolerance = (scale.abs() * 0.02).max(1e-12);
        limits.insert(name.into(), json!({"value":value,"lower":lower,"upper":upper,"unit":unit,"source":source,"fixed":fixed,
            "near_lower_bound": !fixed && lower.is_some_and(|lower| (value - lower).abs() <= tolerance),
            "near_upper_bound": !fixed && (upper - value).abs() <= tolerance}));
    };
    for ((name, value), bounds) in POINT_NAMES
        .iter()
        .zip([
            result.surface_speed_m_min,
            result.chipload_mm,
            result.woc_mm,
            result.doc_mm,
        ])
        .zip(ranges(c))
    {
        add(
            name,
            value,
            Some(bounds.minimum),
            bounds.maximum,
            if *name == "surface_speed_m_min" {
                "m/min"
            } else {
                "mm"
            },
            "request",
        );
    }
    add(
        "rpm",
        result.rpm,
        Some(p.machine.min_rpm),
        p.machine.max_rpm,
        "rpm",
        "machine",
    );
    add(
        "feed",
        result.feed_mm_min,
        None,
        p.machine.max_feed_mm_min,
        "mm/min",
        "machine",
    );
    add(
        "power",
        result.power_kw,
        None,
        spindle_capability(&p.machine, result.rpm).1 * p.machine.power_scale,
        "kW",
        "machine",
    );
    add(
        "torque",
        result.torque_nm,
        None,
        result.available_torque_nm,
        "N m",
        "machine_at_recommended_rpm",
    );
    if let Some(limit) = deflection_limit(c, &p.tool) {
        add(
            "deflection",
            result.deflection_mm,
            None,
            limit,
            "mm",
            if c.max_deflection_mm.is_some() {
                "request"
            } else {
                "tool"
            },
        );
    }
    if let Some(limit) = stress_limit(request) {
        if result
            .feed_diagnostics
            .as_ref()
            .is_some_and(|d| d.feed_per_tooth_mm.is_some())
        {
            add(
                "bending_stress",
                result.bending_stress_mpa,
                None,
                limit,
                "MPa",
                if c.max_bending_stress_mpa.is_some() {
                    "request"
                } else {
                    "tool_material"
                },
            );
        }
    }
    add(
        "doc_vs_stickout",
        result.doc_mm,
        None,
        p.tool.stickout_mm,
        "mm",
        "tool",
    );
    if let Some(limit) = p.tool.flute_length_mm {
        add(
            "doc_vs_flute_length",
            result.doc_mm,
            None,
            limit,
            "mm",
            "tool",
        );
    }
    add(
        "woc_vs_tool",
        result.woc_mm,
        None,
        p.tool.diameter_mm,
        "mm",
        "tool",
    );
    if let Some(limit) = c.max_cutting_force_n {
        add(
            "cutting_force",
            result.cutting_force_n,
            None,
            limit,
            "N",
            "request",
        );
    }
    let active = active_variables(c);
    let active_names: Vec<&str> = active.iter().map(|index| POINT_NAMES[*index]).collect();
    let fixed_names: Vec<&str> = POINT_NAMES
        .iter()
        .enumerate()
        .filter(|(index, _)| !active.contains(index))
        .map(|(_, name)| *name)
        .collect();
    result.workholding_diagnostics = Some(json!({"mode":"normal","applied":false}));
    result.recommendation_diagnostics = Some(json!({
        "objective":"maximize_mrr","search_method": if active.is_empty() { "fixed_evaluation" } else { "boundary_seeded_multistart_simplex" },
        "global_optimality_proven":false,"bound_proximity_fraction":0.02,
        "optimized_variables":active_names,"fixed_variables":fixed_names,"limits":limits,"scope":"steady_cut_only",
        "phase_feed_basis":{"cutting":"steady_cut_model","plunge": if result.feed_diagnostics.as_ref().is_some_and(|d| d.feed_per_tooth_mm.is_none()) { "drill_feed_per_revolution" } else { "strategy_scaled_heuristic" },"ramp":"not_modeled","lead_in_out":"not_modeled"}
    }));
    result
}
fn recommend_workholding(request: &RecommendationRequest) -> Result<CutResult, FeedsError> {
    let tool = &request.profiles.tool;
    if ![
        "flat_endmill",
        "single_flute_endmill",
        "bullnose_endmill",
        "face_mill",
    ]
    .contains(&tool.family.as_str())
        || tool.ballnose
    {
        return Err(FeedsError::no_valid_cut("workholding presets support constant-diameter modeled milling only; use normal for drilling, ballnose or other geometry", None));
    }
    let mut normal = request.clone();
    normal.workholding_mode = "normal".into();
    let baseline = recommend_cut(&normal)?;
    let fraction = if request.workholding_mode == "gentle" {
        0.60
    } else {
        0.35
    };
    let force_cap = request
        .constraints
        .max_cutting_force_n
        .map_or(baseline.cutting_force_n * fraction, |limit| {
            limit.min(baseline.cutting_force_n * fraction)
        });
    let deflection_cap = deflection_limit(&request.constraints, tool)
        .map(|limit| limit.min(baseline.deflection_mm * fraction));
    normal.profiles.machine.max_rpm = normal.profiles.machine.max_rpm.min(baseline.rpm);
    normal.profiles.machine.max_feed_mm_min = normal
        .profiles
        .machine
        .max_feed_mm_min
        .min(baseline.feed_mm_min);
    normal.constraints.max_cutting_force_n = Some(force_cap);
    normal.constraints.max_deflection_mm = deflection_cap;
    let mut selected = recommend_cut(&normal).map_err(|error| FeedsError::no_valid_cut(format!("{} workholding: no cut found within the reduced load budget; allow a smaller DOC/WOC or use normal; chipload and cutting-speed floors were preserved", request.workholding_mode), error.best_attempt.map(|value| *value)))?;
    selected.workholding_diagnostics = Some(
        json!({"mode":request.workholding_mode,"applied":true,"force_budget_fraction":fraction,
        "max_cutting_force_n":force_cap,"max_deflection_mm":deflection_cap,"max_rpm":normal.profiles.machine.max_rpm,"max_feed_mm_min":normal.profiles.machine.max_feed_mm_min,
        "baseline":{"cutting_force_n":baseline.cutting_force_n,"deflection_mm":baseline.deflection_mm,"mrr_cm3_min":baseline.mrr_cm3_min,"rpm":baseline.rpm,"feed_mm_min":baseline.feed_mm_min,"doc_mm":baseline.doc_mm,"woc_mm":baseline.woc_mm},
        "force_ratio":selected.cutting_force_n / baseline.cutting_force_n,"deflection_ratio":selected.deflection_mm / baseline.deflection_mm,"mrr_ratio":selected.mrr_cm3_min / baseline.mrr_cm3_min,
        "scope":"steady_milling_only","workholding_capacity_verified":false}),
    );
    Ok(selected)
}

/// The integer-seeded CPython random.Random stream (MT19937 + 53-bit floats).
/// No global RNG is used, so concurrent requests cannot perturb one another.
struct PythonRandom {
    state: [u32; 624],
    index: usize,
}
impl PythonRandom {
    fn new(seed: i64) -> Self {
        let magnitude = seed.unsigned_abs();
        let mut key = vec![magnitude as u32];
        if magnitude >> 32 != 0 {
            key.push((magnitude >> 32) as u32);
        }
        let mut rng = Self {
            state: [0; 624],
            index: 624,
        };
        rng.state[0] = 19650218;
        for i in 1..624 {
            rng.state[i] = 1812433253_u32
                .wrapping_mul(rng.state[i - 1] ^ (rng.state[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        let (mut i, mut j) = (1, 0);
        for _ in 0..624.max(key.len()) {
            rng.state[i] = (rng.state[i]
                ^ (rng.state[i - 1] ^ (rng.state[i - 1] >> 30)).wrapping_mul(1664525))
            .wrapping_add(key[j])
            .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                rng.state[0] = rng.state[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            rng.state[i] = (rng.state[i]
                ^ (rng.state[i - 1] ^ (rng.state[i - 1] >> 30)).wrapping_mul(1566083941))
            .wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                rng.state[0] = rng.state[623];
                i = 1;
            }
        }
        rng.state[0] = 0x80000000;
        rng
    }
    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            for i in 0..624 {
                let y = (self.state[i] & 0x80000000) | (self.state[(i + 1) % 624] & 0x7fffffff);
                self.state[i] = self.state[(i + 397) % 624]
                    ^ (y >> 1)
                    ^ if y & 1 != 0 { 0x9908b0df } else { 0 };
            }
            self.index = 0;
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c5680;
        y ^= (y << 15) & 0xefc60000;
        y ^= y >> 18;
        y
    }
    fn random(&mut self) -> f64 {
        let a = (self.next_u32() >> 5) as f64;
        let b = (self.next_u32() >> 6) as f64;
        (a * 67108864.0 + b) / 9007199254740992.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_seed_and_double_stream() {
        let mut rng = PythonRandom::new(0);
        assert_eq!(rng.random(), 0.8444218515250481);
        assert_eq!(rng.random(), 0.7579544029403025);
        assert_eq!(rng.random(), 0.420571580830845);
        let mut negative = PythonRandom::new(-7);
        let mut positive = PythonRandom::new(7);
        for _ in 0..2000 {
            assert_eq!(negative.random(), positive.random());
        }
    }
    #[test]
    fn straight_peak_includes_one_sided_contact_edges() {
        for angle in [0.4_f64, 1.0, 3.0, 3.25, 73.7] {
            let phi = angle.to_radians();
            let expected = 2.0 * PI / chipwise_trig::tan(phi / 2.0);
            assert!((peak_ratio(1, phi, 0.0) / expected - 1.0).abs() < 1e-12);
        }
        assert!((peak_ratio(3, PI, 0.0) - PI / 3.0).abs() < 1e-12);
    }

    #[test]
    fn helical_peak_resolves_short_and_wrapped_contacts() {
        let peak = |z, a: f64, b: f64| peak_ratio(z, a.to_radians(), b.to_radians());
        assert!((peak(1, 0.5, 1.25) - 288.0).abs() < 1e-10);
        assert!((peak(3, 72.2, 240.0) - 1.0).abs() < 1e-12);
        // Two full pitches plus a window covering the entire short contact.
        assert!((peak(4, 3.1, 185.0) - 270.0 / 185.0).abs() < 1e-12);
        // Interior maximum of a moving average centered on the sine peak.
        let width = 37.5_f64.to_radians();
        let expected = 2.0 * chipwise_trig::sin(width / 2.0) / width * PI;
        assert!((peak(1, 180.0, 37.5) - expected).abs() < 1e-12);
    }
    #[test]
    fn fixed_resultant_force_coefficient_is_identical_on_all_targets() {
        assert_eq!(RESULTANT_FORCE_FACTOR.to_bits(), 0x3ff13b86ea20ae5c);
    }
}
