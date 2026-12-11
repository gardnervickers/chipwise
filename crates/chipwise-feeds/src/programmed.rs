//! Recheck a steady cut at fixed machine commands using the same mechanics as search.
use crate::{engine::Evaluator, CutResult, RecommendationRequest};

/// A programmed steady cut. Use a separate command for each orbit when its
/// radius, feed reference or axial pitch changes.
#[derive(Clone, Copy, Debug)]
pub struct ProgrammedCut {
    pub doc_mm: f64,
    pub woc_mm: f64,
    pub rpm: f64,
    /// Actual programmed tool-center feed.
    pub feed_mm_min: f64,
    /// Ratio of tool-center path feed to contour feed, 1 for linear motion.
    pub contour_to_center: f64,
}

/// The returned feed and chip statistics use the cutting contour reference.
/// The machine feed limit and acceleration readout use tool-center feed.
/// Recommendation-range excursions remain in `violations` for diagnosis.
/// Use `command_status` to check independently of those search bounds.
pub fn evaluate_programmed_cut(request: &RecommendationRequest, cut: ProgrammedCut) -> CutResult {
    Evaluator::new(request).programmed(cut)
}

/// Status against modeled limits, independent of the four search ranges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStatus {
    Unmodeled,
    WithinLimits,
    ExceedsLimits,
}

impl CutResult {
    /// Named constraint excesses other than excursions outside search bounds.
    pub fn command_violations(&self) -> impl Iterator<Item = (&str, f64)> {
        self.violations
            .iter()
            .filter_map(|(name, &excess)| match name.as_str() {
                "doc_mm_min"
                | "doc_mm_max"
                | "woc_mm_min"
                | "woc_mm_max"
                | "surface_speed_m_min_min"
                | "surface_speed_m_min_max"
                | "chipload_mm_min"
                | "chipload_mm_max" => None,
                _ => Some((name.as_str(), excess)),
            })
    }

    /// A successful evaluation can still exceed a machine or process limit.
    pub fn command_status(&self) -> CommandStatus {
        if !(self.rpm.is_finite()
            && self.rpm > 0.0
            && self.feed_mm_min.is_finite()
            && self.feed_mm_min > 0.0)
        {
            CommandStatus::Unmodeled
        } else if self.command_violations().next().is_some() {
            CommandStatus::ExceedsLimits
        } else {
            CommandStatus::WithinLimits
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str) -> RecommendationRequest {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
        ))
        .unwrap();
        let case = cases["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == name)
            .unwrap();
        serde_json::from_value(case["input"]["request"].clone()).unwrap()
    }

    #[test]
    fn programmed_contour_load_and_center_machine_limit_use_distinct_rates() {
        let mut request = request("flat-baseline");
        request.profiles.machine.max_feed_mm_min = 100.0;
        let command = ProgrammedCut {
            doc_mm: 1.0,
            woc_mm: 0.5,
            rpm: 2000.0,
            feed_mm_min: 90.0,
            contour_to_center: 0.5,
        };
        let cut = evaluate_programmed_cut(&request, command);
        assert_eq!(cut.feed_mm_min, 180.0);
        assert_eq!(cut.adjusted_chipload_mm, 0.03);
        assert_eq!(cut.constraint_utilization["feed"], 0.9);
        assert_eq!(cut.command_status(), CommandStatus::WithinLimits);
        request.constraints.radial_chip_thinning = Some(true);
        let compensated = evaluate_programmed_cut(&request, command);
        assert_eq!(compensated.feed_mm_min, cut.feed_mm_min);
        assert_eq!(compensated.power_kw, cut.power_kw);
        assert_ne!(compensated.chipload_mm, cut.chipload_mm);
        let too_fast = evaluate_programmed_cut(
            &request,
            ProgrammedCut {
                feed_mm_min: 110.0,
                ..command
            },
        );
        assert_eq!(too_fast.command_status(), CommandStatus::ExceedsLimits);
        assert!(too_fast.violations.contains_key("feed_max"));
        let invalid = evaluate_programmed_cut(
            &request,
            ProgrammedCut {
                contour_to_center: 0.0,
                ..command
            },
        );
        assert_eq!(invalid.command_status(), CommandStatus::Unmodeled);
    }

    #[test]
    fn programmed_drill_uses_advance_per_revolution() {
        let request = request("geometry-drill");
        let cut = evaluate_programmed_cut(
            &request,
            ProgrammedCut {
                doc_mm: 1.0,
                woc_mm: request.profiles.tool.diameter_mm,
                rpm: 1000.0,
                feed_mm_min: 120.0,
                contour_to_center: 1.0,
            },
        );
        assert_eq!(cut.chipload_mm, 0.12);
        assert_eq!(cut.feed_diagnostics.unwrap().feed_per_revolution_mm, 0.12);
    }
}
