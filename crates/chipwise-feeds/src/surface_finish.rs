//! Geometric roughness from rounded cutter marks and a finish feed cap.
use crate::drill_feeds::python_g as number;
use crate::engine::evaluate_cut;
use crate::explain::{explain_evaluated_cut, Explanation, LimitKind};
use crate::models::{CutPoint, CutResult, FeedsError, RecommendationRequest};
use serde::{Deserialize, Serialize};

const RA_COEFFICIENT: f64 = 0.032;
const MICROMETRES_PER_MM: f64 = 1000.0;
const DEFAULT_REAL_WORLD_FACTOR: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishSurface {
    Floor,
    Wall,
    Freeform,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaToolGeometry {
    pub diameter_mm: f64,
    pub flutes: i32,
    #[serde(default)]
    pub corner_radius_mm: Option<f64>,
    #[serde(default)]
    pub ballnose: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaRequest {
    pub target_ra_um: f64,
    pub tool: RaToolGeometry,
    pub surface: FinishSurface,
    #[serde(default)]
    pub real_world_factor: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaPredictionRequest {
    pub tool: RaToolGeometry,
    pub surface: FinishSurface,
    #[serde(default)]
    pub real_world_factor: Option<f64>,
    #[serde(default)]
    pub stepover_mm: Option<f64>,
    #[serde(default)]
    pub feed_per_tooth_mm: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaLimit {
    Scallop,
    FeedMarks,
    Both,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaPrediction {
    pub predicted_scallop_height_mm: Option<f64>,
    pub predicted_scallop_ra_um: Option<f64>,
    pub predicted_feed_mark_height_mm: Option<f64>,
    pub predicted_feed_mark_ra_um: Option<f64>,
    pub predicted_ra_um: f64,
    pub limited_by: RaLimit,
    pub explanations: Vec<Explanation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaResult {
    pub stepover_mm: Option<f64>,
    pub max_feed_per_tooth_mm: f64,
    #[serde(flatten)]
    pub prediction: RaPrediction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaClampRequest {
    pub request: RecommendationRequest,
    pub result: CutResult,
    pub max_feed_per_tooth_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaClampResult {
    pub result: CutResult,
    pub clamped: bool,
    pub explanations: Vec<Explanation>,
}

#[derive(Clone, Copy)]
struct FinishModel {
    scallop_radius_mm: Option<f64>,
    feed_radius_mm: f64,
    factor: f64,
    surface: FinishSurface,
}

impl FinishModel {
    fn new(
        tool: &RaToolGeometry,
        surface: FinishSurface,
        real_world_factor: Option<f64>,
    ) -> Result<Self, FeedsError> {
        positive("diameter_mm", tool.diameter_mm)?;
        if tool.flutes <= 0 {
            return Err(FeedsError::new("flutes must be positive"));
        }
        let cutter_radius = tool.diameter_mm / 2.0;
        positive("cutter radius", cutter_radius)?;
        let corner_radius = tool.corner_radius_mm.unwrap_or(0.0);
        if !corner_radius.is_finite() || !(0.0..=cutter_radius).contains(&corner_radius) {
            return Err(FeedsError::new(
                "corner_radius_mm must be finite and between zero and the cutter radius",
            ));
        }
        let rounded_radius = if tool.ballnose {
            Some(cutter_radius)
        } else {
            (corner_radius > 0.0).then_some(corner_radius)
        };
        let scallop_radius_mm = match surface {
            FinishSurface::Floor => rounded_radius,
            FinishSurface::Wall => None,
            FinishSurface::Freeform => Some(rounded_radius.ok_or_else(|| {
                FeedsError::new("freeform finish requires a ballnose or a positive corner radius")
            })?),
        };
        let factor = real_world_factor.unwrap_or(DEFAULT_REAL_WORLD_FACTOR);
        if !factor.is_finite() || factor < 1.0 {
            return Err(FeedsError::new(
                "real_world_factor must be finite and at least 1",
            ));
        }
        Ok(Self {
            scallop_radius_mm,
            feed_radius_mm: scallop_radius_mm.unwrap_or(cutter_radius),
            factor,
            surface,
        })
    }

    fn maximum_spacing(self, target_um: f64, radius_mm: f64) -> Result<f64, FeedsError> {
        let spacing =
            (target_um / self.factor / (MICROMETRES_PER_MM * RA_COEFFICIENT) * radius_mm).sqrt();
        positive("Ra-limited spacing", spacing)?;
        Ok(spacing)
    }

    fn predict(
        self,
        stepover_mm: Option<f64>,
        feed_per_tooth_mm: Option<f64>,
    ) -> Result<RaPrediction, FeedsError> {
        let scallop = stepover_mm
            .zip(self.scallop_radius_mm)
            .map(|(spacing, radius)| self.mark(spacing, radius))
            .transpose()?;
        let feed = feed_per_tooth_mm
            .map(|spacing| self.mark(spacing, self.feed_radius_mm))
            .transpose()?;
        let (predicted_ra_um, limited_by) = match (scallop, feed) {
            (Some(a), Some(b)) if a.ra_um == b.ra_um => (a.ra_um, RaLimit::Both),
            (Some(a), Some(b)) if b.ra_um > a.ra_um => (b.ra_um, RaLimit::FeedMarks),
            (Some(a), _) => (a.ra_um, RaLimit::Scallop),
            (None, Some(b)) => (b.ra_um, RaLimit::FeedMarks),
            _ => {
                return Err(FeedsError::new(
                    "supply a stepover for rounded contact or a feed per tooth",
                ))
            }
        };

        let mut explanations = vec![explanation(
            "real_world_factor",
            self.factor,
            "×",
            format!(
                "Multiply geometric Ra by {} to allow for runout and deflection.",
                number(self.factor)
            ),
        )];
        if let Some(((mark, spacing), radius)) =
            scallop.zip(stepover_mm).zip(self.scallop_radius_mm)
        {
            add_mark_explanations(&mut explanations, "scallop", mark, spacing, radius);
        }
        if let Some((mark, spacing)) = feed.zip(feed_per_tooth_mm) {
            add_mark_explanations(
                &mut explanations,
                "feed_mark",
                mark,
                spacing,
                self.feed_radius_mm,
            );
        }
        let controlling_mark = match (limited_by, self.scallop_radius_mm, self.surface) {
            (RaLimit::Scallop, _, _) => "Scallops across adjacent passes govern.",
            (RaLimit::FeedMarks, None, FinishSurface::Floor) => {
                "Overlapping sweeps of a flat floor leave no geometric stepover cusp. Feed marks govern."
            }
            (RaLimit::FeedMarks, None, FinishSurface::Wall) => {
                "Overlapping wall passes with the straight flank leave no geometric stepover cusp. Feed marks govern."
            }
            (RaLimit::FeedMarks, _, _) => "Feed marks along the cut govern.",
            (RaLimit::Both, _, _) => "Scallops and feed marks reach the same estimate.",
        };
        explanations.push(explanation(
            "predicted_ra_um",
            predicted_ra_um,
            "µm",
            format!(
                "{controlling_mark} Estimated Ra is {} µm.",
                number(predicted_ra_um)
            ),
        ));
        Ok(RaPrediction {
            predicted_scallop_height_mm: scallop.map(|m| m.height_mm),
            predicted_scallop_ra_um: scallop.map(|m| m.ra_um),
            predicted_feed_mark_height_mm: feed.map(|m| m.height_mm),
            predicted_feed_mark_ra_um: feed.map(|m| m.ra_um),
            predicted_ra_um,
            limited_by,
            explanations,
        })
    }

    fn mark(self, spacing_mm: f64, radius_mm: f64) -> Result<Mark, FeedsError> {
        let height_mm = (spacing_mm / radius_mm) * (spacing_mm / 8.0);
        let ra_um = height_mm * (MICROMETRES_PER_MM * 8.0 * RA_COEFFICIENT) * self.factor;
        if !height_mm.is_finite() || !ra_um.is_finite() {
            return Err(FeedsError::new(
                "predicted roughness exceeds the finite numeric range",
            ));
        }
        Ok(Mark { height_mm, ra_um })
    }
}

#[derive(Clone, Copy)]
struct Mark {
    height_mm: f64,
    ra_um: f64,
}

/// Suggest stepover and feed per tooth from a small-cusp approximation. The
/// predicted finish is the larger of the cross-pass and along-pass estimates.
pub fn stepover_for_ra(request: &RaRequest) -> Result<RaResult, FeedsError> {
    spacing_for_ra(request, true)
}

/// Limit the feed marks on a planar finish while its tool sweeps overlap.
pub fn feed_per_tooth_for_ra(request: &RaRequest) -> Result<RaResult, FeedsError> {
    spacing_for_ra(request, false)
}

fn spacing_for_ra(request: &RaRequest, cross_pass: bool) -> Result<RaResult, FeedsError> {
    positive("target_ra_um", request.target_ra_um)?;
    let mut model = FinishModel::new(&request.tool, request.surface, request.real_world_factor)?;
    if !cross_pass {
        model.scallop_radius_mm = None;
    }
    let stepover_mm = model
        .scallop_radius_mm
        .map(|radius| model.maximum_spacing(request.target_ra_um, radius))
        .transpose()?;
    let max_feed_per_tooth_mm =
        model.maximum_spacing(request.target_ra_um, model.feed_radius_mm)?;
    let mut prediction = model.predict(stepover_mm, Some(max_feed_per_tooth_mm))?;
    if let Some(spacing) = stepover_mm {
        prediction.explanations.push(explanation(
            "stepover_mm",
            spacing,
            "mm",
            format!(
                "A stepover of {} mm reaches the {} µm Ra target across adjacent passes.",
                number(spacing),
                number(request.target_ra_um)
            ),
        ));
    }
    prediction.explanations.push(explanation(
        "max_feed_per_tooth_mm",
        max_feed_per_tooth_mm,
        "mm/tooth",
        format!(
            "Feed up to {} mm per tooth to reach the {} µm Ra target along the cut. Multiply by rpm and {} flutes to get the feed in mm/min.",
            number(max_feed_per_tooth_mm),
            number(request.target_ra_um),
            request.tool.flutes
        ),
    ));
    Ok(RaResult {
        stepover_mm,
        max_feed_per_tooth_mm,
        prediction,
    })
}

/// Predict the roughness due to the supplied spacing along or across passes.
pub fn ra_for_stepover(request: &RaPredictionRequest) -> Result<RaPrediction, FeedsError> {
    for (name, spacing) in [
        ("stepover_mm", request.stepover_mm),
        ("feed_per_tooth_mm", request.feed_per_tooth_mm),
    ] {
        if spacing.is_some_and(|value| !value.is_finite() || value < 0.0) {
            return Err(FeedsError::new(format!(
                "{name} must be finite and nonnegative"
            )));
        }
    }
    FinishModel::new(&request.tool, request.surface, request.real_world_factor)?
        .predict(request.stepover_mm, request.feed_per_tooth_mm)
}

/// Retain the cut's RPM and engagement. Re-evaluate the lower chipload through
/// the same engine so the returned feed, power and force diagnostics agree.
pub fn clamp_cut_for_ra(input: &RaClampRequest) -> Result<RaClampResult, FeedsError> {
    positive("max_feed_per_tooth_mm", input.max_feed_per_tooth_mm)?;
    let tool = &input.request.profiles.tool;
    if input.request.profiles.family.geometry == "drill" || tool.flutes <= 0 {
        return Err(FeedsError::new("Ra feed clamping requires a milling cut"));
    }
    let cut = &input.result;
    positive("cut rpm", cut.rpm)?;
    positive("cut feed", cut.feed_mm_min)?;
    let scale = cut.rpm * f64::from(tool.flutes);
    positive("tooth passes per minute", scale)?;
    let original_fz = cut.feed_mm_min / scale;
    positive("cut feed per tooth", original_fz)?;
    let clamped = original_fz > input.max_feed_per_tooth_mm;
    let result = if clamped {
        // The engine divides chipload by its geometry-dependent correction to
        // get commanded fz. Retain the engagement so this correction is fixed.
        let mut point = CutPoint {
            surface_speed_m_min: cut.surface_speed_m_min,
            chipload_mm: cut.chipload_mm * (input.max_feed_per_tooth_mm / original_fz),
            woc_mm: cut.woc_mm,
            doc_mm: cut.doc_mm,
        };
        let mut evaluated = evaluate_cut(&input.request, &point);
        let fz = evaluated_fz(&evaluated)?;
        if !approximately_equal(evaluated.rpm, cut.rpm)
            || !approximately_equal(fz, input.max_feed_per_tooth_mm)
        {
            return Err(FeedsError::new(
                "the cut and the recommendation request must come from the same milling calculation",
            ));
        }
        if fz > input.max_feed_per_tooth_mm {
            // Bias the second evaluation below the cap to absorb rounding in
            // the engine's chipload-to-feed conversion.
            point.chipload_mm *= input.max_feed_per_tooth_mm / fz * (1.0 - 8.0 * f64::EPSILON);
            evaluated = evaluate_cut(&input.request, &point);
            if evaluated_fz(&evaluated)? > input.max_feed_per_tooth_mm {
                return Err(FeedsError::new(
                    "could not represent a cut within the Ra feed cap",
                ));
            }
        }
        evaluated
    } else {
        cut.clone()
    };
    let fz = result.feed_mm_min / scale;
    let explanation_text = if clamped {
        format!(
            "Lowered feed from {} to {} mm/min to hold the finish cap of {} mm/tooth at {} rpm.",
            number(cut.feed_mm_min),
            number(result.feed_mm_min),
            number(input.max_feed_per_tooth_mm),
            number(result.rpm)
        )
    } else {
        format!(
            "Feed of {} mm/min already stays within the finish cap of {} mm/tooth.",
            number(result.feed_mm_min),
            number(input.max_feed_per_tooth_mm)
        )
    };
    let mut explanations = vec![
        explanation(
            "feed_mm_min",
            result.feed_mm_min,
            "mm/min",
            explanation_text,
        ),
        explanation(
            "feed_per_tooth_mm",
            fz,
            "mm/tooth",
            format!(
                "Feed of {} mm/min divided by {} rpm and {} flutes gives {} mm/tooth.",
                number(result.feed_mm_min),
                number(result.rpm),
                tool.flutes,
                number(fz)
            ),
        ),
    ];
    if result.violations.contains_key("chipload_mm_min") {
        let minimum = input.request.constraints.chipload_mm.minimum;
        explanations.push(Explanation {
            field: "chipload_mm".into(),
            value: result.chipload_mm,
            unit: "mm/tooth".into(),
            limited_by: LimitKind::RaTarget,
            text: format!(
                "The finish cap gives a chipload of {} mm, below the cutting range minimum of {} mm. The finish target and the cutting range conflict at this engagement.",
                number(result.chipload_mm),
                number(minimum)
            ),
            source: "cutting_range".into(),
        });
    }
    let readouts = explain_evaluated_cut(&result, &input.request)
        .into_iter()
        .filter(|readout| explanations.iter().all(|hint| hint.field != readout.field))
        .collect::<Vec<_>>();
    explanations.extend(readouts);
    Ok(RaClampResult {
        result,
        clamped,
        explanations,
    })
}

fn evaluated_fz(cut: &CutResult) -> Result<f64, FeedsError> {
    cut.feed_diagnostics
        .as_ref()
        .and_then(|d| d.feed_per_tooth_mm)
        .ok_or_else(|| FeedsError::new("the engine could not evaluate the finish-capped cut"))
}

fn approximately_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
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

fn explanation(field: &str, value: f64, unit: &str, text: String) -> Explanation {
    Explanation {
        field: field.into(),
        value,
        unit: unit.into(),
        limited_by: LimitKind::RaTarget,
        text,
        source: "geometric_finish_model".into(),
    }
}

fn add_mark_explanations(
    explanations: &mut Vec<Explanation>,
    mark_name: &str,
    mark: Mark,
    spacing_mm: f64,
    radius_mm: f64,
) {
    let label = mark_name.replace('_', " ");
    explanations.push(explanation(
        &format!("predicted_{mark_name}_height_mm"),
        mark.height_mm,
        "mm",
        format!(
            "Spacing of {} mm on a {} mm effective radius gives a {label} height of {} mm.",
            number(spacing_mm),
            number(radius_mm),
            number(mark.height_mm)
        ),
    ));
    explanations.push(explanation(
        &format!("predicted_{mark_name}_ra_um"),
        mark.ra_um,
        "µm",
        format!(
            "The geometric {label} and finish allowance factor give an estimated Ra of {} µm.",
            number(mark.ra_um)
        ),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ball() -> RaToolGeometry {
        RaToolGeometry {
            diameter_mm: 10.0,
            flutes: 2,
            corner_radius_mm: None,
            ballnose: true,
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-10, "{actual} != {expected}");
    }

    #[test]
    fn ball_scallop_target_inverts_the_same_geometry() {
        let request = RaRequest {
            target_ra_um: 0.8,
            tool: ball(),
            surface: FinishSurface::Freeform,
            real_world_factor: None,
        };
        let target = stepover_for_ra(&request).unwrap();
        close(target.stepover_mm.unwrap(), 0.288_675_134_594_812_9);
        close(target.max_feed_per_tooth_mm, target.stepover_mm.unwrap());
        close(
            target.prediction.predicted_scallop_height_mm.unwrap(),
            1.0 / 480.0,
        );
        close(target.prediction.predicted_ra_um, 0.8);
        assert_eq!(target.prediction.limited_by, RaLimit::Both);
        let inverse = ra_for_stepover(&RaPredictionRequest {
            tool: request.tool,
            surface: request.surface,
            real_world_factor: None,
            stepover_mm: Some(0.25),
            feed_per_tooth_mm: Some(0.125),
        })
        .unwrap();
        close(inverse.predicted_scallop_ra_um.unwrap(), 0.6);
        close(inverse.predicted_feed_mark_ra_um.unwrap(), 0.15);
        assert_eq!(inverse.limited_by, RaLimit::Scallop);
    }

    #[test]
    fn flat_floor_and_straight_flank_only_model_feed_marks() {
        let flat = RaToolGeometry {
            ballnose: false,
            ..ball()
        };
        for surface in [FinishSurface::Floor, FinishSurface::Wall] {
            let target = stepover_for_ra(&RaRequest {
                target_ra_um: 0.8,
                tool: flat.clone(),
                surface,
                real_world_factor: Some(1.0),
            })
            .unwrap();
            assert_eq!(target.stepover_mm, None);
            assert_eq!(target.prediction.predicted_scallop_height_mm, None);
            assert_eq!(target.prediction.limited_by, RaLimit::FeedMarks);
            close(target.max_feed_per_tooth_mm, 0.353_553_390_593_273_8);
        }
    }

    #[test]
    fn bullnose_uses_corner_radius_for_rounded_contact() {
        let prediction = ra_for_stepover(&RaPredictionRequest {
            tool: RaToolGeometry {
                corner_radius_mm: Some(2.0),
                ballnose: false,
                ..ball()
            },
            surface: FinishSurface::Floor,
            real_world_factor: Some(1.0),
            stepover_mm: Some(0.2),
            feed_per_tooth_mm: Some(0.3),
        })
        .unwrap();
        close(prediction.predicted_scallop_height_mm.unwrap(), 0.0025);
        close(prediction.predicted_scallop_ra_um.unwrap(), 0.64);
        close(prediction.predicted_ra_um, 1.44);
        assert_eq!(prediction.limited_by, RaLimit::FeedMarks);
    }

    #[test]
    fn ra_cut_clamp_recomputes_metrics_and_reports_a_chipload_conflict() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
        ))
        .unwrap();
        let case = fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == "radial-0.3-true")
            .unwrap();
        let request: RecommendationRequest =
            serde_json::from_value(case["input"]["request"].clone()).unwrap();
        let point = serde_json::from_value(case["input"]["point"].clone()).unwrap();
        let result = evaluate_cut(&request, &point);
        let fz = evaluated_fz(&result).unwrap();
        assert!(fz > result.chipload_mm);
        let input = RaClampRequest {
            request,
            result,
            max_feed_per_tooth_mm: fz / 10.0,
        };
        let clamped = clamp_cut_for_ra(&input).unwrap();
        close(evaluated_fz(&clamped.result).unwrap(), fz / 10.0);
        assert!(evaluated_fz(&clamped.result).unwrap() <= input.max_feed_per_tooth_mm);
        close(clamped.result.rpm, input.result.rpm);
        close(clamped.result.feed_mm_min, input.result.feed_mm_min / 10.0);
        assert!(clamped.clamped);
        assert!(clamped.result.power_kw < input.result.power_kw);
        assert!(!clamped.result.valid);
        assert!(clamped.result.violations.contains_key("chipload_mm_min"));
        assert!(clamped
            .explanations
            .iter()
            .any(|e| e.field == "chipload_mm"));
        let untouched = clamp_cut_for_ra(&RaClampRequest {
            max_feed_per_tooth_mm: fz * 2.0,
            ..input.clone()
        })
        .unwrap();
        assert!(!untouched.clamped);
        assert_eq!(untouched.result, input.result);
        let result = crate::dispatch_result("clamp_cut_for_ra", &json!(input)).unwrap();
        let decoded: RaClampResult = serde_json::from_value(result).unwrap();
        close(decoded.result.feed_mm_min, clamped.result.feed_mm_min);
        assert_eq!(decoded.explanations, clamped.explanations);
    }

    #[test]
    fn ra_dispatch_round_trips() {
        let request = json!({
            "tool": {"diameter_mm": 10, "flutes": 2, "ballnose": true},
            "surface": "freeform",
            "target_ra_um": 0.8
        });
        let target: RaResult =
            serde_json::from_value(crate::dispatch_result("stepover_for_ra", &request).unwrap())
                .unwrap();
        let request = json!({
            "tool": request["tool"],
            "surface": request["surface"],
            "stepover_mm": target.stepover_mm,
            "feed_per_tooth_mm": target.max_feed_per_tooth_mm
        });
        let prediction: RaPrediction =
            serde_json::from_value(crate::dispatch_result("ra_for_stepover", &request).unwrap())
                .unwrap();
        close(
            prediction.predicted_ra_um,
            target.prediction.predicted_ra_um,
        );
    }

    #[test]
    fn flat_stepover_alone_does_not_determine_roughness() {
        let input = RaPredictionRequest {
            tool: RaToolGeometry {
                ballnose: false,
                ..ball()
            },
            surface: FinishSurface::Floor,
            real_world_factor: None,
            stepover_mm: Some(4.0),
            feed_per_tooth_mm: None,
        };
        assert!(ra_for_stepover(&input).is_err());
        assert!(ra_for_stepover(&RaPredictionRequest {
            surface: FinishSurface::Freeform,
            ..input
        })
        .is_err());
    }
}
