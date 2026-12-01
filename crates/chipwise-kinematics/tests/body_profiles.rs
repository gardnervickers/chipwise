use std::path::Path;

use chipwise_geom::Vec3;
use chipwise_kinematics::{
    BodyMount, BodyProfileError, JointName, MachineModel, ProfileError, profiles,
};
use serde_json::{Value, json};

fn profile() -> Value {
    serde_json::from_str(include_str!("../profiles/xyzac-table-table.json")).unwrap()
}

#[test]
fn schematic_profiles_have_valid_body_frames() {
    for name in profiles::NAMES {
        let machine = profiles::named(name).unwrap();
        assert!(!machine.bodies().is_empty(), "{name}");
        assert!(machine.bodies().iter().all(|body| body.mesh.is_closed()));
    }
    let xyz = profiles::named("xyz").unwrap();
    assert_eq!(xyz.table_linear(), [true, true, false]);
    assert!(
        xyz.bodies()
            .iter()
            .any(|body| body.mount == BodyMount::Linear(JointName::Y))
    );
    assert!(xyz.body_pair_excluded("X saddle", "Y worktable"));
    assert!(xyz.body_pair_excluded("Y worktable", "X saddle"));
    assert!(!xyz.body_pair_excluded("X saddle", "Spindle housing"));
    let ac = profiles::named("xyzac-table-table").unwrap();
    let tight = profiles::named("xyzac-tight").unwrap();
    assert_eq!(ac.bodies().len(), tight.bodies().len());
    for (a, b) in ac.bodies().iter().zip(tight.bodies()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.mount, b.mount);
        assert_eq!(a.mesh, b.mesh);
        assert_eq!(a.clearance_mm, b.clearance_mm);
    }
}

#[test]
fn invalid_body_mount_and_degenerate_geometry_are_typed() {
    let mut input = profile();
    input
        .as_object_mut()
        .unwrap()
        .remove("body_collision_exclusions");
    input["bodies"] = json!([{"name": "platter", "mount": "B", "shape": "box", "size": [1, 2, 3]}]);
    assert!(matches!(MachineModel::from_json(&input.to_string()),
        Err(ProfileError::Body(BodyProfileError::UnknownMount { body, mount }))
        if body == "platter" && mount == "B"));

    input["bodies"][0]["mount"] = json!("C");
    input["bodies"][0]["size"][0] = json!(0);
    assert!(matches!(MachineModel::from_json(&input.to_string()),
        Err(ProfileError::Body(BodyProfileError::DegenerateSize(body))) if body == "platter"));
}

#[test]
fn mesh_is_resolved_relative_to_the_profile_and_scaled() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/machine-body.yaml");
    let machine = MachineModel::from_path(&path).unwrap();
    let [body] = machine.bodies() else {
        panic!("expected one body")
    };
    assert_eq!(body.name, "Tetrahedron");
    assert_eq!(body.mount, BodyMount::Fixed);
    assert_eq!(body.clearance_mm, 0.2);
    assert_eq!(body.mesh.triangles().len(), 4);
    assert_eq!(body.mesh.bounds().min, Vec3::new(25.4, -25.4, 0.0));
    assert!(body.mesh.bounds().max.distance(Vec3::new(50.8, 25.4, 76.2)) < 1e-12);

    let mut source = machine.machine().clone();
    source.additional_fields.get_mut("bodies").unwrap()[0]["path"] = "missing.stl".into();
    assert!(
        matches!(MachineModel::from_machine_in(&source, path.parent().unwrap()),
        Err(ProfileError::Body(BodyProfileError::BadMesh { body, path, .. }))
        if body == "Tetrahedron" && path == Path::new("missing.stl"))
    );
}

#[test]
fn old_display_geometry_does_not_create_collision_bodies() {
    let mut input = profile();
    let fields = input.as_object_mut().unwrap();
    let bodies = fields.remove("bodies").unwrap();
    fields.insert("lab_bodies".into(), bodies);
    fields.remove("body_collision_exclusions");
    let profile = MachineModel::from_json(&input.to_string()).unwrap();
    assert!(profile.bodies().is_empty());
}
