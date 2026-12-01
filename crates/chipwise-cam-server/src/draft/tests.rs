use super::*;

fn example_part() -> Part {
    Part {
        sha256: "test-part".into(),
        bbox: Bounds {
            min: [-60., -40., 0.],
            max: [60., 40., 25.],
        },
        analysis: json!({}),
        mesh: json!({}),
    }
}

#[test]
fn rotary_orientation_can_be_authored_restored_and_cleared() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "generated".into(),
        kind: "facing".into(),
        setup: "top".into(),
        ..Operation::default()
    });
    let rotary = json!({"kind":"rotary","a":90.0});
    draft
        .edit(
            "edit",
            Some("generated"),
            &json!({"orientation":rotary}),
            None,
            &part,
        )
        .unwrap();
    let mut restored: Draft = serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap();
    let job = restored.prepare(&part).unwrap();
    assert_eq!(job.operations.len(), 1);
    assert_eq!(
        serde_json::to_value(&job.operations[0].orientation).unwrap(),
        rotary
    );

    let axis = json!({"kind":"tool_axis","axis":[0.0,0.6,0.8]});
    restored
        .edit_op("generated", &json!({"orientation":axis}))
        .unwrap();
    let malformed = json!({"orientation":{"kind":"tool_axis","axis":[0,1]}});
    assert!(restored.edit_op("generated", &malformed).is_err());
    assert_eq!(
        serde_json::to_value(&restored.engine.operations[0].orientation).unwrap(),
        axis
    );
    restored
        .edit_op("generated", &json!({"orientation":null}))
        .unwrap();
    assert!(restored.prepare(&part).unwrap().operations.is_empty());

    restored.engine.setups.push(Setup::default());
    let added = restored
        .edit(
            "add",
            None,
            &json!({"kind":"facing","setup":"top","orientation":rotary}),
            None,
            &part,
        )
        .unwrap();
    let native = restored.prepare(&part).unwrap();
    let operation = native
        .operations
        .iter()
        .find(|operation| added["opId"] == operation.id)
        .unwrap();
    assert_eq!(
        serde_json::to_value(&operation.orientation).unwrap(),
        rotary
    );
}

#[test]
fn stock_frame_keepout_stays_in_work_coordinates() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft
        .edit(
            "settings",
            None,
            &json!({"wcs":"G55","stock":{"top":3.}}),
            None,
            &part,
        )
        .unwrap();
    draft
        .edit(
            "fixtures",
            None,
            &json!({"items":[{
                "id":"K1","kind":"keepout","center":[11.,10.],"size":[18.,16.],"appliesTo":"all"
            }]}),
            None,
            &part,
        )
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.setups[0].work_offset, "G55");
    let fixtures = serde_json::to_value(&native.fixtures).unwrap();
    assert_eq!(fixtures["items"][0]["center"], json!([11., 10.]));
    assert_eq!(fixtures["items"][0]["size"], json!([18., 16.]));
}

#[test]
fn new_workbench_setup_uses_stock_and_preserves_distinct_saved_offsets() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.setups.push(Setup::default());
    draft
        .edit("setup", None, &json!({"side":"bottom"}), None, &part)
        .unwrap();
    draft
        .edit("setup", None, &json!({"side":"front"}), None, &part)
        .unwrap();
    draft.engine.setups[2].work_offset = "G56".into();
    let native = draft.prepare(&part).unwrap();
    let flip = &native.setups[1];
    assert_eq!(flip.origin.reference, Reference::Stock);
    let frame = chipwise_cam::plan::setup_coordinates(part.bbox, &native.stock, flip).unwrap();
    assert_eq!(
        [frame.stock.min[0], frame.stock.min[1], frame.stock.max[2]],
        [0.; 3]
    );

    // Saved workbench files may have a duplicate offset and an explicit part datum.
    draft.engine.setups[1].work_offset = "G54".into();
    draft.engine.setups[1].origin.reference = Reference::Part;
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.setups[0].work_offset, "G54");
    assert!(native.setups[1].work_offset.is_empty());
    assert_eq!(native.setups[1].origin.reference, Reference::Part);
    assert_eq!(native.setups[2].work_offset, "G56");
}

#[test]
fn workholding_picker_projects_native_modes_and_preserves_setup_overrides() {
    use chipwise_cam::Workholding;

    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    let fresh = draft.prepare(&part).unwrap();
    assert_eq!(fresh.workholding_setting(None), (Workholding::Vise, "auto"));

    draft.engine.setups.push(Setup {
        fixture: Some(SetupFixture::Vise),
        ..Setup::default()
    });
    draft.setup_fixtures.insert("top".into(), "vise".into());
    draft
        .edit(
            "setup",
            None,
            &json!({"side":"bottom","fixture":"clamps"}),
            None,
            &part,
        )
        .unwrap();
    draft
        .edit("setup", None, &json!({"side":"front"}), None, &part)
        .unwrap();
    draft
        .edit(
            "settings",
            None,
            &json!({"workholding":"plate"}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(draft.engine.workholding, Some(Workholding::Plate));
    let mut restored: Draft = serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap();
    let native = restored.prepare(&part).unwrap();
    assert!(native.default_setup_fixture.is_none());
    assert_eq!(
        native.workholding_setting(Some(&native.setups[0])),
        (Workholding::Plate, "job")
    );
    assert_eq!(
        native.workholding_setting(Some(&native.setups[1])),
        (Workholding::Clamps, "setup")
    );
    assert_eq!(
        native.workholding_setting(Some(&native.setups[2])),
        (Workholding::Plate, "job")
    );

    restored.engine.setups[0].fixture = Some(SetupFixture::Vise);
    let native = restored.prepare(&part).unwrap();
    assert_eq!(
        native.workholding_setting(Some(&native.setups[0])),
        (Workholding::Vise, "setup")
    );
}

#[test]
fn legacy_workholding_stays_migrated_after_planning() {
    use chipwise_cam::Workholding;

    let part =
        chipwise_cam::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.settings["workholding"] = json!("plate");
    draft.engine.setups.push(Setup {
        fixture: Some(SetupFixture::Vise),
        ..Setup::default()
    });
    draft.setup_fixtures.insert("top".into(), "vise".into());

    let prepared = draft.prepare(&part).unwrap();
    let planned = crate::plan_for_part(&part, "bracket.step", prepared).unwrap();
    draft.reconcile(&planned);
    let restored: Draft = serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap();
    let prepared = restored.prepare(&part).unwrap();
    assert_eq!(
        prepared.workholding_setting(Some(&prepared.setups[0])),
        (Workholding::Plate, "job")
    );
}

#[test]
fn invalid_overrides_are_preserved_without_reaching_native_cutting() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "facing".into(),
        kind: "facing".into(),
        ..Operation::default()
    });
    draft
        .edit(
            "edit",
            Some("facing"),
            &json!({"params":{
                "feed":{"value":2500,"source":"override"},"rpm":-5,"floor_z_mm":-1.
            }}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(draft.ops["facing"].params["rpm"], -5);
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.operations[0].overrides["feed_mm_min"], 2500);
    assert_eq!(native.operations[0].overrides["floor_z_mm"], -1.);
    assert!(!native.operations[0].overrides.contains_key("spindle_rpm"));
    draft
        .edit(
            "edit",
            Some("facing"),
            &json!({"reset":["feed"]}),
            None,
            &part,
        )
        .unwrap();
    assert!(
        draft
            .prepare(&part)
            .unwrap()
            .operations
            .iter()
            .all(|op| !op.overrides.contains_key("feed_mm_min"))
    );
}

#[test]
fn spindle_override_round_trips_and_readiness_reflects_engine_support() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft
        .edit(
            "settings",
            None,
            &json!({"machine":{"powerKw":0.8}}),
            None,
            &part,
        )
        .unwrap();
    let draft: Draft = serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap();
    assert_eq!(draft.settings["machine"]["powerKw"], 0.8);
    let projected = serde_json::to_value(draft.prepare(&part).unwrap()).unwrap();
    let blocked = draft
        .limitations_details()
        .iter()
        .any(|issue| issue.field == "machine.powerKw");
    assert_eq!(blocked, projected["machine_overrides"]["powerKw"] != 0.8);
}

#[test]
fn fixture_edits_preserve_scope_labels_and_corner_geometry() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    let fixture_edit = json!({
        "vise":{"gripDepth":6,"jawWidth":140},
        "items":[
            {"id":"jaw-stop","name":"Jaw stop","kind":"box","min":[3,4,1],"max":[6,7,5],"appliesTo":["operation-1"]},
            {"id":"datum","kind":"keepout","corner":"-X-Y","size":[8,9],"depth":2}
        ]
    });
    draft
        .edit("fixtures", None, &fixture_edit, None, &part)
        .unwrap();
    let native = serde_json::to_value(draft.prepare(&part).unwrap().fixtures).unwrap();
    assert_eq!(native["vise"]["axis"], "X");
    assert_eq!(native["vise"]["jawThickness"], 15.);
    assert_eq!(native["items"][0]["name"], "Jaw stop");
    assert_eq!(native["items"][0]["appliesTo"], json!(["operation-1"]));
    assert_eq!(native["items"][1]["corner"], "-X-Y");
    assert_eq!(native["items"][1]["depth"], 2.);

    let mut invalid = fixture_edit.clone();
    invalid["items"][0]["max"] = json!([2, 3, 0]);
    assert!(draft.edit("fixtures", None, &invalid, None, &part).is_err());
    assert_eq!(draft.fixtures, fixture_edit);
}

#[test]
fn settings_patch_projects_e3_job_fields() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    assert_eq!(draft.settings["coolant"], "auto");
    draft
        .edit(
            "settings",
            None,
            &json!({
                "material":"acetal",
                "machine":{"profileId":"generic-vmc-linuxcnc","powerKw":0.8,"rpmMin":6000.,"rpmMax":24000.,"maxFeed":1200.,"rigidTap":true},
                "wcs":"G55","origin":{"x":"center","y":"max","z":"partTop"},
                "stock":{"mode":"explicit","min":[-65.,-45.,-1.],"max":[65.,45.,28.]},
                "tools":{"restrict":true,"allowed":["T1"],"shortestStickout":false}
            }),
            None,
            &part,
        )
        .unwrap();
    let prepared = draft.prepare(&part).unwrap();
    assert_eq!(prepared.machine, "generic-mill");
    assert_eq!(prepared.machine_overrides.power_kw, Some(0.8));
    assert_eq!(prepared.machine_overrides.rpm_min, Some(6000.));
    assert_eq!(prepared.machine_overrides.rpm_max, Some(24000.));
    assert_eq!(prepared.machine_overrides.max_feed, Some(1200.));
    assert_eq!(prepared.machine_overrides.rigid_tap, Some(true));
    assert_eq!(prepared.wcs, Some(WorkOffset::G55));
    assert!(matches!(
        prepared.setups[0].origin.x,
        Some(chipwise_cam::OriginAxis::Center)
    ));
    assert!(matches!(
        prepared.setups[0].origin.y,
        Some(chipwise_cam::OriginAxis::Max)
    ));
    assert!(matches!(
        prepared.stock,
        Stock::Explicit {
            min: [-65., -45., -1.],
            max: [65., 45., 28.]
        }
    ));
    assert!(prepared.tools.restrict);
    assert_eq!(prepared.tools.allowed, ["T1"]);
    assert_eq!(prepared.tools.shortest_stickout, Some(false));
    assert_eq!(prepared.prefs.plastic_finish, Some(true));
    assert!(matches!(prepared.coolant, Coolant::Auto));
}

#[test]
fn e2_preferences_and_rigid_tapping_project_into_native_job() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.edit("settings", None, &json!({
        "machine":{"rigidTap":true},
        "prefs":{"pocketRoughing":"adaptive","maxEngagementPct":10,
            "finishAllowance":{"floors":0.25},"cutDirection":"conventional","autoChamfer":true}
    }), None, &part).unwrap();
    let native = serde_json::to_value(draft.prepare(&part).unwrap()).unwrap();
    assert_eq!(native["machine_overrides"]["rigidTap"], true);
    assert_eq!(
        native["prefs"]["finishAllowance"],
        json!({"walls":0.3,"floors":0.25})
    );
    assert_eq!(native["prefs"]["pocketRoughing"], "adaptive");
    assert_eq!(native["prefs"]["maxEngagementPct"], 10.);
    assert_eq!(native["prefs"]["cutDirection"], "conventional");
    assert_eq!(native["prefs"]["autoChamfer"], true);
    assert!(draft.limitations_details().is_empty());
    draft.engine = serde_json::from_value(native).unwrap();
    draft
        .edit(
            "settings",
            None,
            &json!({"machine":{"rigidTap":null}}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(
        draft.prepare(&part).unwrap().machine_overrides.rigid_tap,
        None
    );
}

#[test]
fn legacy_contour_containment_reaches_the_planner_until_cleared() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    let boundary = json!({"minX":0,"maxX":10,"minY":0,"maxY":10});
    draft.engine.operations.push(Operation {
        id: "profile".into(),
        kind: "outside_profile".into(),
        ..Operation::default()
    });
    draft
        .ops
        .entry("profile".into())
        .or_default()
        .params
        .insert("containment".into(), boundary.clone());
    assert_eq!(
        draft.prepare(&part).unwrap().operations[0].overrides["containment"],
        boundary
    );
    assert_eq!(
        draft
            .edit("duplicate", Some("profile"), &json!({}), None, &part)
            .unwrap_err(),
        CONTOUR_CONTAINMENT
    );
    draft
        .edit_op("profile", &json!({"reset":["containment"]}))
        .unwrap();
    draft.validate_contour_boundaries().unwrap();
    assert!(draft.prepare(&part).unwrap().operations.is_empty());
}

#[test]
fn explicit_tab_positions_reach_native_contour_and_can_be_reset() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "profile".into(),
        kind: "outside_profile".into(),
        ..Operation::default()
    });
    draft
        .edit(
            "edit",
            Some("profile"),
            &json!({"params":{
                "holdingTabs":true,"tabPlacement":"positions","tabWidth":3,"tabHeight":1,
                "tabPositions":[[-20.,-40.],[20.,-40.]]
            }}),
            None,
            &part,
        )
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(
        native.operations[0].overrides["tabs"],
        json!({
            "placement":"positions","width":3,"height":1,"positions":[[-20.,-40.],[20.,-40.]]
        })
    );
    assert!(draft.limitations_details().is_empty());
    draft
        .edit(
            "edit",
            Some("profile"),
            &json!({"params":{"holdingTabs":false}}),
            None,
            &part,
        )
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(
        native.operations[0].overrides.get("tabs"),
        Some(&Value::Null)
    );
}
