//! The Workbench presents the native geometry roles, with process settings
//! applied to the capabilities for choices like Drill, Peck and Bore.

use chipwise_cam::{
    AxialMode,
    spec::{
        OpKind,
        targets::{axial_capabilities, geometry_declaration, hole_method},
    },
};
use serde_json::{Value, json};

/// The geometry contract for a catalog choice, as `schema.targets.geometry`.
pub fn field(kind: OpKind, client: &str) -> Value {
    let declaration = geometry_declaration(kind);
    let mut geometry = json!(declaration);
    if let Some(filter) = kind.spec().targets.feature_scope() {
        geometry["scope"]["filter"] = json!(filter);
    }

    if let Some(capabilities) = axial_capabilities(kind, hole_method(client)) {
        let mut modes = vec![
            AxialMode::Faces,
            AxialMode::SameDiameter,
            AxialMode::DiameterRange,
            AxialMode::All,
        ];
        if capabilities.points {
            modes.push(AxialMode::Points);
        }
        let label = declaration.scope.map_or(
            if kind == OpKind::Tap {
                "All eligible holes"
            } else {
                "All holes"
            },
            |scope| scope.label,
        );
        let role = geometry["roles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|role| role["id"] == "axial")
            .expect("axial capabilities need an axial geometry role");
        role["modes"] = json!(modes);
        role["scopeLabel"] = json!(label);
        if capabilities.boss_faces {
            role["bossFaces"] = json!(true);
        }
        role["rimEdges"] = json!(capabilities.rim_edges);
        role["heightReferences"] = json!(capabilities.height_references);
        role["conicalFaces"] = json!(capabilities.conical_faces);
    }
    geometry
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use chipwise_cam::spec::{
        self, OpKind,
        targets::{self, GeometryAbsence, GeometryInput, GeometryRoleId},
    };
    use serde_json::{Value, json};

    use super::super::{operation_kinds, operation_schema};

    fn served() -> Vec<(String, OpKind, Value)> {
        operation_kinds()
            .into_iter()
            .map(|choice| {
                let id = choice["id"].as_str().unwrap().to_owned();
                let kind = OpKind::of(&choice["nativeKind"]).unwrap();
                let targets = operation_schema(&choice)["targets"].clone();
                (id, kind, targets)
            })
            .collect()
    }

    #[test]
    fn every_served_choice_publishes_the_native_geometry_contract() {
        let choices = served();
        let natives: BTreeSet<_> = choices.iter().map(|(_, kind, _)| *kind).collect();
        let listed: BTreeSet<_> = spec::specs()
            .iter()
            .filter(|strategy| strategy.listed)
            .map(|strategy| strategy.native_kind)
            .collect();
        assert_eq!(natives, listed);

        let mut scope_labels = BTreeMap::new();
        for (id, kind, targets) in choices {
            let native = targets::geometry_declaration(kind);
            let geometry = &targets["geometry"];
            assert!(!native.label.is_empty(), "{id}");
            assert_eq!(geometry["label"], native.label, "{id}");
            assert_eq!(geometry["absence"], json!(native.absence), "{id}");
            assert_eq!(
                geometry.get("scope").is_some(),
                native.scope.is_some(),
                "{id}"
            );
            for old in [
                "editor",
                "featureMode",
                "axialSelection",
                "guideRoles",
                "completeCylinders",
            ] {
                assert!(geometry.get(old).is_none(), "{id}: {old}");
            }
            for old in [
                "chainKinds",
                "chainClosures",
                "chainExtensions",
                "chainPlacement",
                "stockContours",
                "faceContours",
            ] {
                assert!(targets.get(old).is_none(), "{id}: {old}");
            }
            assert_eq!(
                native.scope.is_some(),
                native.absence == GeometryAbsence::Scope,
                "{id}",
            );
            assert_eq!(
                geometry["scope"]["filter"],
                json!(kind.spec().targets.feature_scope()),
                "{id}",
            );
            if let Some(scope) = native.scope {
                assert_eq!(geometry["scope"]["id"], scope.id, "{id}");
                assert_eq!(geometry["scope"]["label"], scope.label, "{id}");
                let previous = scope_labels.insert(scope.id, scope.label);
                assert!(previous.is_none_or(|label| label == scope.label), "{id}");
            }
            assert_eq!(
                targets::accepts_whole(kind),
                geometry.get("scope").is_some()
                    && geometry["scope"].get("filter").is_none()
                    && targets::axial_capabilities(kind, None).is_none(),
                "{id}",
            );
            let roles = geometry["roles"].as_array().unwrap();
            assert!(!roles.is_empty(), "{id}");
            assert_eq!(roles.len(), native.roles.len(), "{id}");
            let mut role_ids = BTreeSet::new();
            for (role, declared) in roles.iter().zip(native.roles) {
                assert_eq!(role["id"], json!(declared.id), "{id}");
                assert!(role_ids.insert(role["id"].as_str().unwrap()), "{id}");
                assert_eq!(role["label"], declared.label, "{id}");
                assert!(!declared.label.is_empty(), "{id}");
                assert_eq!(role["inputs"], json!(declared.inputs), "{id}");
                assert!(!declared.inputs.is_empty(), "{id}");
                assert_eq!(role["min"], declared.min, "{id}");
                assert_eq!(role["ordered"], declared.ordered, "{id}");
            }
            for role in roles {
                for required in role["requires"].as_array().into_iter().flatten() {
                    assert!(role_ids.contains(required.as_str().unwrap()), "{id}");
                }
            }
            for alternative in geometry["alternatives"].as_array().into_iter().flatten() {
                for role in alternative.as_array().unwrap() {
                    assert!(role_ids.contains(role.as_str().unwrap()), "{id}");
                }
            }
        }
        assert!(
            scope_labels
                .values()
                .copied()
                .collect::<BTreeSet<_>>()
                .len()
                == scope_labels.len()
        );
    }

    #[test]
    fn every_kind_declares_its_actual_selection_inputs() {
        use GeometryInput::{AxialSites, Chain, FaceContours, Faces};
        for &kind in OpKind::ALL {
            let declaration = targets::geometry_declaration(kind);
            let axial = declaration
                .roles
                .iter()
                .any(|role| role.inputs.contains(&AxialSites));
            assert_eq!(
                axial,
                targets::axial_capabilities(kind, None).is_some(),
                "{kind}"
            );
            let main = declaration
                .roles
                .iter()
                .find(|role| matches!(role.id, GeometryRoleId::Primary | GeometryRoleId::Axial))
                .unwrap();
            assert_eq!(
                main.inputs.contains(&Faces) || axial,
                !kind.spec().targets.faces.is_empty(),
                "{kind}",
            );
            assert_eq!(
                main.inputs.contains(&FaceContours),
                targets::face_contours(kind),
                "{kind}",
            );
            for role in declaration.roles {
                assert_eq!(
                    role.inputs.contains(&Chain),
                    !role.chain_kinds.is_empty(),
                    "{kind}"
                );
                assert!(
                    !role.chain_extensions || role.chain_kinds.contains(&"open"),
                    "{kind}"
                );
                assert!(!role.chain_placement || role.ordered, "{kind}");
            }
        }
    }

    #[test]
    fn axial_modes_follow_the_native_method_for_every_served_choice() {
        for (id, kind, targets) in served() {
            let axial = targets["geometry"]["roles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|role| role["id"] == "axial");
            let capabilities = targets::axial_capabilities(kind, targets::hole_method(&id));
            assert_eq!(axial.is_some(), capabilities.is_some(), "{id}");
            if let (Some(role), Some(capabilities)) = (axial, capabilities) {
                let modes = role["modes"].as_array().unwrap();
                for mode in ["faces", "sameDiameter", "diameterRange", "all"] {
                    assert!(modes.contains(&json!(mode)), "{id}");
                }
                assert_eq!(
                    modes.contains(&json!("points")),
                    capabilities.points,
                    "{id}"
                );
                assert_eq!(role["rimEdges"], capabilities.rim_edges, "{id}");
                assert_eq!(
                    role["heightReferences"], capabilities.height_references,
                    "{id}"
                );
                assert_eq!(role["conicalFaces"], capabilities.conical_faces, "{id}");
                assert!(!role["scopeLabel"].as_str().unwrap().is_empty(), "{id}");
            }
        }
    }
}
