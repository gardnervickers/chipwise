//! Relate recognized STEP features to the operations and their cutting intent.
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Return operator-facing notes and expose the same records in the geometry plan.
pub(crate) fn notes<'a>(
    analysis: &Value,
    geometry: &mut Value,
    outcomes: impl IntoIterator<Item = &'a Value>,
    cutting: &HashSet<String>,
    rough_from: &str,
) -> Vec<String> {
    let statuses: HashMap<_, _> = outcomes
        .into_iter()
        .filter_map(|op| Some((op["id"].as_str()?, op["status"].as_str()?)))
        .collect();
    let operations = geometry["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|setup| {
            setup["operations"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |op| (&setup["id"], op))
        });
    let mut covered = HashSet::new();
    let mut attempted = HashMap::new();
    let mut finished_faces = HashSet::new();
    let mut roughing = false;
    for (setup, op) in operations {
        let Some(id) = op["id"].as_str() else {
            continue;
        };
        let status = statuses.get(id).copied().unwrap_or("requested");
        let cuts = status == "planned" && cutting.contains(id);
        roughing |= setup == rough_from && op["kind"] == "roughing" && cuts;
        // A spot, counterbore or thread alone does not machine the pilot hole.
        if matches!(
            op["kind"].as_str(),
            Some("spot" | "counterbore" | "tap" | "thread")
        ) {
            continue;
        }
        let regions = op["regions"].as_array().into_iter().flatten();
        for target in std::iter::once(op).chain(regions) {
            let target_id = target["id"].as_str().unwrap_or(id);
            let cuts = cutting.contains(target_id) || cutting.contains(id);
            if cuts
                && matches!(
                    op["kind"].as_str(),
                    Some(
                        "wall_finish"
                            | "flat_finish"
                            | "outside_profile"
                            | "parallel_finish"
                            | "scallop_finish"
                            | "steep_shallow_finish"
                            | "waterline_finish"
                    )
                )
            {
                // Surface finishes name their faces only as targets.
                finished_faces.extend(face_ids(target));
                finished_faces.extend(
                    target["target_faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64),
                );
            }
            for feature in target["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if cuts {
                    covered.insert(feature);
                } else {
                    attempted.insert(feature, status);
                }
            }
        }
    }
    let rough_features: HashSet<_> = geometry["covered_by_roughing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let features = analysis["features"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let done_hole_faces: HashSet<_> = features
        .iter()
        .filter(|feature| {
            feature["family"] == "holes"
                && feature["id"]
                    .as_str()
                    .is_some_and(|id| covered.contains(id))
        })
        .flat_map(face_ids)
        .collect();
    let existing = geometry["skipped"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let noted: HashSet<_> = existing
        .iter()
        .filter_map(|item| item["feature"].as_str())
        .collect();
    let mut added = Vec::new();
    for feature in features {
        let Some(id) = feature["id"].as_str() else {
            continue;
        };
        if covered.contains(id) || noted.contains(id) {
            continue;
        }
        let qualifying_faces = match feature["family"].as_str() {
            Some("hole_patterns") => Some(&done_hole_faces),
            Some(
                "fillets" | "blends" | "freeform_surfaces" | "through_steps" | "step_levels"
                | "risers",
            ) => Some(&finished_faces),
            _ => None,
        };
        if let Some(qualifying_faces) = qualifying_faces {
            let mut members = face_ids(feature).peekable();
            if members.peek().is_some() && members.all(|face| qualifying_faces.contains(&face)) {
                continue;
            }
        }
        let reason = match attempted.get(id).copied() {
            Some("disabled") => "The dedicated operation is disabled.",
            Some("planned") => "The dedicated operation has no cutting moves.",
            Some("unavailable") => {
                "A dedicated operation targets the feature. Its strategy is unavailable."
            }
            Some(_) => "The dedicated operation has no verified cutting motions.",
            None if roughing && rough_features.contains(id) => {
                "General roughing targets this area. No verified operation explicitly targets the feature."
            }
            None => "No dedicated machining operation was generated.",
        };
        added.push(json!({"feature":id, "reason":reason}));
    }
    let mut skipped = existing.to_vec();
    skipped.extend(added);
    let labels: HashMap<_, _> = features
        .iter()
        .filter_map(|feature| Some((feature["id"].as_str()?, label(feature))))
        .collect();
    let messages = skipped
        .iter_mut()
        .filter_map(|entry| {
            let id = entry["feature"].as_str()?;
            let name = labels.get(id);
            let message = if let Some(name) = name {
                format!(
                    "{name} ({id}): {}",
                    entry["reason"].as_str().unwrap_or("unplanned")
                )
            } else {
                format!("{id}: {}", entry["reason"].as_str().unwrap_or("unplanned"))
            };
            if let Some(name) = name {
                entry["name"] = json!(name);
            }
            Some(message)
        })
        .collect();
    geometry["skipped"] = json!(skipped);
    messages
}

fn face_ids(feature: &Value) -> impl Iterator<Item = u64> + '_ {
    feature["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
}

fn label(feature: &Value) -> String {
    let record = &feature["record"];
    let family = feature["family"].as_str().unwrap_or("feature");
    match family {
        "slots" | "pockets" if family == "slots" || record["end_radius"].is_number() => {
            record["width"]
                .as_f64()
                .map_or_else(|| "Slot".into(), |width| format!("{width} mm slot"))
        }
        "holes" => record["diameter"]
            .as_f64()
            .map_or_else(|| "Hole".into(), |d| format!("Ø{d} mm hole")),
        "chamfers" | "oriented_chamfers" => "Modeled chamfer".into(),
        "hole_patterns" => "Hole pattern".into(),
        "bosses" => "Boss".into(),
        "recesses" => "Recess".into(),
        other => {
            let name = other.trim_end_matches('s').replace('_', " ");
            let mut chars = name.chars();
            chars.next().map_or_else(
                || "Feature".into(),
                |first| first.to_uppercase().chain(chars).collect(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_finish_covers_the_fillets_and_surfaces_it_targets() {
        let analysis = json!({"features":[
            {"id":"fillet", "family":"fillets", "faces":[6]},
            {"id":"surface", "family":"freeform_surfaces", "faces":[26]},
            {"id":"untouched", "family":"fillets", "faces":[7]}
        ]});
        let mut geometry = json!({"setups":[{"id":"top", "operations":[
            {"id":"finish", "kind":"steep_shallow_finish", "target_faces":[6, 26]}
        ]}]});
        let outcomes = [json!({"id":"finish", "status":"planned"})];
        let cutting = ["finish".into()].into();
        let messages = notes(&analysis, &mut geometry, &outcomes, &cutting, "top");
        assert_eq!(
            messages,
            ["Fillet (untouched): No dedicated machining operation was generated."]
        );
    }

    #[test]
    fn only_uncut_regions_of_a_partly_refused_operation_get_notes() {
        let analysis = json!({"features":[
            {"id":"first", "family":"pockets"},
            {"id":"second", "family":"pockets"},
            {"id":"third", "family":"pockets"}
        ]});
        let mut geometry = json!({"setups":[
            {"id":"top", "operations":[
                {"id":"floors", "kind":"flat_finish", "regions":[
                    {"id":"floors-0", "features":["first"]},
                    {"id":"floors-1", "features":["second"]}
                ]}
            ]},
            {"id":"bottom", "operations":[{"id":"rough", "kind":"roughing"}]}
        ], "covered_by_roughing":["third"]});
        let outcomes = [
            json!({"id":"floors", "status":"refused"}),
            json!({"id":"rough", "status":"planned"}),
        ];
        let cutting = ["floors-0".into(), "rough".into()].into();
        let messages = notes(&analysis, &mut geometry, &outcomes, &cutting, "top");
        assert_eq!(
            messages,
            [
                "Pocket (second): The dedicated operation has no verified cutting motions.",
                "Pocket (third): No dedicated machining operation was generated.",
            ]
        );
    }
}
