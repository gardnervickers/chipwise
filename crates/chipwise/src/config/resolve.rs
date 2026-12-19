//! Unrounded per-operation settings for a completed plan. The workbench can
//! overlay pending edits for display. Those overlays never establish the
//! values actually resolved by the planner.
use super::*;
use crate::{Document, Error, Plan};

/// Provenance of the effective value. An adjustment means the planner
/// reported an effective value different from the pin, without a more
/// specific source such as a setup-wide tool assembly.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OptionSource {
    Override,
    Calculated,
    Job,
    Automatic,
    Setup,
    Fixture,
    Adjusted,
    Other(String),
    Unresolved,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResolvedOption {
    /// Native key and units, with the declared option kind available from
    /// [owned_settings]. Panel-only settings can have no native spelling.
    pub key: &'static str,
    pub unit: Unit,
    pub requested: Option<OptionValue>,
    /// Absent for inactive settings or an operation that did not plan.
    pub effective: Option<OptionValue>,
    pub source: OptionSource,
    /// An unpinned suggestion when supplied separately by the calculator.
    pub calculated: Option<OptionValue>,
}

/// The requested selection and its concrete expansion on this revision.
/// A refused operation can retain a request with no resolved geometry.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ResolvedOperation {
    pub id: String,
    pub command: Option<CommandId>,
    pub method: Option<&'static str>,
    pub requested_targets: Option<OperationTargets>,
    pub targets: Option<OperationTargets>,
    pub unresolved_targets: Option<OperationTargets>,
    pub options: Vec<ResolvedOption>,
}

impl ResolvedOperation {
    pub fn option(&self, field: &Setting) -> Option<&ResolvedOption> {
        self.options.iter().find(|option| option.key == key(field))
    }
}

fn key(field: &Setting) -> &'static str {
    if field.native.is_empty() || edits::holding_tab(field) {
        field.client
    } else {
        field.native
    }
}

impl Document {
    /// Resolve only against this exact document snapshot. No replan, post or
    /// machine lookup is performed. A different document can have the same
    /// revision number and still be stale.
    pub fn resolve(&self, plan: &Plan) -> Result<Vec<ResolvedOperation>, Error> {
        if !plan.matches_document(self) {
            return Err(Error::Stale);
        }
        let setups = plan.planned().plan["setups"].as_array();
        let tools = chipwise_cam::effective_tool_library(plan.job()).map_err(Error::Plan)?;
        plan.job()
            .operations
            .iter()
            .map(|op| {
                let setup = setups
                    .into_iter()
                    .flatten()
                    .find(|s| s["id"] == op.setup)
                    .unwrap_or(&Value::Null);
                let geometry = setup["operations"]
                    .as_array()
                    .and_then(|ops| ops.iter().find(|g| g["id"] == op.id));
                let input = self
                    .job()
                    .operations
                    .iter()
                    .find(|original| original.id == op.id)
                    .unwrap_or(op);
                let requested_targets = input.targets.clone();
                let method = op
                    .command
                    .zip(op.method.as_deref())
                    .and_then(|(c, m)| authoring::find_method(c, m).map(|m| (c, m)))
                    .or_else(|| authoring::derive_method(op));
                let mut fields = method.map_or_else(Vec::new, |(command, method)| {
                    owned_settings(command, method.id)
                });
                if !fields.iter().any(|f| f.native == fields::TOOL.native) {
                    fields.push(&fields::TOOL);
                }
                let mut derived = BTreeMap::new();
                if op.enabled && op.status.as_deref() == Some("planned") {
                    let tool = op
                        .calculated
                        .as_ref()
                        .and_then(|v| v[fields::TOOL.native].as_str())
                        .and_then(|id| catalog::rows(&tools["tools"]).find(|t| t["id"] == id))
                        .unwrap_or(&Value::Null);
                    authoring::derived_parameters(
                        op,
                        &setup["stock"],
                        geometry.unwrap_or(&Value::Null),
                        tool,
                        |field, value, source| {
                            if !value.is_null() {
                                if !fields.iter().any(|known| key(known) == key(field)) {
                                    fields.push(field);
                                }
                                derived.insert(key(field), (value.clone(), source.to_owned()));
                            }
                        },
                    );
                }
                let options = fields
                    .into_iter()
                    .map(|field| resolve_option(field, op, geometry, derived.get(key(field))))
                    .collect();
                let targets = geometry
                    .filter(|g| g.get("refusal").is_none())
                    .map(expand)
                    .transpose()?;
                Ok(ResolvedOperation {
                    id: op.id.clone(),
                    command: method.map(|m| m.0),
                    method: method.map(|m| m.1.id),
                    requested_targets,
                    targets,
                    unresolved_targets: op.unresolved_targets.clone(),
                    options,
                })
            })
            .collect()
    }
}

// Geometry stores face picks directly and also as feature IDs. Preserve chain
// order and direction, aggregating the faces and edges of grouped regions.
fn expand(geometry: &Value) -> Result<OperationTargets, Error> {
    let mut result = OperationTargets::default();
    for name in ["target_faces", "faces"] {
        result.faces.extend(
            geometry[name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64),
        );
    }
    for name in ["target_features", "features"] {
        for id in geometry[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Ok(face) = id.strip_prefix("face-").unwrap_or(id).parse::<u64>() {
                result.faces.push(face);
            } else {
                result.features.push(id.into());
            }
        }
    }
    result.edges.extend(
        geometry["edge_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned),
    );
    if let Some(chains) = geometry.get("resolved_chains").filter(|v| !v.is_null()) {
        result.chains = serde_json::from_value(chains.clone())
            .map_err(|e| Error::Plan(format!("Invalid resolved chain: {e}")))?;
    }
    for region in geometry["regions"].as_array().into_iter().flatten() {
        let child = expand(region)?;
        result.chains.extend(child.chains);
        result.edges.extend(child.edges);
        result.faces.extend(child.faces);
        result.features.extend(child.features);
    }
    result.faces.sort_unstable();
    result.faces.dedup();
    result.edges.sort_unstable();
    result.edges.dedup();
    result.features.sort_unstable();
    result.features.dedup();
    Ok(result)
}

fn resolve_option(
    field: &Setting,
    op: &Operation,
    geometry: Option<&Value>,
    derived: Option<&(Value, String)>,
) -> ResolvedOption {
    use OptionSource::*;
    let key = key(field);
    let tabs = edits::holding_tab(field);
    let stored = if tabs { fields::TABS.native } else { key };
    let read = |v: &Value| {
        if !tabs {
            OptionValue::read(field, v)
        } else if field.client == fields::TABS.client {
            Some(OptionValue::Flag(v.is_object()))
        } else {
            OptionValue::read(field, &v[field.native])
        }
    };
    let pin = op
        .overrides
        .get(stored)
        .or_else(|| op.overrides.get(field.client));
    let requested = pin.and_then(read);
    let calc = op.calculated.as_ref().unwrap_or(&Value::Null);
    let tag = calc["params"]
        .get(stored)
        .or_else(|| op.params.get(stored))
        .or_else(|| op.params.get(field.client))
        .unwrap_or(&Value::Null);
    let calculated = tag.get("calc").and_then(read);
    let mut result = ResolvedOption {
        key,
        unit: field.unit,
        requested,
        effective: None,
        source: Unresolved,
        calculated,
    };
    if !op.enabled
        || op.status.as_deref() != Some("planned")
        || authoring::inactive_finish_parameter(op, field)
    {
        return result;
    }
    let fixture = &calc["fixtureParams"][key];
    let ramp = (key == fields::RAMP.native)
        .then(|| {
            op.readouts
                .get(chipwise_cam::engine::ramp_feed::RAMP_FEED_READOUT)
        })
        .flatten();
    // The display parameter map may be overlaid with an override even if
    // the effective cut, shared tool mounting or fixture resolved otherwise.
    let actual = if tabs {
        None
    } else {
        ramp.and_then(read)
            .or_else(|| read(&fixture["value"]))
            .or_else(|| read(&calc["effective"][key]))
            .or_else(|| {
                (key == fields::STICKOUT.native)
                    .then(|| read(&calc[key]))
                    .flatten()
            })
    };
    let reported = tag
        .get("value")
        .or_else(|| calc.get(stored))
        .or_else(|| derived.map(|d| &d.0))
        .or_else(|| geometry?.get(stored));
    result.effective = actual.clone().or_else(|| reported.and_then(read));
    if field.client == fields::TAB_COUNT.client
        && result.effective.is_none()
        && let Some(points) = reported.and_then(|v| v[fields::TAB_POSITIONS.native].as_array())
    {
        result.effective = Some(OptionValue::Number(points.len() as f64));
        result.source = Calculated;
        return result;
    }
    let source = fixture["source"]
        .as_str()
        .or_else(|| calc["sources"][key].as_str())
        .or_else(|| tag["source"].as_str())
        .or_else(|| derived.map(|d| d.1.as_str()));
    result.source = match source {
        _ if result.effective.is_none() => Unresolved,
        Some("setup") => Setup,
        Some("fixture") => Fixture,
        _ if actual.is_some() && result.requested.is_some() && result.requested != actual => {
            Adjusted
        }
        _ if pin.is_none() && key == fields::TOOL.native => Automatic,
        Some("override") if pin.is_some() => Override,
        Some("override" | "auto") => Automatic,
        Some("calc") => Calculated,
        Some("job") => Job,
        Some(other) => Other(other.into()),
        None if result.requested.is_some() => Override,
        None => Calculated,
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use OptionSource::*;
    use OptionValue::Number;

    #[test]
    fn planner_values_win_over_display_pins_and_are_absent_on_refusal() {
        let mut op = Operation::new(OpKind::Facing);
        op.status = Some("planned".into());
        for field in [
            &fields::FEED,
            &fields::STICKOUT,
            &fields::CLEARANCE,
            &fields::RAMP,
        ] {
            op.overrides.insert(field.native.into(), json!(42));
            op.params[field.client] = json!({"value":42,"source":"override","calc":41.125});
        }
        op.calculated = Some(json!({
            "effective":{(fields::FEED.native):37.125},
            (fields::STICKOUT.native):47.75,
            "sources":{(fields::STICKOUT.native):"setup"},
            "params":{(fields::LEAVE_FLOORS.native):{"value":0.25,"source":"job"}},
            "fixtureParams":{(fields::CLEARANCE.native):{"value":51,"source":"fixture"}},
        }));
        op.readouts[chipwise_cam::engine::ramp_feed::RAMP_FEED_READOUT] = json!(25.8);
        for (field, actual, source) in [
            (&fields::FEED, 37.125, Adjusted),
            (&fields::STICKOUT, 47.75, OptionSource::Setup),
            (&fields::CLEARANCE, 51., Fixture),
            (&fields::RAMP, 25.8, Adjusted),
        ] {
            let out = resolve_option(field, &op, None, None);
            assert_eq!(out.requested, Some(Number(42.)));
            assert_eq!(out.effective, Some(Number(actual)));
            assert_eq!(out.calculated, Some(Number(41.125)));
            assert_eq!(out.source, source);
        }
        let job = resolve_option(&fields::LEAVE_FLOORS, &op, None, None);
        assert_eq!(
            (job.effective, job.source, job.requested),
            (Some(Number(0.25)), OptionSource::Job, None)
        );
        op.status = Some("refused".into());
        let refused = resolve_option(&fields::FEED, &op, None, None);
        assert_eq!(refused.requested, Some(Number(42.)));
        assert_eq!((refused.effective, refused.source), (None, Unresolved));
    }

    #[test]
    fn finish_link_readback_distinguishes_dormant_pins_from_active_inputs() {
        let mut op = Operation::new(OpKind::WaterlineFinish);
        op.status = Some("planned".into());
        for (field, value) in [
            (&fields::LEAD_IN_RADIUS, 1.5),
            (&fields::LEAD_OUT_LINE, 0.8),
            (&fields::RAMP, 138.),
            (&fields::RAMP_ANGLE, 4.),
        ] {
            op.overrides.insert(field.native.into(), json!(value));
            op.params[field.native] = json!({"value":value,"source":"override"});
        }
        let active = |op: &Operation, field: &Setting| {
            let result = resolve_option(field, op, None, None);
            assert!(result.requested.is_some());
            result.effective.is_some()
        };
        let mode = |op: &Operation| {
            let mut mode = Value::Null;
            authoring::derived_parameters(
                op,
                &Value::Null,
                &Value::Null,
                &Value::Null,
                |field, value, _| {
                    if field.native == fields::FINISH_LEADS.native {
                        mode = value.clone();
                    }
                },
            );
            mode
        };
        assert_eq!(mode(&op), "custom");
        assert!(active(&op, &fields::LEAD_IN_RADIUS));
        assert!(!active(&op, &fields::LEAD_OUT_LINE));
        assert!(!active(&op, &fields::RAMP));
        assert!(!active(&op, &fields::RAMP_ANGLE));

        op.overrides
            .insert(fields::LEAD_OUT_DIFFERENT.native.into(), json!(true));
        op.overrides
            .insert(fields::ALLOW_FINISH_RAMPS.native.into(), json!(true));
        assert!(active(&op, &fields::LEAD_OUT_LINE));
        assert!(active(&op, &fields::RAMP));
        assert!(active(&op, &fields::RAMP_ANGLE));
        for explicit in ["none", "auto"] {
            op.overrides
                .insert(fields::FINISH_LEADS.native.into(), json!(explicit));
            assert!(!active(&op, &fields::LEAD_IN_RADIUS));
            assert!(!active(&op, &fields::LEAD_OUT_LINE));
        }
        op.overrides.remove(fields::FINISH_LEADS.native);
        op.kind = OpKind::ParallelFinish;
        assert_eq!(mode(&op), "auto");
        assert!(!active(&op, &fields::LEAD_IN_RADIUS));
        op.kind = OpKind::OutsideProfile;
        assert!(active(&op, &fields::LEAD_IN_RADIUS));
    }

    #[test]
    fn regions_union_geometry_without_sorting_directed_chains() {
        let targets = expand(&json!({"target_features":["face-17","pocket"],
            "regions":[{"faces":[11,17],"edge_ids":["e1","e3"],
                "resolved_chains":[{"edges":["e3","e1"],"closed":false,"reversed":true}]}]}))
        .unwrap();
        assert_eq!(targets.faces, [11, 17]);
        assert_eq!(targets.features, ["pocket"]);
        assert_eq!(targets.edges, ["e1", "e3"]);
        assert_eq!(targets.chains[0].edges, ["e3", "e1"]);
        assert!(targets.chains[0].reversed);
    }
}
