//! Opt-in machining presets over the existing calculator policy.
use crate::calculator::{calculate_adjusted, resolve_adjusted_surface_speed, RangeAdjustment};
use crate::coolant::{coolant_for_cut, CoolantMode, CoolantNote};
use crate::explain::{explain_outcome, Explanation, LimitKind};
use crate::{
    calculate, resolve_defaults, CalculationOptions, CalculationOutcome, DefaultOptions,
    FeedsError, ProfileSnapshot, Range,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutIntent {
    Conservative,
    #[default]
    Normal,
    Aggressive,
}

impl CutIntent {
    fn label(self) -> &'static str {
        match self {
            Self::Conservative => "Conservative",
            Self::Normal => "Normal",
            Self::Aggressive => "Aggressive",
        }
    }

    fn source(self) -> String {
        format!("intent_presets.{}", self.label().to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntentAdjustment {
    pub options: CalculationOptions,
    /// Effective power cap as a fraction of rated spindle power. Apply to
    /// MachineProfile.power_scale when using these options outside this API.
    pub spindle_power_fraction: Option<f64>,
    pub changes: Vec<Explanation>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IntentRequest {
    pub intent: CutIntent,
    pub coolant: CoolantMode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntentOutcome {
    pub outcome: CalculationOutcome,
    pub explanations: Vec<Explanation>,
    pub notes: Vec<CoolantNote>,
}

#[derive(Deserialize)]
struct Preset {
    speed_window: Option<Range>,
    chipload_window: Option<Range>,
    engagement_window: Option<Range>,
    deflection_scale: f64,
    spindle_power_fraction: Option<f64>,
}

fn preset(intent: CutIntent) -> &'static Preset {
    static DATA: OnceLock<BTreeMap<CutIntent, Preset>> = OnceLock::new();
    &DATA.get_or_init(|| {
        serde_json::from_str(include_str!("tables/intent_presets.json"))
            .expect("bundled intent table")
    })[&intent]
}

/// A profiled cut's intent: the speed and chipload windows and the spindle
/// power cap of its preset. The profiled solver applies these to its own
/// resolved ranges, so Normal leaves a cut exactly as it was.
pub(crate) fn profiled_windows(intent: CutIntent) -> (Option<Range>, Option<Range>, Option<f64>) {
    let preset = preset(intent);
    (
        preset.speed_window,
        preset.chipload_window,
        preset.spindle_power_fraction,
    )
}

fn preset_windows(
    options: &CalculationOptions,
    intent: CutIntent,
) -> (Option<Range>, Option<Range>) {
    let preset = preset(intent);
    (
        options
            .surface_speed
            .is_none()
            .then_some(preset.speed_window)
            .flatten(),
        options
            .chipload
            .is_none()
            .then_some(preset.chipload_window)
            .flatten(),
    )
}

fn geometry_and_power(
    options: &CalculationOptions,
    profiles: &ProfileSnapshot,
    intent: CutIntent,
) -> Result<IntentAdjustment, FeedsError> {
    let mut adjustment = IntentAdjustment {
        options: options.clone(),
        spindle_power_fraction: None,
        changes: vec![],
    };
    if intent == CutIntent::Normal {
        return Ok(adjustment);
    }
    let preset = preset(intent);
    let strategy = profiles
        .strategy
        .as_ref()
        .ok_or_else(|| FeedsError::new("calculation requires an explicit strategy"))?;
    let strategy_limit = profiles.tool.max_deflection_mm * strategy.resolved_deflection_scale();
    let starting_limit = options.max_deflection_mm.unwrap_or(strategy_limit);
    if !starting_limit.is_finite() || starting_limit <= 0.0 {
        return Err(FeedsError::new(
            "max_deflection_mm must be finite and positive",
        ));
    }
    let cap = options
        .max_deflection_mm
        .unwrap_or(strategy_limit)
        .min(strategy_limit);
    let scaled = starting_limit * preset.deflection_scale;
    let limit = scaled.min(cap);
    adjustment.options.max_deflection_mm = Some(limit);
    adjustment.changes.push(Explanation {
        field: "max_deflection_mm".into(),
        value: limit,
        unit: "mm".into(),
        limited_by: LimitKind::IntentPreset,
        text: if limit < scaled {
            format!(
                "{} asks for {:.2} times the {:.4} mm deflection allowance. The {} caps it at {:.4} mm.",
                intent.label(),
                preset.deflection_scale,
                starting_limit,
                if options.max_deflection_mm.is_some_and(|user_limit| user_limit <= strategy_limit) {
                    "requested deflection limit"
                } else {
                    "strategy"
                },
                limit,
            )
        } else {
            format!(
                "{} scales the {:.4} mm deflection allowance by {:.2} to {:.4} mm.",
                intent.label(),
                starting_limit,
                preset.deflection_scale,
                limit,
            )
        },
        source: intent.source(),
    });

    if let Some(window) = preset.engagement_window {
        for (bounds, field, label) in [
            (&mut adjustment.options.doc_mm, "doc_mm", "depth of cut"),
            (&mut adjustment.options.woc_mm, "woc_mm", "width of cut"),
        ] {
            let adjusted = RangeAdjustment {
                window: Some(window),
                scale: 1.0,
            }
            .apply(*bounds);
            if adjusted != *bounds {
                *bounds = adjusted;
                adjustment.changes.extend(window_explanations(
                    intent,
                    window,
                    adjusted,
                    field,
                    label,
                    "mm",
                    "requested",
                ));
            }
        }
    }
    if let Some(fraction) = preset.spindle_power_fraction {
        if !profiles.machine.power_scale.is_finite() || profiles.machine.power_scale <= 0.0 {
            return Err(FeedsError::new(
                "machine.power_scale must be finite and positive",
            ));
        }
        let effective_fraction = profiles.machine.power_scale.min(fraction);
        adjustment.spindle_power_fraction = Some(effective_fraction);
        adjustment.changes.push(Explanation {
            field: "spindle_power_fraction".into(),
            value: effective_fraction,
            unit: "fraction".into(),
            limited_by: LimitKind::IntentPreset,
            text: format!(
                "{} caps power at {:.0}% of rated spindle power. The machine and preset allow {:.0}% and {:.0}% respectively.",
                intent.label(),
                effective_fraction * 100.0,
                profiles.machine.power_scale * 100.0,
                fraction * 100.0,
            ),
            source: intent.source(),
        });
    }
    Ok(adjustment)
}

fn window_explanations(
    intent: CutIntent,
    window: Range,
    range: Range,
    field: &str,
    label: &str,
    unit: &str,
    basis: &str,
) -> [Explanation; 2] {
    let portion = if window.minimum == 0.0 {
        format!("lower {:.0}%", window.maximum * 100.0)
    } else if window.maximum == 1.0 {
        format!("upper {:.0}%", (1.0 - window.minimum) * 100.0)
    } else {
        format!(
            "band from {:.0}% to {:.0}%",
            window.minimum * 100.0,
            window.maximum * 100.0
        )
    };
    let text = format!(
        "{} keeps {label} in the {portion} of the {basis} range ({:.4} to {:.4} {unit}).",
        intent.label(),
        range.minimum,
        range.maximum,
    );
    [("minimum", range.minimum), ("maximum", range.maximum)].map(|(bound, value)| Explanation {
        field: format!("{field}.{bound}"),
        value,
        unit: unit.into(),
        limited_by: LimitKind::IntentPreset,
        text: text.clone(),
        source: intent.source(),
    })
}

fn add_window_changes(
    changes: &mut Vec<Explanation>,
    profiles: &ProfileSnapshot,
    intent: CutIntent,
    speed: Option<(Range, Range)>,
    chip: Option<(Range, Range)>,
    basis: &str,
) {
    if let Some((window, range)) = speed {
        changes.extend(window_explanations(
            intent,
            window,
            range,
            "surface_speed",
            "surface speed",
            "m/min",
            basis,
        ));
    }
    if let Some((window, range)) = chip {
        let (label, unit) = if profiles.family.geometry == "drill" {
            ("feed per revolution", "mm/rev")
        } else {
            ("chipload", "mm/tooth")
        };
        changes.extend(window_explanations(
            intent, window, range, "chipload", label, unit, basis,
        ));
    }
}

/// Preview intent changes. Speed and chipload bounds here precede spindle
/// clipping and any depth-specific drill adjustments.
pub fn apply_intent(
    options: &CalculationOptions,
    profiles: &ProfileSnapshot,
    intent: CutIntent,
) -> Result<IntentAdjustment, FeedsError> {
    let mut adjustment = geometry_and_power(options, profiles, intent)?;
    if intent == CutIntent::Normal {
        return Ok(adjustment);
    }
    let defaults = resolve_defaults(
        profiles,
        &DefaultOptions {
            surface_speed: options.surface_speed,
            chipload: options.chipload,
        },
    )?;
    let (speed_window, chip_window) = preset_windows(options, intent);
    let speed = speed_window.map(|window| {
        let policy = RangeAdjustment {
            window: Some(window),
            scale: 1.0,
        };
        let source = resolve_adjusted_surface_speed(profiles, &defaults, None, policy).source;
        adjustment.options.surface_speed = Some(source);
        (window, source)
    });
    let chip = chip_window.map(|window| {
        let source = RangeAdjustment {
            window: Some(window),
            scale: 1.0,
        }
        .apply(defaults["chipload"].final_range);
        adjustment.options.chipload = Some(source);
        (window, source)
    });
    add_window_changes(
        &mut adjustment.changes,
        profiles,
        intent,
        speed,
        chip,
        "resolved material",
    );
    Ok(adjustment)
}

/// Calculate with intent and coolant as policy inputs. The default request
/// executes the existing calculator directly.
pub fn calculate_with_intent(
    profiles: &ProfileSnapshot,
    options: &CalculationOptions,
    request: IntentRequest,
) -> Result<IntentOutcome, FeedsError> {
    let IntentRequest { intent, coolant } = request;
    let (effect, notes) = coolant_for_cut(
        &profiles.material.name,
        &profiles.tool.tool_material,
        coolant,
    );
    let adjustment = geometry_and_power(options, profiles, intent)?;
    let mut explanations = adjustment.changes;
    let outcome = if intent == CutIntent::Normal && coolant == CoolantMode::Flood {
        calculate(profiles, options)?
    } else {
        let mut effective_profiles = profiles.clone();
        if let Some(cap) = adjustment.spindle_power_fraction {
            effective_profiles.machine.power_scale = cap;
        }
        let (speed_window, chip_window) = preset_windows(options, intent);
        let outcome = calculate_adjusted(
            &effective_profiles,
            &adjustment.options,
            RangeAdjustment {
                window: speed_window,
                scale: effect.speed_scale,
            },
            RangeAdjustment {
                window: chip_window,
                scale: effect.chipload_scale,
            },
        )?;
        add_window_changes(
            &mut explanations,
            profiles,
            intent,
            speed_window.map(|window| (window, outcome.defaults["surface_speed"].final_range)),
            chip_window.map(|window| (window, outcome.defaults["chipload"].final_range)),
            if effect.speed_scale != 1.0 || effect.chipload_scale != 1.0 {
                "coolant-adjusted material"
            } else {
                "resolved material"
            },
        );
        outcome
    };
    explanations.extend(effect.explanations);
    explanations.extend(explain_outcome(
        &outcome,
        profiles,
        options,
        Some(intent),
        Some(coolant),
    )?);
    Ok(IntentOutcome {
        outcome,
        explanations,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixtures() -> Value {
        serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-feeds/calculator.json"
        ))
        .expect("calculator fixtures")
    }

    fn fixture_input(id: &str) -> (ProfileSnapshot, CalculationOptions) {
        let fixtures = fixtures();
        let case = fixtures["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == id)
            .unwrap();
        (
            serde_json::from_value(case["input"]["profiles"].clone()).unwrap(),
            serde_json::from_value(case["input"]["options"].clone()).unwrap(),
        )
    }

    #[test]
    fn conservative_narrows_automatic_ranges_and_caps_power() {
        let (profiles, mut options) = fixture_input("calculate-profile");
        options.doc_mm = Range::new(1.0, 6.0).unwrap();
        options.woc_mm = Range::fixed(2.0);
        let normal = resolve_defaults(&profiles, &DefaultOptions::default()).unwrap();
        let adjustment = apply_intent(&options, &profiles, CutIntent::Conservative).unwrap();
        assert_eq!(adjustment.options.doc_mm, Range::new(1.0, 4.0).unwrap());
        assert_eq!(adjustment.options.woc_mm, options.woc_mm);
        let strategy = profiles.strategy.as_ref().unwrap();
        assert_eq!(
            adjustment.options.max_deflection_mm,
            Some(profiles.tool.max_deflection_mm * strategy.resolved_deflection_scale() * 0.5)
        );
        let chip = normal["chipload"].final_range;
        let expected_high = chip.minimum + 0.3 * (chip.maximum - chip.minimum);
        assert_eq!(
            adjustment.options.chipload,
            Some(Range::new(chip.minimum, expected_high).unwrap())
        );
        assert_eq!(
            adjustment.spindle_power_fraction,
            Some(profiles.machine.power_scale.min(0.6))
        );
    }

    #[test]
    fn aggressive_respects_strategy_and_user_limits() {
        let (profiles, mut options) = fixture_input("calculate-finishing-policy");
        options.max_deflection_mm = Some(0.002);
        options.chipload = Some(Range::fixed(0.01));
        let adjustment = apply_intent(&options, &profiles, CutIntent::Aggressive).unwrap();
        assert_eq!(adjustment.options.max_deflection_mm, Some(0.002));
        assert_eq!(adjustment.options.chipload, options.chipload);
        let defaults = resolve_defaults(&profiles, &DefaultOptions::default()).unwrap();
        let speed = defaults["surface_speed"].final_range;
        assert_eq!(
            adjustment.options.surface_speed,
            Some(
                Range::new(
                    speed.minimum + 0.7 * (speed.maximum - speed.minimum),
                    speed.maximum,
                )
                .unwrap()
            )
        );
    }

    #[test]
    fn coolant_scales_source_before_spindle_clipping() {
        let (mut profiles, mut options) = fixture_input("calculate-profile");
        profiles.machine.max_rpm = 4_000.0;
        options.surface_speed = None;
        let direct = calculate(&profiles, &options).unwrap();
        let dry = calculate_with_intent(
            &profiles,
            &options,
            IntentRequest {
                intent: CutIntent::Normal,
                coolant: CoolantMode::Off,
            },
        )
        .unwrap();
        let effect = crate::coolant_effect(
            &profiles.material.name,
            &profiles.tool.tool_material,
            CoolantMode::Off,
        );
        let source = direct.defaults["surface_speed"]
            .final_range
            .scaled(effect.speed_scale);
        assert!(effect.speed_scale < 1.0);
        assert_eq!(dry.outcome.defaults["surface_speed"].final_range, source);
        assert_eq!(
            dry.outcome.request.constraints.surface_speed_m_min,
            crate::calculator::machine_limited_surface_speed(
                source,
                &profiles.tool,
                &profiles.machine
            )
            .unwrap_or(source)
        );
    }

    #[test]
    fn intent_dispatch_round_trips() {
        let (profiles, options) = fixture_input("calculate-profile");
        let preview = crate::dispatch_result(
            "apply_intent",
            &serde_json::json!({
                "profiles": profiles,
                "options": options,
                "intent": "conservative"
            }),
        )
        .unwrap();
        let preview: IntentAdjustment = serde_json::from_value(preview).unwrap();
        assert_eq!(
            preview.spindle_power_fraction,
            Some(profiles.machine.power_scale.min(0.6))
        );
        let response = crate::dispatch_result(
            "calculate_with_intent",
            &serde_json::json!({
                "profiles": profiles,
                "options": options,
                "request": {"intent": "conservative", "coolant": "air"}
            }),
        )
        .unwrap();
        let response: IntentOutcome = serde_json::from_value(response).unwrap();
        assert_eq!(
            Some(response.outcome.request.profiles.machine.power_scale),
            preview.spindle_power_fraction
        );
        assert!(response
            .explanations
            .iter()
            .any(|hint| hint.field == "speed_scale"));
    }

    #[test]
    fn normal_flood_is_bit_for_bit_identical_across_calculator_fixtures() {
        let fixtures = fixtures();
        let mut checked = 0;
        for case in fixtures["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["kind"] == "calculate")
        {
            let profiles = serde_json::from_value(case["input"]["profiles"].clone()).unwrap();
            let options = serde_json::from_value(case["input"]["options"].clone()).unwrap();
            let direct = calculate(&profiles, &options);
            let adaptive = calculate_with_intent(&profiles, &options, IntentRequest::default());
            let direct = match direct {
                Ok(outcome) => serde_json::to_vec(&outcome).unwrap(),
                Err(error) => serde_json::to_vec(&error).unwrap(),
            };
            let adaptive = match adaptive {
                Ok(outcome) => serde_json::to_vec(&outcome.outcome).unwrap(),
                Err(error) => serde_json::to_vec(&error).unwrap(),
            };
            assert_eq!(direct, adaptive, "{}", case["id"]);
            checked += 1;
        }
        assert!(checked >= 5);
    }
}
