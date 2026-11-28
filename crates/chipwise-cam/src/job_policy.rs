//! Policy applied at the point where recognized geometry meets a selected tool.
use crate::cutting;
use chipwise_feeds::{MachineProfile, ReachPlan, ReachRequest, reach_plan};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct ReachSelection {
    needs: HashMap<String, (Value, f64, Option<f64>)>,
}

pub(crate) struct ReachChoice {
    pub tool: Value,
    pub plan: Option<ReachPlan>,
    pub source: &'static str,
}

impl ReachSelection {
    pub fn record(&mut self, tool: &Value, needed: f64, requested: Option<f64>) {
        let id = tool["id"].as_str().expect("validated tool");
        let current = self
            .needs
            .entry(id.into())
            .or_insert_with(|| (tool.clone(), 0., None));
        current.1 = current.1.max(needed);
        current.2 = current.2.or(requested);
    }

    /// A T/H pair keeps one physical length even when several cuts share it.
    pub fn resolve(
        self,
        shortest: bool,
        cap: Option<f64>,
    ) -> Result<HashMap<String, ReachChoice>, String> {
        let mut result = HashMap::new();
        for (id, (mut tool, depth, requested)) in self.needs {
            let available = number(&tool, "stickout");
            let limit = cap.unwrap_or(available).min(available);
            let (stickout, plan, source) = if let Some(requested) = requested {
                (requested, None, "override")
            } else if tool["stickout_source"] == "override" {
                (limit, None, if limit < available { "job" } else { "override" })
            } else if shortest {
                let (_, _, profile) = cutting::resolve_tool(&tool)?;
                let plan = reach_plan(&ReachRequest {
                    required_reach_mm: depth,
                    holder_clearance_mm: holder_clearance(&tool, depth),
                    max_deflection_mm: profile.max_deflection_mm,
                    max_stickout_mm: Some(limit),
                    tool: profile,
                })
                .map_err(|error| format!("tool {id}: {error}"))?;
                (plan.stickout_mm, Some(plan), "calc")
            } else {
                (limit, None, if limit < available { "job" } else { "auto" })
            };
            tool["stickout"] = json!(stickout);
            result.insert(id, ReachChoice { tool, plan, source });
        }
        Ok(result)
    }
}

pub(crate) fn stickout_override(wanted: &Value, tool: &Value, cap: Option<f64>) -> Result<Option<f64>, String> {
    let Some(requested) = wanted.get("stickout_mm") else {
        return Ok(None);
    };
    let available = number(tool, "stickout");
    let limit = cap.unwrap_or(available).min(available);
    let mm = requested.as_f64().filter(|mm| mm.is_finite() && *mm > 0. && *mm <= limit)
        .ok_or_else(|| format!("Requested stickout must be positive and at most {limit:.3} mm for this tool and job."))?;
    Ok(Some(mm))
}

fn number(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.)
}

fn holder_clearance(tool: &Value, reach: f64) -> f64 {
    let shoulder = if tool["type"] == "thread_mill" {
        number(tool, "tooth_height") + number(tool, "neck_length")
    } else {
        number(tool, "flute_length")
    };
    1.0f64.max(shoulder - reach)
}

pub(crate) fn required_reach(operation: &Value, tool: &Value, stock_top: f64) -> f64 {
    let lowest = match operation["kind"].as_str() {
        Some("drilling") => {
            let depth = number(operation, "depth_z_mm");
            if operation["depth_reference"] == "full_diameter" {
                depth
                    - 0.5 * number(tool, "diameter")
                        / (0.5 * number(tool, "point_angle").to_radians()).tan()
            } else {
                depth
            }
        }
        Some("thread_mill" | "waterline") => number(operation, "bottom_z_mm"),
        Some("tapping" | "trace" | "reaming") => number(operation, "depth_z_mm"),
        Some("chamfer") => {
            let tangent = (0.5 * number(tool, "angle").to_radians()).tan();
            number(operation, "top_z_mm")
                - (number(operation, "width_mm") + number(operation, "tip_clearance_mm")) / tangent
        }
        _ => operation["floor_z_mm"].as_f64().unwrap_or(stock_top),
    };
    (stock_top - lowest).max(0.)
}

pub(crate) fn reaches(tool: &Value, depth: f64) -> bool {
    number(tool, "stickout") + 1e-7 >= required_stickout(tool, depth)
}

pub(crate) fn required_stickout(tool: &Value, depth: f64) -> f64 {
    depth + holder_clearance(tool, depth)
}

pub(crate) fn milling_floor(tool: &Value, stock_top: f64) -> Result<f64, String> {
    let reach = crate::job::num(tool, "flute_length")?.min(crate::job::num(tool, "stickout")? - 1.);
    // Keep native construction and the post clear of the flute shoulder.
    Ok(stock_top - reach + 0.01)
}

pub(crate) fn floor_override(
    wanted: &Value,
    default: f64,
    low: f64,
    high: f64,
) -> Result<f64, String> {
    match wanted.get("floor_z_mm") {
        None => Ok(default),
        Some(value) => value
            .as_f64()
            .filter(|z| (low..high).contains(z))
            .ok_or_else(|| format!("floor_z_mm must be at or above Z {low} and below Z {high}")),
    }
}

pub(crate) fn limit(values: &mut Value, field: Option<&str>, message: &str, suggested: Value) {
    values["issue"] = json!("limit");
    values["field"] = json!(field);
    values["fix"] = json!({"label":message});
    values["suggested"] = suggested;
}

pub(crate) fn configured_values(
    values: &mut Value,
    operation: &mut Value,
    material: &str,
    coolant_setting: &Value,
    offset: &Value,
    offset_source: &str,
) {
    let coolant = &coolant_setting["value"];
    values["material"] = json!(material);
    values["coolant"] = coolant.clone();
    if let Some(reason) = coolant_setting.get("reason") {
        values["coolant_reason"] = reason.clone();
    }
    values["work_offset"] = offset.clone();
    values["sources"]["material"] = json!("job");
    values["sources"]["coolant"] = coolant_setting["source"].clone();
    values["sources"]["tool"] = json!("auto");
    values["sources"]["work_offset"] = json!(offset_source);
    // Camlib's intent enums carry the relay states. The post maps the wet
    // state used here for air to M7 or the configured digital output.
    operation["coolant"] = if coolant == "air" {
        json!("mist")
    } else {
        coolant.clone()
    };
}

pub(crate) fn apply_preset(
    operation: &mut Value,
    values: &mut Value,
    tool: &Value,
    stock_top: f64,
    no_dwell: bool,
    full_depth: bool,
    finish_source: &str,
) {
    if operation["kind"] == "drilling" && no_dwell {
        operation["canned_cycle"] = json!(true);
        values["dwell"] = json!(0.);
        values["sources"]["dwell"] = json!("job");
    }
    if operation["kind"] == "thread_mill" && full_depth {
        operation["spring_passes"] = json!(0);
        values["spring_passes"] = json!(0);
        values["sources"]["spring_passes"] = json!(finish_source);
    }
    if full_depth
        && matches!(
            operation["kind"].as_str(),
            Some("contour" | "parallel" | "flat" | "waterline" | "scallop")
        )
    {
        if operation["kind"] == "contour" {
            let depth = stock_top - number(operation, "floor_z_mm");
            let depth = depth.min(number(tool, "flute_length"));
            operation["stepdown_mm"] = json!(depth);
            values["stepdown_mm"] = json!(depth);
            values["sources"]["stepdown_mm"] = json!(finish_source);
        }
        for (key, value) in [
            ("passes", json!(1)),
            ("spring_passes", json!(0)),
            ("finish_stepdown_mode", json!("full")),
        ] {
            values[key] = value;
            values["sources"][key] = json!(finish_source);
        }
        if operation["kind"] == "contour" {
            values["finish_passes"] = json!(1);
            values["sources"]["finish_passes"] = json!(finish_source);
        }
    }
}

pub(crate) fn machine_limits(
    operation: &Value,
    values: &mut Value,
    machine: &MachineProfile,
) -> Result<(), String> {
    for (key, field) in [
        ("feed_mm_min", "feed"),
        ("plunge_mm_min", "plunge"),
        ("entry_feed_mm_min", "plunge"),
        ("retract_feed_mm_min", "retractFeed"),
    ] {
        if number(operation, key) > machine.max_feed_mm_min {
            let message = format!(
                "{key} exceeds the machine's maximum of {} mm/min",
                machine.max_feed_mm_min
            );
            let recommended = if values[key].is_null() {
                json!(machine.max_feed_mm_min)
            } else {
                values[key].clone()
            };
            limit(
                values,
                Some(field),
                "Reset the feed to its calculated value or increase the machine feed limit",
                recommended,
            );
            return Err(message);
        }
    }
    let rpm = number(operation, "spindle_rpm");
    if rpm < machine.min_rpm || rpm > machine.max_rpm {
        let message = format!(
            "spindle RPM must be between {} and {}",
            machine.min_rpm, machine.max_rpm
        );
        let recommended = values["spindle_rpm"].clone();
        limit(
            values,
            Some("rpm"),
            "Reset RPM to its calculated value or select a compatible spindle range",
            recommended,
        );
        return Err(message);
    }
    Ok(())
}
