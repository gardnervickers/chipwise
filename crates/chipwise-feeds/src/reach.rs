//! Tool reach and modeled radial-load limits for milling.
use crate::engine::{chip_thickness_power_factor, tool_modulus_gpa, Cantilever, Evaluator};
use crate::explain::{Explanation, LimitKind};
use crate::{CutPoint, CutResult, FeedsError, RecommendationRequest, ToolProfile};
use serde::{Deserialize, Serialize};

const REACH_SOURCE: &str = "requested reach and holder clearance";
const BEAM_SOURCE: &str = "Chipwise shank, shoulder and fluted-section cantilever model";
const CUT_SOURCE: &str = "Chipwise peak-force and deflection model";
const RELATIVE_WIDTH_TOLERANCE: f64 = 1e-9;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReachRequest {
    pub tool: ToolProfile,
    pub required_reach_mm: f64,
    pub holder_clearance_mm: f64,
    pub max_deflection_mm: f64,
    #[serde(default)]
    pub max_stickout_mm: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StickoutSeverity {
    None,
    Note,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReachPlan {
    pub stickout_mm: f64,
    pub max_radial_force_n: f64,
    pub deflection_mm_per_n: f64,
    pub stickout_ratio: f64,
    pub stickout_severity: StickoutSeverity,
    pub blocker: Option<String>,
    pub explanations: Vec<Explanation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeflectionAtForceRequest {
    pub plan: ReachPlan,
    pub radial_force_n: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForceDeflection {
    pub deflection_mm: f64,
    pub explanations: Vec<Explanation>,
}

impl ReachPlan {
    /// Deflection at the cutter tip from a transverse point load.
    pub fn deflection_at_force(&self, radial_force_n: f64) -> Result<ForceDeflection, FeedsError> {
        nonnegative("radial_force_n", radial_force_n)?;
        positive("plan.deflection_mm_per_n", self.deflection_mm_per_n)?;
        let deflection_mm = radial_force_n * self.deflection_mm_per_n;
        nonnegative("deflection_mm", deflection_mm)?;
        Ok(ForceDeflection {
            deflection_mm,
            explanations: vec![explanation(
                "deflection_mm",
                deflection_mm,
                "mm",
                LimitKind::CuttingForce,
                format!(
                    "{radial_force_n:.3} N at the cutter tip bends the tool by {deflection_mm:.6} mm."
                ),
                BEAM_SOURCE,
            )],
        })
    }
}

/// Calculate the smallest whole-mm protrusion that reaches the cut. The
/// cantilever load is applied at the tip, with a rigid holder.
pub fn reach_plan(request: &ReachRequest) -> Result<ReachPlan, FeedsError> {
    nonnegative("required_reach_mm", request.required_reach_mm)?;
    nonnegative("holder_clearance_mm", request.holder_clearance_mm)?;
    positive("max_deflection_mm", request.max_deflection_mm)?;
    if let Some(limit) = request.max_stickout_mm {
        positive("max_stickout_mm", limit)?;
    }
    let mut tool = request.tool.clone();
    tool.validate_geometry()?;
    positive("tool.diameter_mm", tool.diameter_mm)?;
    if let Some(length) = tool.flute_length_mm {
        positive("tool.flute_length_mm", length)?;
    }
    if tool.modulus_gpa.is_none()
        && !["carbide", "hss"].contains(&tool.tool_material.to_ascii_lowercase().as_str())
    {
        return Err(FeedsError::new(
            "tool.modulus_gpa is required for this tool material",
        ));
    }
    let modulus = tool_modulus_gpa(&tool);
    positive("tool.modulus_gpa", modulus)?;

    let needed = request.required_reach_mm + request.holder_clearance_mm;
    positive("reach plus holder clearance", needed)?;
    let stickout_mm = request
        .max_stickout_mm
        .map_or(needed.ceil(), |limit| needed.ceil().min(limit));
    tool.stickout_mm = stickout_mm;
    let ratio = stickout_mm / tool.diameter_mm;
    positive("stickout_ratio", ratio)?;
    let compliance = Cantilever::new(&tool).compliance(0.0) / (modulus * 1000.0);
    positive("deflection_mm_per_n", compliance)?;
    let force = request.max_deflection_mm / compliance;
    positive("max_radial_force_n", force)?;

    let blocker = (stickout_mm < needed).then(|| {
        format!(
            "Unreachable with this stickout. The cut and holder clearance need {needed:.3} mm, and the maximum stickout is {stickout_mm:.3} mm."
        )
    });
    let mut stickout_text = format!(
        "{:.3} mm of reach plus {:.3} mm of holder clearance rounds up to {:.3} mm of stickout.",
        request.required_reach_mm,
        request.holder_clearance_mm,
        needed.ceil()
    );
    if stickout_mm < needed.ceil() {
        stickout_text.push_str(&format!(" The stickout cap sets {stickout_mm:.3} mm."));
    }
    if let Some(reason) = &blocker {
        stickout_text.push(' ');
        stickout_text.push_str(reason);
    }
    let (stickout_severity, ratio_note) = if ratio > 6.0 {
        (
            StickoutSeverity::Warning,
            " Warning. Above six cutter diameters, expect more bending and check for chatter.",
        )
    } else if ratio > 4.0 {
        (
            StickoutSeverity::Note,
            " Stickout exceeds four cutter diameters, which increases bending under load.",
        )
    } else {
        (StickoutSeverity::None, "")
    };

    Ok(ReachPlan {
        stickout_mm,
        max_radial_force_n: force,
        deflection_mm_per_n: compliance,
        stickout_ratio: ratio,
        stickout_severity,
        blocker,
        explanations: vec![
            explanation(
                "stickout_mm",
                stickout_mm,
                "mm",
                LimitKind::StockOrGeometry,
                stickout_text,
                REACH_SOURCE,
            ),
            explanation(
                "max_radial_force_n",
                force,
                "N",
                LimitKind::ToolDeflection,
                format!(
                    "{force:.3} N at the tip produces the requested {:.6} mm bend limit at {stickout_mm:.3} mm of stickout.",
                    request.max_deflection_mm
                ),
                BEAM_SOURCE,
            ),
            explanation(
                "deflection_mm_per_n",
                compliance,
                "mm/N",
                LimitKind::ToolDeflection,
                format!(
                    "Each newton applied at the cutter tip produces {compliance:.6e} mm of tool bending with the holder treated as rigid."
                ),
                BEAM_SOURCE,
            ),
            explanation(
                "stickout_ratio",
                ratio,
                "×D",
                LimitKind::StockOrGeometry,
                format!(
                    "{stickout_mm:.3} mm of stickout on a {:.3} mm cutter is {ratio:.2} times its diameter.{ratio_note}",
                    tool.diameter_mm
                ),
                REACH_SOURCE,
            ),
        ],
    })
}

pub fn deflection_at_force(
    request: &DeflectionAtForceRequest,
) -> Result<ForceDeflection, FeedsError> {
    request.plan.deflection_at_force(request.radial_force_n)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngagementRequest {
    pub request: RecommendationRequest,
    pub doc_mm: f64,
    pub surface_speed_m_min: f64,
    pub chipload_mm: f64,
    pub max_deflection_mm: f64,
    /// Defaults to the cutter diameter. A larger value is capped at the diameter.
    #[serde(default)]
    pub max_woc_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngagementPlan {
    pub max_woc_mm: f64,
    pub doc_mm: f64,
    pub peak_force_n: f64,
    pub max_peak_force_n: f64,
    pub deflection_mm: f64,
    pub explanations: Vec<Explanation>,
}

/// Find the largest width at the supplied axial depth within the deflection
/// limit. This uses the evaluator's peak resultant force at half the axial depth
/// and includes the machine profile's holder compliance.
pub fn deflection_limited_engagement(
    input: &EngagementRequest,
) -> Result<EngagementPlan, FeedsError> {
    positive("doc_mm", input.doc_mm)?;
    positive("surface_speed_m_min", input.surface_speed_m_min)?;
    positive("chipload_mm", input.chipload_mm)?;
    positive("max_deflection_mm", input.max_deflection_mm)?;
    if let Some(maximum) = input.max_woc_mm {
        positive("max_woc_mm", maximum)?;
    }

    let profiles = &input.request.profiles;
    let tool = &profiles.tool;
    if profiles.family.geometry == "drill" {
        return Err(FeedsError::new(
            "deflection-limited engagement requires a milling cutter",
        ));
    }
    let max_doc = tool
        .flute_length_mm
        .map_or(tool.stickout_mm, |length| length.min(tool.stickout_mm));
    if input.doc_mm > max_doc {
        return Err(FeedsError::new(format!(
            "doc_mm exceeds the {:.3} mm limit from flute length and stickout",
            max_doc
        )));
    }
    let upper = input
        .max_woc_mm
        .unwrap_or(tool.diameter_mm)
        .min(tool.diameter_mm);
    let point = CutPoint {
        doc_mm: input.doc_mm,
        woc_mm: upper,
        chipload_mm: input.chipload_mm,
        surface_speed_m_min: input.surface_speed_m_min,
    };
    let mut search = WidthSearch {
        evaluator: Evaluator::new(&input.request),
        point,
        exponent: profiles.material.chip_thickness_exponent,
        limit: input.max_deflection_mm,
        width_tolerance: tool.diameter_mm * RELATIVE_WIDTH_TOLERANCE,
    };
    let selected = search.find_width()?;
    let at_geometry_limit = selected.woc_mm == upper;
    let peak = selected.peak_cutting_force_n;
    let deflection = selected.deflection_mm;
    let max_force = input.max_deflection_mm
        / (Cantilever::new(tool).compliance(input.doc_mm / 2.0)
            / (tool_modulus_gpa(tool) * 1000.0)
            + profiles.machine.holder_compliance_um_per_n / 1000.0);
    positive("max_peak_force_n", max_force)?;
    let width = selected.woc_mm;
    let width_hint = if at_geometry_limit {
        format!("The width ceiling is {width:.6} mm. At that width the modeled bend is {deflection:.6} mm, within the {:.6} mm limit.", input.max_deflection_mm)
    } else {
        format!("At {:.3} mm depth the deflection limit of {:.6} mm allows {width:.6} mm of width. The modeled bend there is {deflection:.6} mm.", input.doc_mm, input.max_deflection_mm)
    };

    Ok(EngagementPlan {
        max_woc_mm: width,
        doc_mm: input.doc_mm,
        peak_force_n: peak,
        max_peak_force_n: max_force,
        deflection_mm: deflection,
        explanations: vec![
            explanation(
                "max_woc_mm",
                width,
                "mm",
                if at_geometry_limit { LimitKind::StockOrGeometry } else { LimitKind::ToolDeflection },
                width_hint,
                CUT_SOURCE,
            ),
            explanation(
                "doc_mm",
                input.doc_mm,
                "mm",
                LimitKind::StockOrGeometry,
                format!("The width was solved at the requested {:.3} mm axial depth.", input.doc_mm),
                "requested axial depth",
            ),
            explanation(
                "peak_force_n",
                peak,
                "N",
                LimitKind::CuttingForce,
                format!(
                    "The modeled peak transverse load is {peak:.3} N at {width:.6} mm of width and {:.3} mm of depth.",
                    input.doc_mm
                ),
                CUT_SOURCE,
            ),
            explanation(
                "max_peak_force_n",
                max_force,
                "N",
                LimitKind::ToolDeflection,
                format!(
                    "{max_force:.3} N at the center of the cut produces the {:.6} mm bend limit, including holder compliance.",
                    input.max_deflection_mm
                ),
                CUT_SOURCE,
            ),
            explanation(
                "deflection_mm",
                deflection,
                "mm",
                LimitKind::CuttingForce,
                format!("The {peak:.3} N peak load bends the cutter and holder by {deflection:.6} mm."),
                CUT_SOURCE,
            ),
        ],
    })
}

struct WidthSearch<'a> {
    evaluator: Evaluator<'a>,
    point: CutPoint,
    exponent: f64,
    limit: f64,
    width_tolerance: f64,
}

impl WidthSearch<'_> {
    fn evaluate(&mut self, width: f64) -> Result<CutResult, FeedsError> {
        let point = CutPoint {
            woc_mm: width,
            ..self.point
        };
        let result = self.evaluator.evaluate(point, true);
        if result.feed_diagnostics.is_none() {
            return Err(FeedsError::new(format!(
                "could not model engagement: {}",
                result
                    .violations
                    .keys()
                    .next()
                    .map_or("unknown error", String::as_str)
            )));
        }
        Ok(result)
    }

    fn find_width(&mut self) -> Result<CutResult, FeedsError> {
        let top = self.evaluate(self.point.woc_mm)?;
        if top.deflection_mm <= self.limit {
            return Ok(top);
        }
        // Width zero is air. Start well below the resolution of the search,
        // while keeping the contact angle distinguishable from zero.
        let bottom = self.evaluate((self.width_tolerance / 1024.0).min(top.woc_mm))?;
        self.find_in_interval(bottom, top)?.ok_or_else(|| {
            FeedsError::new(
                "no positive width could be modeled within the requested deflection limit",
            )
        })
    }

    fn find_in_interval(
        &mut self,
        bottom: CutResult,
        top: CutResult,
    ) -> Result<Option<CutResult>, FeedsError> {
        if top.deflection_mm <= self.limit {
            return Ok(Some(top));
        }
        if top.woc_mm - bottom.woc_mm <= self.width_tolerance {
            return Ok((bottom.deflection_mm <= self.limit).then_some(bottom));
        }
        if !self.interval_could_fit(&bottom, &top) {
            return Ok(None);
        }
        let middle = self.evaluate(bottom.woc_mm + (top.woc_mm - bottom.woc_mm) / 2.0)?;
        if let Some(selected) = self.find_in_interval(middle.clone(), top)? {
            return Ok(Some(selected));
        }
        self.find_in_interval(bottom, middle)
    }

    fn interval_could_fit(&self, bottom: &CutResult, top: &CutResult) -> bool {
        if bottom.deflection_mm <= self.limit {
            return true;
        }
        // At fixed DOC the unscaled peak load cannot decrease: increasing
        // immersion adds nonnegative tooth contributions. Under compensation
        // (phi < pi/2), shift the old peak phase by the added angle. A tooth
        // at distance d from entry contributes sin(phi-d)/sin(phi), which
        // increases with phi. This argument applies at each helical slice.
        // Beyond full contact, MRR grows while the contact geometry is fixed.
        // The energy correction can still fall, so bound it over the interval.
        let mean = |result: &CutResult| {
            result
                .feed_diagnostics
                .as_ref()
                .and_then(|d| d.mean_chip_thickness_mm)
                .unwrap_or(0.0)
        };
        // (1-cos(phi))/phi reaches its maximum at tan(phi/2) = phi.
        // Compensation substitutes tan(phi/2)/phi below pi/2, also increasing.
        const PEAK_ANGLE: f64 = 2.331_122_370_414_423;
        let upper_mean = if bottom.tool_engagement_angle_deg.to_radians() < PEAK_ANGLE
            && PEAK_ANGLE < top.tool_engagement_angle_deg.to_radians()
        {
            self.point.chipload_mm * chipwise_trig::sin(PEAK_ANGLE)
        } else {
            mean(top).max(mean(bottom))
        };
        let min_factor = chip_thickness_power_factor(upper_mean, self.exponent);
        let bottom_factor = chip_thickness_power_factor(mean(bottom), self.exponent);
        let lower_bound = bottom.deflection_mm * (min_factor / bottom_factor);
        lower_bound <= self.limit
    }
}

fn explanation(
    field: &str,
    value: f64,
    unit: &str,
    limited_by: LimitKind,
    text: String,
    source: &str,
) -> Explanation {
    Explanation {
        field: field.into(),
        value,
        unit: unit.into(),
        limited_by,
        text,
        source: source.into(),
    }
}

fn positive(name: &str, value: f64) -> Result<(), FeedsError> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(FeedsError::new(format!(
            "{name} must be finite and positive"
        )))
    }
}

fn nonnegative(name: &str, value: f64) -> Result<(), FeedsError> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(FeedsError::new(format!(
            "{name} must be finite and nonnegative"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_cut;
    use serde_json::{json, Value};

    fn tool() -> ToolProfile {
        serde_json::from_value(json!({
            "name": "6 mm endmill",
            "tool_material": "carbide",
            "diameter_mm": 6.0,
            "flutes": 3,
            "stickout_mm": 30.0,
            "flute_length_mm": 7.0,
            "shank_diameter_mm": 10.0
        }))
        .unwrap()
    }

    #[test]
    fn stepped_cantilever_matches_hand_calculated_tip_deflection() {
        let plan = reach_plan(&ReachRequest {
            tool: tool(),
            required_reach_mm: 16.2,
            holder_clearance_mm: 3.0,
            max_deflection_mm: 0.025,
            max_stickout_mm: None,
        })
        .unwrap();
        // L=20, flute length=7, E=517000 N/mm²; I=pi*d^4/64.
        // C = ((20^3 - 7^3)/I_shank + 7^3/I_core)/(3 E), with d_core=4.8.
        assert_eq!(plan.stickout_mm, 20.0);
        assert_eq!(plan.stickout_severity, StickoutSeverity::None);
        assert!((plan.deflection_mm_per_n - 1.854406536653868e-5).abs() < 1e-15);
        assert!((plan.max_radial_force_n - 1348.1402004282488).abs() < 1e-9);
        let result = plan.deflection_at_force(100.0).unwrap();
        assert!((result.deflection_mm - 0.001854406536653868).abs() < 1e-12);
    }

    #[test]
    fn clearance_blocker_and_ratio_threshold_are_independent() {
        let mut input = ReachRequest {
            tool: tool(),
            required_reach_mm: 35.2,
            holder_clearance_mm: 3.0,
            max_deflection_mm: 0.025,
            max_stickout_mm: Some(27.0),
        };
        let blocked = reach_plan(&input).unwrap();
        assert_eq!(blocked.stickout_mm, 27.0);
        assert_eq!(blocked.stickout_ratio, 4.5);
        assert_eq!(blocked.stickout_severity, StickoutSeverity::Note);
        assert!(blocked.blocker.unwrap().contains("38.200 mm"));

        input.max_stickout_mm = Some(38.5);
        let reachable = reach_plan(&input).unwrap();
        assert_eq!(reachable.stickout_mm, 38.5);
        assert_eq!(reachable.stickout_severity, StickoutSeverity::Warning);
        assert!(reachable.blocker.is_none());
    }

    #[test]
    fn engagement_matches_the_engine_at_the_deflection_boundary() {
        let mut input = engagement_input(2.0);
        input.request.profiles.machine.holder_compliance_um_per_n = 0.02;
        input.max_deflection_mm = evaluate_width(&input, 1.0).deflection_mm;
        let selected = deflection_limited_engagement(&input).unwrap();
        assert!(selected.max_woc_mm >= 1.0 - 1e-8);
        assert!(selected.max_woc_mm < 2.0);
        let verified = evaluate_width(&input, selected.max_woc_mm);
        assert_eq!(verified.deflection_mm, selected.deflection_mm);
        assert_eq!(verified.peak_cutting_force_n, selected.peak_force_n);
        assert!(selected.deflection_mm <= input.max_deflection_mm);
        assert!(selected.peak_force_n <= selected.max_peak_force_n * (1.0 + 1e-12));
        assert!(
            evaluate_width(&input, selected.max_woc_mm + 1e-6).deflection_mm
                > input.max_deflection_mm
        );
    }

    #[test]
    fn engagement_finds_a_feasible_island_between_two_infeasible_widths() {
        // One straight tooth with radial compensation has constant unscaled peak.
        // Its mean chip varies as (1-cos(phi))/phi beyond half immersion. This
        // peaks around 0.84D, so the energy correction makes a load valley.
        let diameter = 6.35;
        let mut input = engagement_input(diameter);
        input.request.profiles.tool.flutes = 1;
        input.request.profiles.tool.helix_angle_deg = 0.0;
        input.request.constraints.radial_chip_thinning = Some(true);
        input.chipload_mm = 0.1;
        // A narrow valley wholly inside the former 133.5°..134.5° lookup bin.
        let expected = diameter * (1.0 - chipwise_trig::cos(133.60_f64.to_radians())) / 2.0;
        input.max_deflection_mm = evaluate_width(&input, expected).deflection_mm;
        for fraction in [0.5, 1.0] {
            assert!(
                evaluate_width(&input, diameter * fraction).deflection_mm > input.max_deflection_mm
            );
        }
        let selected = deflection_limited_engagement(&input).unwrap();
        assert!((expected - selected.max_woc_mm).abs() < 1e-8);
        assert!(selected.deflection_mm <= input.max_deflection_mm);
    }

    fn engagement_input(max_woc_mm: f64) -> EngagementRequest {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
        ))
        .unwrap();
        EngagementRequest {
            request: serde_json::from_value(fixture["cases"][0]["input"]["request"].clone())
                .unwrap(),
            doc_mm: 3.0,
            surface_speed_m_min: 60.0,
            chipload_mm: 0.03,
            max_deflection_mm: 0.025,
            max_woc_mm: Some(max_woc_mm),
        }
    }

    fn evaluate_width(input: &EngagementRequest, width: f64) -> CutResult {
        evaluate_cut(
            &input.request,
            &CutPoint {
                doc_mm: input.doc_mm,
                woc_mm: width,
                surface_speed_m_min: input.surface_speed_m_min,
                chipload_mm: input.chipload_mm,
            },
        )
    }
}
