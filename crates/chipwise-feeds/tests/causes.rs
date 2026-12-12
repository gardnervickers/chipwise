//! The calculator's actionable warnings carry their cause as numbers: a stable
//! code, what the cut does, the bound it passes and the unit. Each is checked
//! at its own threshold, against values worked out here.
use chipwise_feeds::*;
use serde_json::{Value, json};
use std::f64::consts::PI;

fn profiles() -> ProfileSnapshot {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap()
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
}

fn of(causes: &[Cause], code: CauseCode) -> Vec<&Cause> {
    causes.iter().filter(|cause| cause.code == code).collect()
}

const DIAMETER: f64 = 5.2;
const MATERIAL_MINIMUM: f64 = 272.2;
const CHIPLOAD: f64 = 0.01;

/// A 5.2 mm cutter whose material data starts at 272.2 m/min, cutting a
/// 1 mm wide, 0.01 mm chip without radial chip thinning.
fn slow_spindle(rpm_cap: f64) -> CalculationOutcome {
    let mut p = profiles();
    p.machine.max_rpm = 36_000.0;
    p.tool.diameter_mm = DIAMETER;
    p.tool.material_overrides.insert(
        p.material.name.clone(),
        ToolMaterialOverride {
            surface_speed_m_min: Some(Range::new(MATERIAL_MINIMUM, 544.4).unwrap()),
            ..Default::default()
        },
    );
    let options = CalculationOptions {
        rpm_cap: Some(rpm_cap),
        chipload: Some(Range::fixed(CHIPLOAD)),
        radial_chip_thinning: Some(false),
        ..Default::default()
    };
    calculate(&p, &options).unwrap()
}

#[test]
fn a_slow_spindle_and_a_thin_chip_are_two_causes_with_their_numbers() {
    let outcome = slow_spindle(12_000.0);
    let codes: Vec<_> = outcome.causes.iter().map(|cause| cause.code).collect();
    assert_eq!(codes, [CauseCode::SpindleTopSpeed, CauseCode::ThinChip]);

    let speed = &outcome.causes[0];
    assert!(close(speed.observed, PI * DIAMETER * 12_000.0 / 1000.0));
    assert!(close(speed.limit, MATERIAL_MINIMUM));
    assert_eq!(speed.unit, CauseUnit::MetrePerMinute);
    assert_eq!(speed.spindle_max_rpm, Some(12_000.0));

    // Without chip thinning the thickest chip is fz * 2 sqrt(w/D (1 - w/D)).
    let chip = &outcome.causes[1];
    let immersion = 1.0 / DIAMETER;
    let thickest = CHIPLOAD * 2.0 * (immersion * (1.0 - immersion)).sqrt();
    assert!(close(chip.observed, thickest), "{chip:?}");
    assert!(close(chip.limit, CHIPLOAD));
    assert_eq!(chip.unit, CauseUnit::Millimetre);
    assert_eq!(chip.spindle_max_rpm, None);

    // Fusion and Python still read every sentence among the warnings; the
    // rest are how numbers were worked out and advice.
    for cause in &outcome.causes {
        assert!(outcome.warnings.contains(&cause.text), "{cause:?}");
    }
    let notes = Cause::others(&outcome.warnings, &outcome.causes);
    assert_eq!(notes.len() + 2, outcome.warnings.len(), "{notes:?}");
}

/// The spindle is a cause only while its top speed is below the material's
/// lowest; trimming the top of the range is how the speed was worked out.
#[test]
fn the_spindle_is_a_cause_only_below_the_materials_lowest_speed() {
    let reaches = MATERIAL_MINIMUM * 1000.0 / (PI * DIAMETER);
    let below = slow_spindle(reaches * (1.0 - 1e-6));
    let [cause] = of(&below.causes, CauseCode::SpindleTopSpeed)[..] else {
        panic!("{:?}", below.causes)
    };
    assert!(cause.observed < cause.limit && close(cause.limit, MATERIAL_MINIMUM));

    for rpm in [reaches * (1.0 + 1e-6), 24_000.0] {
        let trimmed = slow_spindle(rpm);
        assert!(of(&trimmed.causes, CauseCode::SpindleTopSpeed).is_empty());
        let speed = trimmed.request.constraints.surface_speed_m_min;
        assert!(speed.minimum == MATERIAL_MINIMUM && speed.maximum < 544.4);
    }
}

/// A 6.35 mm flat cutter on 25 mm stickout, cutting 6 x 3 mm at 3509 rpm.
fn cut(policy: &str, tool_limit: f64, chipload_minimum: f64) -> CutResult {
    let mut request = serde_json::to_value(profiles()).unwrap();
    request["constraints"] = json!({
        "doc_mm":Range::fixed(6.0), "woc_mm":Range::fixed(3.0),
        "surface_speed_m_min":Range::fixed(70.0),
        "chipload_mm":Range::new(chipload_minimum, 0.05).unwrap(),
        "radial_chip_thinning":false, "deflection_policy":policy, "max_deflection_mm":10.0,
    });
    let mut request: RecommendationRequest = serde_json::from_value(request).unwrap();
    request.profiles.tool.max_deflection_mm = tool_limit;
    evaluate_cut(
        &request,
        &CutPoint {
            surface_speed_m_min: 70.0,
            chipload_mm: 0.03,
            woc_mm: 3.0,
            doc_mm: 6.0,
        },
    )
}

#[test]
fn deflection_is_a_cause_past_twice_the_tools_limit_when_reported() {
    let bend = cut("report", 1.0, 0.001).deflection_mm;
    assert!(bend > 0.0);
    let threshold = bend / ROUGHING_DEFLECTION_WARNING_SCALE;

    let over = cut("report", threshold * (1.0 - 1e-6), 0.001);
    let [cause] = of(&over.causes, CauseCode::Deflection)[..] else {
        panic!("{:?}", over.causes)
    };
    assert!(close(cause.observed, bend));
    assert_eq!(cause.limit, threshold * (1.0 - 1e-6));
    assert_eq!(cause.unit, CauseUnit::Millimetre);

    let under = cut("report", threshold * (1.0 + 1e-6), 0.001);
    assert!(of(&under.causes, CauseCode::Deflection).is_empty());
    // Held to a limit instead, the bend refuses a cut rather than warning.
    let limited = cut("limit", threshold * (1.0 - 1e-6), 0.001);
    assert!(of(&limited.causes, CauseCode::Deflection).is_empty());
}

#[test]
fn a_thin_chip_is_a_cause_only_below_the_chipload_minimum() {
    let thickest = cut("report", 1.0, 0.001)
        .feed_diagnostics
        .unwrap()
        .max_chip_thickness_mm
        .unwrap();
    // 3 mm wide on 6.35 mm, so the 0.03 mm chip thins to 2 sqrt(w/D (1 - w/D)).
    let immersion: f64 = 3.0 / 6.35;
    assert!(close(
        thickest,
        0.03 * 2.0 * (immersion * (1.0 - immersion)).sqrt()
    ));

    let thin = cut("report", 1.0, thickest * (1.0 + 1e-6));
    let [cause] = of(&thin.causes, CauseCode::ThinChip)[..] else {
        panic!("{:?}", thin.causes)
    };
    assert!(close(cause.observed, thickest));
    assert_eq!(cause.limit, thickest * (1.0 + 1e-6));
    let enough = cut("report", 1.0, thickest * (1.0 - 1e-6));
    assert!(of(&enough.causes, CauseCode::ThinChip).is_empty());
}

/// The codes and units are the contract adapters read.
#[test]
fn causes_serialize_with_stable_codes_and_units() {
    let codes = [
        CauseCode::ThinChip,
        CauseCode::Deflection,
        CauseCode::SpindleTopSpeed,
        CauseCode::SpindleSlowed,
    ]
    .map(|code| serde_json::to_value(code).unwrap());
    assert_eq!(
        codes,
        [
            "feeds.thin_chip",
            "feeds.deflection",
            "feeds.spindle_top_speed",
            "feeds.spindle_slowed"
        ]
    );
    let speed = &slow_spindle(12_000.0).causes[0];
    let value = serde_json::to_value(speed).unwrap();
    assert_eq!(value["unit"], "m/min");
    assert_eq!(value["spindle_max_rpm"], 12_000.0);
    assert_eq!(serde_json::from_value::<Cause>(value).unwrap(), *speed);
}

#[test]
fn identical_advice_survives_an_appended_cut_and_reworded_cause() {
    let mut result = slow_spindle(12_000.0);
    let mut expected = Cause::others(&result.warnings, &result.causes);
    let advice = result.causes.last().unwrap().text.clone();
    expected.push(advice.clone());
    result.warnings.push(advice);
    result.causes.last_mut().unwrap().text = "Changed wording".into();
    assert_eq!(Cause::others(&result.warnings, &result.causes), expected);
}
