//! Policy applied at the point where recognized geometry meets a selected tool.
use crate::{Operation, Planned, cutting, effective_tool_library, engine::NextPlanError};
use chipwise_feeds::{ReachPlan, ReachRequest, reach_plan};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(crate) struct SetupAssemblies {
    setups: HashMap<String, HashMap<String, f64>>,
}

impl SetupAssemblies {
    pub fn stickouts_for(&self, setup: &str) -> Option<&HashMap<String, f64>> {
        self.setups.get(setup)
    }

    /// Reserve a single mount for the enabled requests with resolved cutting data.
    pub fn prospective_stickouts(
        operations: impl IntoIterator<Item = Operation>,
    ) -> HashMap<String, f64> {
        let mut users = HashMap::<String, ToolUsers>::new();
        for operation in operations {
            if let Some(cut) = &operation.calculated
                && let Some(tool) = cut["tool"].as_str()
                && let Some(stickout) = cut["stickout_mm"].as_f64()
            {
                users.entry(tool.to_owned()).or_default().record(
                    stickout,
                    false,
                    Some(cut),
                    &operation,
                );
            }
        }
        users
            .into_iter()
            .filter_map(|(tool, users)| Some((tool, users.shared_stickout()?)))
            .collect()
    }

    pub fn refusal(
        stickouts: &HashMap<String, f64>,
        operation: &Operation,
    ) -> Option<NextPlanError> {
        let tool = operation.calculated.as_ref()?["tool"].as_str()?;
        let requested = operation.overrides.get("stickout_mm")?.as_f64()?;
        let mounted = *stickouts.get(tool)?;
        (requested != mounted).then(|| NextPlanError::ToolAssembly {
            operation: operation.id.clone(),
            setup: operation.setup.clone(),
            tool: tool.into(),
            requested,
            mounted,
        })
    }

    /// Only successful paths establish mounting requirements. Another pass
    /// can introduce a new tool, but a tool already reconciled can only
    /// acquire a catalog-only user, which pins it to the catalog length.
    pub fn reconcile(&mut self, planned: &Planned) -> Result<bool, String> {
        let library = effective_tool_library(&planned.job)?;
        let catalog: HashMap<_, _> = library["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tool| Some((tool["id"].as_str()?, tool["stickout"].as_f64()?)))
            .collect();
        let operations: HashMap<_, _> = planned
            .job
            .operations
            .iter()
            .map(|operation| (operation.id.as_str(), operation))
            .collect();
        let mut changed = false;
        for program in &planned.programs {
            // Tool order, so the error names the same tool every run.
            let mut users = BTreeMap::<&str, ToolUsers>::new();
            for path in &program.toolpaths {
                let tool = path.tool.0.as_str();
                // A visit's path belongs to the operation it is a visit of.
                let id = planned
                    .visit_of
                    .get(&path.op.0)
                    .map_or(path.op.0.as_str(), String::as_str);
                let operation = operations
                    .get(id)
                    .ok_or_else(|| format!("Unknown canonical operation {}", path.op.0))?;
                let cut = operation
                    .calculated
                    .as_ref()
                    .filter(|cut| cut["tool"] == tool);
                let calculated = cut.and_then(|cut| cut["stickout_mm"].as_f64());
                let Some(stickout) = calculated.or_else(|| catalog.get(tool).copied()) else {
                    continue;
                };
                let group = users.entry(tool).or_default();
                group.record(stickout, calculated.is_none(), cut, operation);
            }
            for (tool, users) in users {
                if let Some(stickout) = users.shared_stickout() {
                    let previous = self
                        .setups
                        .entry(program.setup.clone())
                        .or_default()
                        .insert(tool.into(), stickout);
                    if previous == Some(stickout) {
                        return Err(format!(
                            "Tool {tool} could not be assigned a shared assembly in setup {}",
                            program.setup
                        ));
                    }
                    changed = true;
                }
            }
        }
        Ok(changed)
    }
}

#[derive(Default)]
struct ToolUsers {
    shortest: Option<f64>,
    longest: f64,
    minimum_automatic: f64,
    requested: Option<f64>,
    catalog_only: Option<f64>,
}

impl ToolUsers {
    fn record(
        &mut self,
        stickout: f64,
        catalog_only: bool,
        cut: Option<&Value>,
        operation: &Operation,
    ) {
        self.shortest = Some(self.shortest.map_or(stickout, |prior| prior.min(stickout)));
        self.longest = self.longest.max(stickout);
        if catalog_only {
            self.catalog_only = Some(stickout);
        } else if operation
            .overrides
            .get("stickout_mm")
            .and_then(Value::as_f64)
            == Some(stickout)
        {
            self.requested = Some(self.requested.map_or(stickout, |prior| prior.max(stickout)));
        } else {
            let minimum = cut
                .and_then(|cut| cut["minimum_stickout_mm"].as_f64())
                .unwrap_or(stickout);
            self.minimum_automatic = self.minimum_automatic.max(minimum.min(stickout));
        }
    }

    fn shared_stickout(&self) -> Option<f64> {
        (self.shortest? != self.longest).then(|| {
            // Honor a compatible exact override. Automatic sizing prefers
            // the longest resolved length when no exact length can be used.
            self.catalog_only
                .or(self
                    .requested
                    .filter(|requested| *requested >= self.minimum_automatic))
                .unwrap_or(self.longest)
        })
    }
}

#[derive(Default)]
pub(crate) struct ReachSelection {
    // Tool order, so a failure names the same tool every run.
    needs: BTreeMap<String, (Value, f64, Option<f64>)>,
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
    // The holder stays clear of the stock top by at least 1 mm, above the
    // flutes however shallow the cut.
    1.0 + (shoulder - reach).max(0.0)
}

pub(crate) fn minimum_stickout(tool: &Value, reach: f64) -> f64 {
    reach + holder_clearance(tool, reach)
}

pub(crate) fn contour_floor(
    floor: f64,
    stock_bottom: f64,
    breakthrough: f64,
    allowance: f64,
) -> f64 {
    let floor = if breakthrough > 0.0 {
        stock_bottom - breakthrough
    } else {
        floor
    };
    floor + allowance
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
        Some("tapping" | "trace" | "reaming" | "chamfer") => number(operation, "depth_z_mm"),
        _ => operation["floor_z_mm"].as_f64().unwrap_or(stock_top),
    };
    (stock_top - lowest).max(0.)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::ReachSelection;

    /// With several tools that cannot be sized, the failure names the first by ID.
    #[test]
    fn reach_failures_name_tools_in_id_order() {
        let library = crate::catalogs::default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em6")
            .unwrap()
            .clone();
        for order in [["zeta", "alpha"], ["alpha", "zeta"]] {
            let mut selection = ReachSelection::default();
            for id in order {
                let mut tool = tool.clone();
                tool["id"] = json!(id);
                // A material with no stiffness on record cannot be sized.
                tool["tool_material"] = json!("ceramic");
                selection.record(&tool, 10.0, None);
            }
            let error = selection.resolve(true, None).err().expect("no reach");
            assert!(error.starts_with("tool alpha:"), "{error}");
        }
    }
}
