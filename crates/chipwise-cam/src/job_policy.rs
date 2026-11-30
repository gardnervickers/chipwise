//! Policy applied at the point where recognized geometry meets a selected tool.
use crate::cutting;
use chipwise_feeds::{ReachPlan, ReachRequest, reach_plan};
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
                (requested, None, "job")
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

pub(crate) fn stickout_override(
    wanted: &Value,
    tool: &Value,
    cap: Option<f64>,
) -> Result<Option<f64>, String> {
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
