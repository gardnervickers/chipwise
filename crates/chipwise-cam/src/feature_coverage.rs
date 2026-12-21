//! Relate recognized STEP features to machining intent and planned paths.
use crate::{PlanWarning, PlanWarningCode};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Return operator-facing notes and expose the same records in the geometry
/// plan: one [PlanWarningCode::FeatureSkipped] for each entry of its
/// `skipped`, in order, with the entry's feature and reason.
pub(crate) fn notes<'a>(
    analysis: &Value,
    geometry: &mut Value,
    outcomes: impl IntoIterator<Item = &'a Value>,
    cutting: &HashSet<String>,
    rough_from: &str,
) -> Vec<PlanWarning> {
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
    let mut finish_targets = HashSet::new();
    let mut finish_targets_with_motion = HashSet::new();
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
            if matches!(
                op["kind"].as_str(),
                Some(
                    "flat_finish"
                        | "outside_profile"
                        | "parallel_finish"
                        | "scallop_finish"
                        | "steep_shallow_finish"
                        | "waterline_finish"
                )
            ) {
                // These faces have a named finish with cutting motion.
                // The path does not establish coverage of each target.
                let faces = face_ids(target).chain(
                    target["target_faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64),
                );
                for face in faces {
                    finish_targets.insert(face);
                    if cuts {
                        finish_targets_with_motion.insert(face);
                    }
                }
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
        let surface_finish = matches!(
            feature["family"].as_str(),
            Some(
                "fillets"
                    | "blends"
                    | "freeform_surfaces"
                    | "through_steps"
                    | "step_levels"
                    | "risers"
            )
        );
        let qualifying_faces = if surface_finish {
            Some(&finish_targets_with_motion)
        } else if feature["family"] == "hole_patterns" {
            Some(&done_hole_faces)
        } else {
            None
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
            Some(_) => "The dedicated operation has no planned cutting motions.",
            None if surface_finish
                && face_ids(feature).any(|face| finish_targets_with_motion.contains(&face)) =>
            {
                "Some faces have no dedicated finish with cutting moves."
            }
            None if surface_finish
                && face_ids(feature).any(|face| finish_targets.contains(&face)) =>
            {
                "A finish targets this feature but has no cutting moves on record."
            }
            None if roughing && rough_features.contains(id) => {
                "General roughing targets this area. No operation with cutting moves explicitly targets the feature."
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
    let mut messages: Vec<_> = skipped
        .iter_mut()
        .filter_map(|entry| {
            let id = entry["feature"].as_str()?.to_owned();
            let name = labels.get(id.as_str()).cloned();
            let reason = entry["reason"].as_str().unwrap_or("unplanned");
            let warning = PlanWarning::feature(PlanWarningCode::FeatureSkipped, id, reason)
                .named(name.clone());
            if let Some(name) = name {
                entry["name"] = json!(name);
            }
            Some(warning)
        })
        .collect();
    geometry["skipped"] = json!(skipped);
    // The cached template describes roughing even when the authored program
    // has none. Only display its limitations when primary roughing has cuts.
    if roughing {
        messages.extend(
            geometry["default_roughing_limits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    let id = entry["feature"].as_str()?;
                    let reason = entry["reason"].as_str()?;
                    Some(
                        PlanWarning::feature(PlanWarningCode::FeatureRoughingLimit, id, reason)
                            .named(labels.get(id).cloned()),
                    )
                }),
        );
    }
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
    fn a_surface_finish_names_the_fillets_and_surfaces_it_targets() {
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
            lines(&messages),
            ["Fillet (untouched): No dedicated machining operation was generated."]
        );
    }

    #[test]
    fn roughing_limits_only_describe_primary_roughing_and_never_replace_finish_findings() {
        let analysis =
            json!({"features":[{"id":"fillets:1.2", "family":"fillets", "faces":[1, 2]}]});
        let limit = "The default roughing strategy does not provide a dedicated finish.";
        for (setup, rough_cuts, face_ids, finish_cuts, expected_skip) in [
            (
                "primary",
                false,
                vec![],
                false,
                Some("No dedicated machining operation was generated."),
            ),
            ("primary", false, vec![1, 2], true, None),
            ("other", true, vec![1, 2], true, None),
            ("primary", true, vec![1, 2], true, None),
            (
                "primary",
                true,
                vec![1],
                true,
                Some("Some faces have no dedicated finish with cutting moves."),
            ),
            (
                "primary",
                true,
                vec![1, 2],
                false,
                Some("A finish targets this feature but has no cutting moves on record."),
            ),
        ] {
            let mut geometry = json!({
                "skipped":[{"feature":"holes:3", "reason":"Explicit hole refusal."}],
                "default_roughing_limits":[{"feature":"fillets:1.2", "reason":limit}],
                "setups":[
                    {"id":setup, "operations":[{"id":"rough", "kind":"roughing"}]},
                    {"id":"primary", "operations":[
                        {"id":"finish", "kind":"waterline_finish", "target_faces":face_ids}
                    ]}
                ]
            });
            let outcomes = [
                json!({"id":"rough", "status":"planned"}),
                json!({"id":"finish", "status":if finish_cuts {"planned"} else {"refused"}}),
            ];
            let mut cutting = HashSet::new();
            if rough_cuts {
                cutting.insert("rough".into());
            }
            if finish_cuts {
                cutting.insert("finish".into());
            }
            let notes = notes(&analysis, &mut geometry, &outcomes, &cutting, "primary");
            let skips: Vec<_> = notes
                .iter()
                .filter(|note| note.code == PlanWarningCode::FeatureSkipped)
                .map(|note| note.message.as_str())
                .collect();
            assert_eq!(
                skips,
                std::iter::once("Explicit hole refusal.")
                    .chain(expected_skip)
                    .collect::<Vec<_>>()
            );
            let limits: Vec<_> = notes
                .iter()
                .filter(|note| note.code == PlanWarningCode::FeatureRoughingLimit)
                .map(|note| note.message.as_str())
                .collect();
            assert_eq!(
                limits,
                (setup == "primary" && rough_cuts)
                    .then_some(limit)
                    .as_slice()
            );
        }
    }

    fn lines(warnings: &[PlanWarning]) -> Vec<String> {
        warnings.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn each_skipped_entry_is_one_feature_warning_in_its_order() {
        use crate::WarningTarget;
        // One entry the setup geometry skipped, with an id that is not a
        // recognized feature, and one feature no operation cuts.
        let analysis = json!({"features":[
            {"id":"hole: 1/é", "family":"holes", "record":{"diameter":4.5}},
            {"id":"b", "family":"bosses"}
        ]});
        let mut geometry = json!({"setups":[], "skipped":[
            {"feature":"hole: 1/é", "reason":"oblique"},
            {"feature":"x:y", "reason":"lathe"}
        ]});
        let outcomes = std::iter::empty::<&Value>();
        let warnings = notes(&analysis, &mut geometry, outcomes, &HashSet::new(), "top");
        assert!(
            warnings
                .iter()
                .all(|warning| warning.code == PlanWarningCode::FeatureSkipped)
        );
        let feature = |id: &str| WarningTarget::Feature(id.into());
        let found: Vec<_> = warnings
            .iter()
            .map(|w| (w.target.clone(), w.message.as_str(), w.name.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (feature("hole: 1/é"), "oblique", Some("Ø4.5 mm hole")),
                (feature("x:y"), "lathe", None),
                (
                    feature("b"),
                    "No dedicated machining operation was generated.",
                    Some("Boss"),
                ),
            ]
        );
        assert_eq!(
            lines(&warnings),
            [
                "Ø4.5 mm hole (hole: 1/é): oblique",
                "x:y: lathe",
                "Boss (b): No dedicated machining operation was generated.",
            ]
        );
        let skipped = geometry["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), warnings.len());
        for (entry, warning) in skipped.iter().zip(&warnings) {
            assert_eq!(warning.target, feature(entry["feature"].as_str().unwrap()));
            assert_eq!(entry["reason"], warning.message.as_str());
        }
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
            lines(&messages),
            [
                "Pocket (second): The dedicated operation has no planned cutting motions.",
                "Pocket (third): No dedicated machining operation was generated.",
            ]
        );
    }
}
