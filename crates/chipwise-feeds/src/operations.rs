//! Host-neutral JSON boundary shared by native callers and the browser's WASM
//! wrapper. Every method calls the same typed calculation API; no fixture-only
//! implementation or ambient configuration is involved.
use crate::{holemaking, path_feed::*, ramp_feed::*, *};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

fn decode<T: DeserializeOwned>(value: &Value) -> Result<T, FeedsError> {
    serde_json::from_value(value.clone()).map_err(|error| FeedsError::new(error.to_string()))
}
fn encoded<T: Serialize>(value: T) -> Result<Value, FeedsError> {
    serde_json::to_value(value).map_err(|error| FeedsError::new(error.to_string()))
}
fn number(input: &Value, key: &str) -> Result<f64, FeedsError> {
    input
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| FeedsError::new(format!("{key} must be numeric")))
}
fn string<'a>(input: &'a Value, key: &str) -> Result<&'a str, FeedsError> {
    input
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| FeedsError::new(format!("{key} must be a string")))
}

/// Dispatch an explicitly named operation. Unknown methods are refused without
/// applying a generic milling calculation. Errors retain their compatibility
/// category and closest invalid cut when the solver has one.
pub fn dispatch(method: &str, input: &Value) -> Value {
    match dispatch_result(method, input) {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    }
}

pub fn dispatch_result(method: &str, input: &Value) -> Result<Value, FeedsError> {
    match method {
        "cut_profile_catalog" => Ok(cut_profile_catalog()),
        "calibrate_power" => encoded(calibration::calibrate_power(decode(input)?)?),
        "calibrate_deflection" => encoded(calibration::calibrate_deflection(decode(input)?)?),
        "resolve_cut_profile" => resolve_cut_profile(
            string(input, "operation")?,
            string(input, "cutter_family")?,
            input
                .get("requested")
                .and_then(Value::as_str)
                .unwrap_or("auto"),
        ),
        "calculate_profiled" => encoded(calculate_profiled(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
        )?),
        "resolve_surface_speed" => encoded(calculator::resolve_surface_speed(
            &decode(&input["profiles"])?,
            &decode(&input["options"]["defaults"])?,
            decode(&input["options"]["surface_speed"])?,
        )?),
        "machine_limited_surface_speed" => encoded(calculator::machine_limited_surface_speed(
            decode(&input["profile_range"])?,
            &decode(&input["tool"])?,
            &decode(&input["machine"])?,
        )),
        "slowed_surface_speed" => encoded(calculator::slowed_surface_speed(
            decode(&input["profile_range"])?,
            &decode(&input["tool"])?,
            &decode(&input["machine"])?,
        )),
        "slowed_speed_warning" => encoded(calculator::slowed_speed_warning(
            decode(&input["slowed"])?,
            &decode(&input["tool"])?,
            &decode(&input["machine"])?,
        )),
        "tapping_alternative" => encoded(holemaking::tapping_alternative(
            &decode(&input["machine"])?,
            &decode(&input["tap"])?,
        )?),
        "slowed_feed_reason" => {
            encoded(drill_feeds::slowed_feed_reason(&decode(&input["result"])?))
        }
        "minimum_drill_chip_per_lip_mm" => encoded(drill_feeds::MIN_DRILL_CHIP_PER_LIP_MM),
        "drill_feed_floor" => encoded(drill_feeds::drill_feed_floor(&decode(&input["tool"])?)),
        "drill_pilot_advice" => encoded(calculator::drill_pilot_advice(
            &decode(&input["request"])?,
            decode::<Option<CutResult>>(&input["best"])?.as_ref(),
        )),
        "pilot_plan" => encoded(holemaking::pilot_plan(
            &decode(&input["machine"])?,
            number(input, "diameter_mm")?,
            number(input, "torque_nm")?,
            number(input, "rpm")?,
            decode(&input["pilot_diameter_mm"])?,
            decode(&input["max_drills"])?,
        )),
        "reaming_ranges" => encoded(holemaking::reaming_ranges(
            decode(&input["drill_speed"])?,
            decode(&input["drill_feed_per_rev"])?,
        )),
        "circular_engagement_deg" => encoded(holemaking::circular_engagement_deg(
            number(input, "cut_radius_mm")?,
            number(input, "wall_radius_mm")?,
            number(input, "cutter_diameter_mm")?,
            decode(&input["internal"])?,
        )?),
        "evaluate_cut" => encoded(evaluate_cut(
            &decode(&input["request"])?,
            &decode(&input["point"])?,
        )),
        "recommend_cut" => encoded(recommend_cut(&decode(input)?)?),
        "planar_circular_feed" => encoded(planar_circular_feed(&decode(input)?)?),
        "helical_circular_feed" => encoded(helical_circular_feed(&decode(input)?)?),
        "select_ramp_feed" => encoded(select_ramp_feed(&decode(input)?)?),
        "estimate_shallow_ramp_feed" => encoded(estimate_shallow_ramp_feed(&decode(input)?)?),
        "adaptive_ramp_feed" => adaptive_ramp_feed(&decode(input)?),
        "resolve_defaults" => encoded(resolve_defaults(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
        )?),
        "calculate" => encoded(calculate(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
        )?),
        "apply_intent" => encoded(apply_intent(
            &decode(&input["options"])?,
            &decode(&input["profiles"])?,
            decode(input.get("intent").unwrap_or(&json!("normal")))?,
        )?),
        "calculate_with_intent" => encoded(calculate_with_intent(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
            input
                .get("request")
                .map(decode)
                .transpose()?
                .unwrap_or_default(),
        )?),
        "coolant_effect" => encoded(coolant_effect(
            string(input, "material")?,
            string(input, "tool_material")?,
            decode(&input["mode"])?,
        )),
        "stepover_for_ra" => encoded(stepover_for_ra(&decode(input)?)?),
        "ra_for_stepover" => encoded(ra_for_stepover(&decode(input)?)?),
        "clamp_cut_for_ra" => encoded(clamp_cut_for_ra(&decode(input)?)?),
        "reach_plan" => encoded(reach_plan(&decode(input)?)?),
        "deflection_at_force" => encoded(deflection_at_force(&decode(input)?)?),
        "deflection_limited_engagement" => encoded(deflection_limited_engagement(&decode(input)?)?),
        "estimate_cycle_time" => encoded(estimate_cycle_time(&decode(input)?)?),
        "explain_cut" => encoded(explain_cut(&decode(input)?)?),
        "resolve_automatic_surface_speed" => encoded(resolve_automatic_surface_speed(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
        )?),
        "generic_drill_feed" => encoded(generic_drill_feed(
            &decode(&input["tool"])?,
            string(input, "material_name")?,
        )?),
        "deep_hole_derating" => encoded(holemaking::deep_hole_derating(
            number(input, "depth_mm")?,
            number(input, "diameter_mm")?,
        )?),
        "resolve_facing_limits" => encoded(resolve_facing_limits(&decode(input)?)?),
        "resolve_operation_mode" => encoded(resolve_operation_mode(&decode(input)?)?),
        "operation_mode_capabilities" => encoded(operation_mode_capabilities(
            string(input, "operation")?,
            string(input, "cutter_family")?,
        )),
        "calculate_tapping" => encoded(calculate_tapping(
            &decode(&input["machine"])?,
            &decode(&input["material"])?,
            &decode(&input["options"])?,
        )?),
        "calculate_reaming" => encoded(calculate_reaming(
            &decode(&input["machine"])?,
            &decode(&input["material"])?,
            &decode(&input["options"])?,
        )?),
        "calculate_thread_milling" => encoded(calculate_thread_milling(
            &decode(&input["profiles"])?,
            &decode(&input["options"])?,
        )?),
        _ => Err(
            FeedsError::new(format!("unsupported feeds operation: {method}"))
                .with_kind("UnsupportedOperation"),
        ),
    }
}
