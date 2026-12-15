//! What the operator selects for each toolpath, and what an empty selection
//! means in this host. The workbench picks an editor by `editor`, heads it
//! with `label`, and offers `scope` as the explicit no-pick choice. No scope
//! means the selection is required.
//!
//! Feature scopes require the stated filter. Other scopes resolve with no picks. Kinds share an id
//! only when they resolve the same set, so carrying a scope across a kind
//! change never widens what is targeted. A kind whose empty selection
//! depends on a setting has no scope.

use chipwise_cam::spec::{
    OpKind,
    targets::{FeatureKind, TargetSpec},
};
use serde_json::{Value, json};

/// The selection field for a native kind, as `schema.targets.geometry`.
pub fn field(kind: OpKind, client: &str) -> Value {
    use OpKind::*;
    let (editor, label, scope) = match kind {
        // The whole setup model with no face limit. Which cavities roughing
        // takes on is its own eligibility, not part of the scope.
        Roughing | Rest | RestRough | Pencil => (
            "area",
            "Machining area",
            Some(("setup-model", "Setup model")),
        ),
        // The surface faces the setup suggests finishing, when it has any.
        ParallelFinish | WaterlineFinish | SteepShallowFinish => (
            "area",
            "Machining area",
            Some(("suggested-surfaces", "Suggested surfaces")),
        ),
        // As above, falling back to the setup model when none are suggested.
        ScallopFinish => (
            "area",
            "Machining area",
            Some(("suggested-surfaces-or-model", "Suggested surfaces or model")),
        ),
        // Stock above the part's top faces, down to that level.
        Facing => ("area", "Facing area", Some(("part-top", "Part top"))),
        // The setup's flat floor levels.
        FlatFinish => ("area", "Floors", Some(("setup-floors", "Setup floors"))),
        // A floor outline or an open centerline.
        Slot => ("area", "Slots", Some(("recognized-slots", "All slots"))),
        // The recognized exterior, or the model's projection.
        OutsideProfile => (
            "contour",
            "Contours",
            Some(("part-outline", "Part outline")),
        ),
        WallFinish => (
            "contour",
            "Walls",
            Some(("recognized-walls", "Recognized walls")),
        ),
        Trace | WrappedTrace => ("trace", "Curves", None),
        // All resolve the combined holes suggestions; a served `bore` is a
        // preset of `holes`.
        Drilling | Reaming | Holes | Bore => {
            ("holes", "Holes", Some(("recognized-holes", "All holes")))
        }
        Counterbore => (
            "holes",
            "Holes",
            Some(("recognized-counterbores", "All counterbores")),
        ),
        // Recognized threads, leaving out bores that only match a tap drill.
        Thread => (
            "holes",
            "Holes",
            Some(("recognized-threads", "All threads")),
        ),
        // With a tap drill set, no picks would take every recognized hole.
        Tap => ("holes", "Holes", None),
        // An authored spot drill waits for hole picks.
        Spot => ("holes", "Holes", None),
        // Modeled chamfers and the edges the setup suggests breaking.
        EdgeChamfer => (
            "chamfer",
            "Edges",
            Some(("recognized-edges", "Recognized edges")),
        ),
        SwarfFinish => ("swarf", "Walls", None),
        WrappedPocket => ("rotary", "Pocket floor", None),
        // The faces wrapping the rotary off its axis, when the bar has any.
        RotaryRough | RotaryFinish => ("rotary", "Faces", Some(("turned-faces", "Turned faces"))),
    };
    let mut field = json!({"editor":editor, "label":label});
    if kind == SwarfFinish {
        field["guideRoles"] = json!(["Lower guide", "Upper guide"]);
    }
    if chipwise_cam::axial_selection(kind) && client != "bore" {
        field["axialSelection"] = json!(true);
    }
    if kind == WallFinish {
        field["completeCylinders"] = json!(true);
    }
    if let Some((id, label)) = scope {
        field["scope"] = json!({"id":id, "label":label});
        if let Some(filter) = kind.spec().targets.feature_scope() {
            field["scope"]["filter"] = json!(filter.as_str());
        }
    }
    if let Some(mode) = feature_mode(&kind.spec().targets) {
        field["featureMode"] = json!(mode);
    }
    field
}

/// The feature box's pick mode, from the feature kinds the strategy accepts.
fn feature_mode(targets: &TargetSpec) -> Option<&'static str> {
    let has = |feature: FeatureKind| targets.feature_kinds.contains(&feature);
    if has(FeatureKind::Any) {
        Some("faces")
    } else if has(FeatureKind::Chamfer) {
        Some("edges")
    } else if has(FeatureKind::Pocket) {
        Some("pockets")
    } else if has(FeatureKind::Hole) {
        Some("holes")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::super::{operation_kinds, operation_schema};
    use chipwise_cam::spec;
    use serde_json::{Value, json};

    /// Every served choice, presets included: id, native kind and targets.
    fn served() -> Vec<(String, String, Value)> {
        operation_kinds()
            .into_iter()
            .map(|choice| {
                let text = |key: &str| choice[key].as_str().unwrap().to_owned();
                let targets = operation_schema(&choice)["targets"].clone();
                (text("id"), text("nativeKind"), targets)
            })
            .collect()
    }

    fn geometry(id: &str) -> Value {
        let (_, _, targets) = served()
            .into_iter()
            .find(|(choice, ..)| choice == id)
            .unwrap();
        targets["geometry"].clone()
    }

    fn scope(id: &str) -> Value {
        geometry(id)["scope"]["id"].clone()
    }

    #[test]
    fn every_choice_declares_an_editor_label_and_honest_scope() {
        let editors = [
            "area", "contour", "trace", "holes", "chamfer", "surface", "rotary", "swarf",
        ];
        let modes = ["holes", "pockets", "edges", "faces"];
        let mut labels = BTreeMap::new();
        let served = served();
        // Every listed strategy is served, and nothing else.
        let natives: BTreeSet<_> = served
            .iter()
            .map(|(_, native, _)| native.as_str())
            .collect();
        let listed: BTreeSet<_> = spec::specs()
            .iter()
            .filter(|strategy| strategy.listed)
            .map(|strategy| strategy.native_kind.as_str())
            .collect();
        assert_eq!(natives, listed);
        for (id, _, targets) in &served {
            let field = &targets["geometry"];
            assert!(
                editors.contains(&field["editor"].as_str().unwrap()),
                "{id}: {field}"
            );
            assert!(!field["label"].as_str().unwrap().is_empty(), "{id}");
            if let Some(mode) = field.get("featureMode") {
                assert!(modes.contains(&mode.as_str().unwrap()), "{id}: {mode}");
            }
            // A pilot setting changes what no picks resolve, so no fixed
            // scope can name it. Otherwise a zero minimum lets the host
            // resolve targets itself, and the scope must name them.
            if targets.get("nominalHoles").is_some() {
                assert!(
                    field.get("scope").is_none(),
                    "{id}: setting-dependent scope"
                );
            } else if targets["minCount"] == 0 {
                assert!(
                    field["scope"].is_object(),
                    "{id}: zero minimum without a scope"
                );
            }
            if let Some(scope) = field.get("scope") {
                let previous = labels.insert(scope["id"].to_string(), scope["label"].clone());
                assert!(
                    previous.is_none_or(|label| label == scope["label"]),
                    "{id}: {scope}"
                );
            }
        }
        // One label per scope id, and no two ids share a label.
        let mut distinct: Vec<_> = labels.values().map(Value::to_string).collect();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), labels.len(), "{labels:?}");
    }

    #[test]
    fn editors_follow_the_chain_capabilities() {
        for (id, _, targets) in served() {
            let editor = targets["geometry"]["editor"].as_str().unwrap().to_owned();
            // Area resolvers close open walls against stock and take stock contours.
            if !targets["chainClosures"].as_array().unwrap().is_empty()
                || targets["stockContours"] == true
            {
                assert_eq!(editor, "area", "{id}");
            }
            if targets["chainPlacement"] == true {
                assert_eq!(editor, "contour", "{id}");
            }
            // A hole toolpath takes no chain at all.
            if targets["chainKinds"].as_array().unwrap().is_empty() {
                assert_eq!(editor, "holes", "{id}");
            }
        }
    }

    #[test]
    fn area_scopes_are_shared_only_by_kinds_resolving_the_same_set() {
        assert_eq!(
            geometry("adaptive"),
            json!({"editor":"area", "label":"Machining area", "featureMode":"pockets",
                "scope":{"id":"setup-model", "label":"Setup model"}})
        );
        for id in ["rest", "restRough", "pencil"] {
            assert_eq!(scope(id), "setup-model", "{id}");
            assert_eq!(geometry(id)["featureMode"], "faces", "{id}");
        }
        // The setup's suggested surfaces, a subset of the model.
        for id in ["parallel", "waterline", "steepShallow"] {
            assert_eq!(scope(id), "suggested-surfaces", "{id}");
        }
        // Scallop falls back to the model when nothing is suggested.
        assert_eq!(scope("scallop"), "suggested-surfaces-or-model");
        assert_eq!(scope("facing"), "part-top");
        assert_eq!(scope("flatFinish"), "setup-floors");
        assert!(geometry("facing").get("featureMode").is_none());
    }

    #[test]
    fn hole_scopes_follow_what_each_kind_resolves() {
        let drill = geometry("drill");
        assert_eq!(
            drill,
            json!({"editor":"holes", "label":"Holes", "featureMode":"holes", "axialSelection":true,
                "scope":{"id":"recognized-holes", "label":"All holes", "filter":"allHoles"}})
        );
        for id in ["peck", "drilling"] {
            assert_eq!(geometry(id), drill, "{id}");
        }
        let mut basic = drill;
        basic.as_object_mut().unwrap().remove("axialSelection");
        for id in ["bore", "reaming"] {
            assert_eq!(geometry(id), basic, "{id}");
        }
        // The served bore is the holes preset; the native bore kind is not served.
        assert!(
            served()
                .iter()
                .any(|(id, native, _)| id == "bore" && native == "holes")
        );
        assert!(!served().iter().any(|(_, native, _)| native == "bore"));
        // Thread milling leaves out bores that only match a tap drill; a tap
        // takes those, and with a tap drill set every recognized hole.
        assert_eq!(scope("threadMill"), "recognized-threads");
        assert!(geometry("tap").get("scope").is_none());
        assert_eq!(geometry("tap")["editor"], "holes");
        assert_eq!(scope("counterbore"), "recognized-counterbores");
        // An authored spot drill waits for picks.
        assert!(geometry("spot").get("scope").is_none());
    }

    #[test]
    fn guides_and_rotary_faces_name_what_is_selected() {
        assert_eq!(
            geometry("contour"),
            json!({"editor":"contour", "label":"Contours",
                "scope":{"id":"part-outline", "label":"Part outline"}})
        );
        assert_eq!(geometry("wallFinish")["editor"], "contour");
        assert_eq!(geometry("wallFinish")["completeCylinders"], true);
        assert_eq!(
            geometry("trace"),
            json!({"editor":"trace", "label":"Curves"})
        );
        assert_eq!(geometry("wrapped_trace"), geometry("trace"));
        assert_eq!(geometry("chamfer")["featureMode"], "edges");
        assert_eq!(geometry("swarf")["editor"], "swarf");
        assert_eq!(
            geometry("swarf")["guideRoles"],
            json!(["Lower guide", "Upper guide"])
        );
        assert!(geometry("swarf").get("scope").is_none());
        assert!(geometry("wrapped_pocket").get("scope").is_none());
        // A positive minimum the bar's own suggestion still satisfies.
        for id in ["rotary_rough", "rotary_finish"] {
            assert_eq!(geometry(id)["editor"], "rotary", "{id}");
            assert_eq!(scope(id), "turned-faces", "{id}");
        }
    }
}
