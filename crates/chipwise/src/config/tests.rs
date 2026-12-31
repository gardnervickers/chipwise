mod reimport;
mod reindex;
use super::*;
use chipwise_cam::spec::OpKind;

fn plan_for_part(part: &Part, job: Job) -> Result<Planned, String> {
    chipwise_cam::Planner::default().plan_with_stock_checks(part, job, crate::plan::registry())
}

fn example_part() -> Part {
    Part {
        model: None,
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
fn removing_a_surface_assignment_can_keep_others_in_saved_order() {
    let mut draft = Draft::new("example.step", "test-part");
    let mut op = Operation::new(OpKind::FlatFinish);
    op.id = "finish".into();
    op.group_overrides = serde_json::from_value(json!([
        {"selector":{"faces":[10]},"params":{"additionalAxialStock":0.0}},
        {"selector":{"faces":[10,20]},"params":{"additionalAxialStock":0.3}},
        {"selector":{"faces":[30]},"params":{"additionalAxialStock":0.2}},
    ]))
    .unwrap();
    draft.engine.operations.push(op);

    let changed = json!([{"selector":{"faces":[10]},"params":{"additionalAxialStock":0.1}}]);
    assert!(
        draft
            .replace_group_overrides("finish", &changed, None, &example_part())
            .is_err()
    );
    let reordered = json!([
        {"selector":{"faces":[10,20]},"params":{"additionalAxialStock":0.3}},
        {"selector":{"faces":[10]},"params":{"additionalAxialStock":0.0}},
    ]);
    assert!(
        draft
            .replace_group_overrides("finish", &reordered, None, &example_part())
            .is_err()
    );
    assert_eq!(draft.engine.operations[0].group_overrides.len(), 3);

    // A browser may serialize a saved zero as an integer.
    let remaining = json!([{"selector":{"faces":[10]},"params":{"additionalAxialStock":0}}]);
    draft
        .replace_group_overrides("finish", &remaining, None, &example_part())
        .unwrap();
    assert_eq!(
        json!(&draft.engine.operations[0].group_overrides),
        remaining
    );
}

#[test]
fn saved_feature_scopes_survive_prepare_and_clear_without_reappearing() {
    let part = example_part();
    for (kind, filter) in [
        ("slot", "allSlots"),
        ("counterbore", "allCounterbores"),
        ("drill", "allHoles"),
        ("threadMill", "allThreads"),
    ] {
        let mut draft = Draft::new("plate.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        let body = json!({"kind":kind,"setup":"top","targets":{"filter":filter}});
        let added = draft.edit("add", None, &body, None, &part).unwrap();
        let id = added["opId"].as_str().unwrap();
        let mut draft: Draft = serde_json::from_value(json!(draft)).unwrap();
        let saved = draft.prepare(&part).unwrap();
        let op = &saved.operations[0];
        assert_eq!(
            op.kind.spec().targets.feature_scope().unwrap().as_str(),
            filter
        );
        assert_eq!(json!(op.targets)["filter"], filter);
        draft
            .edit("edit", Some(id), &json!({"targets":{}}), None, &part)
            .unwrap();
        let cleared = draft.prepare(&part).unwrap();
        assert!(
            cleared.operations[0]
                .targets
                .as_ref()
                .unwrap()
                .filter
                .is_none()
        );
    }
    assert!(decode_targets(&json!({"filter":"allFeatures"})).is_err());
}

#[test]
fn drill_option_ownership_follows_the_dispatch_kind_on_add_and_later_edits() {
    let part = example_part();
    let mut draft = Draft::new("plate.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let pilot = fields::PILOT_DIAMETER.client;
    // The dedicated pilot drill and the general hole operation are both
    // presented as Drill. Only the former consumes a pilot diameter.
    for (kind, accepts) in [("drilling", true), ("drill", false), ("holes", false)] {
        let body = json!({"kind":kind,"setup":"top","enabled":false});
        let step = draft.edit("add", None, &body, None, &part).unwrap();
        let id = step["opId"].as_str().unwrap();
        for (key, value, valid) in [
            (pilot, 5.8, accepts),
            (pilot, 0., false),
            ("feed", 215., true),
            ("feed", -1., false),
        ] {
            let params = json!({(key):value});
            for (action, target, request) in [
                ("add", None, json!({"kind":kind,"params":params})),
                ("edit", Some(id), json!({"params":params})),
            ] {
                let checked = draft.check_options(action, target, &request);
                assert_eq!(
                    checked.is_ok(),
                    valid,
                    "{action} {kind} {params} {checked:?}"
                );
            }
        }
    }
}

#[test]
fn native_hole_settings_survive_preparation_and_subsequent_edits() {
    let part = example_part();
    for (kind, field, first, second) in [
        (OpKind::Drilling, &fields::PILOT_DIAMETER, 5.8, 5.9),
        (OpKind::Drilling, &fields::CHIP_BREAK, 0.2, 0.15),
        (OpKind::Spot, &fields::SPOT_DIAMETER, 3., 2.4),
        (OpKind::Tap, &fields::TAP_DRILL, 4.2, 4.25),
        (OpKind::Tap, &fields::TAP_LEAD, 0.8, 0.),
    ] {
        let mut draft = Draft::new("plate.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        let request = json!({"kind":kind, "setup":"top", "params":{(field.client):first}});
        draft.check_options("add", None, &request).unwrap();
        let result = draft.edit("add", None, &request, None, &part).unwrap();
        let id = result["opId"].as_str().unwrap();
        let check = |draft: &Draft, expected| {
            let prepared = draft.prepare(&part).unwrap();
            assert_eq!(prepared.operations[0].kind, kind);
            assert_eq!(
                prepared.operations[0].overrides.get(field.native),
                Some(&json!(expected)),
                "{}",
                field.client
            );
        };
        check(&draft, first);
        let edit = json!({"params":{(field.client):second}});
        draft.check_options("edit", Some(id), &edit).unwrap();
        draft.edit("edit", Some(id), &edit, None, &part).unwrap();
        let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
        check(&restored, second);
        let invalid = json!({"params":{(field.client):-0.1}});
        assert!(
            restored.check_options("edit", Some(id), &invalid).is_err(),
            "{}",
            field.client
        );
    }
}

#[test]
fn copies_get_distinct_visible_names_and_keep_their_source_geometry() {
    let part = example_part();
    for (kind, label) in [
        ("wrapped_pocket", None),
        ("adaptive", Some("仕".repeat(OPERATION_NAME_LIMIT))),
    ] {
        let mut draft = Draft::new("drum.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        let request = json!({"kind":kind, "setup":"top"});
        let result = draft.edit("add", None, &request, None, &part).unwrap();
        let id = result["opId"].as_str().unwrap();
        if let Some(name) = &label {
            draft
                .edit("edit", Some(id), &json!({"name":name}), None, &part)
                .unwrap();
        }
        let source = draft.engine.operations[0].clone();
        let original = catalog::operation_display_name(Some(&draft), &source, &Value::Null);
        for _ in 0..2 {
            draft
                .edit("duplicate", Some(id), &json!({}), None, &part)
                .unwrap();
        }
        let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
        let names: Vec<_> = restored
            .engine
            .operations
            .iter()
            .map(|op| {
                assert_eq!(json!(op.targets), json!(source.targets));
                catalog::operation_display_name(Some(&restored), op, &Value::Null)
            })
            .collect();
        assert_eq!(names[0], original);
        assert!(
            names.iter().any(|name| name.ends_with(" copy")),
            "{names:?}"
        );
        assert!(
            names.iter().any(|name| name.ends_with(" copy 2")),
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .all(|name| name.chars().count() <= OPERATION_NAME_LIMIT)
        );
    }
}

#[test]
fn between_passes_is_pinned_only_when_requested_and_can_be_cleared() {
    let part = example_part();
    let mut draft = Draft::new("plate.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let mut add = |kind, params| {
        let body = json!({"kind":kind, "setup":"top", "enabled":false, "params":params});
        draft.edit("add", None, &body, None, &part).unwrap()["opId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let unpinned = add("adaptive", json!({}));
    let low = add("adaptive", json!({"heights":{"retraction":"minimum"}}));
    let full = add("adaptive", json!({"heights":{"retraction":"full"}}));
    let auto = add("adaptive", json!({"heights":{}}));
    assert!(!draft.ops[&unpinned].params.contains_key("heights"));
    assert_eq!(
        draft.ops[&low].params["heights"],
        json!({"retraction":"minimum"})
    );
    assert_eq!(
        draft.ops[&full].params["heights"],
        json!({"retraction":"full"})
    );
    assert_eq!(draft.ops[&auto].params["heights"], json!({}));
    draft
        .edit(
            "edit",
            Some(&low),
            &json!({"reset":["heights"]}),
            None,
            &part,
        )
        .unwrap();
    let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
    assert!(!restored.ops[&low].params.contains_key("heights"));
    assert_eq!(restored.ops[&full].params["heights"]["retraction"], "full");
}

#[test]
fn inserting_a_path_claims_its_place_in_both_the_draft_and_native_job() {
    let part = example_part();
    let mut base = Draft::new("order.step", &part.sha256);
    base.add_setup("top", None).unwrap();
    for (order, kind) in [OpKind::Facing, OpKind::FlatFinish].into_iter().enumerate() {
        base.engine.operations.push(Operation {
            id: format!("op-{order}"),
            setup: "top".into(),
            order: Some(order as u32),
            targets: Some(OperationTargets::default()),
            ..Operation::new(kind)
        });
    }
    assert!(base.prepare(&part).unwrap().prefs.keep_operation_order);
    for (action, source, body, expected) in [
        ("add", None, json!({"kind":"drill","setup":"top"}), 2),
        (
            "add",
            None,
            json!({"kind":"roughing","setup":"top","before":"op-0"}),
            0,
        ),
        ("duplicate", Some("op-0"), json!({}), 1),
    ] {
        let mut draft = base.clone();
        let result = draft.edit(action, source, &body, None, &part).unwrap();
        let made = result["opId"].as_str().unwrap();
        let mut order = vec!["op-0", "op-1"];
        order.insert(expected, made);
        assert_eq!(draft.visible_in_setup("top"), order);
        assert!(draft.engine.prefs.keep_operation_order);
        let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
        let job = restored.prepare(&part).unwrap();
        assert!(job.prefs.keep_operation_order);
        let mut ops = job.operations;
        ops.sort_by_key(|op| op.order);
        assert_eq!(
            ops.iter().map(|op| op.id.as_str()).collect::<Vec<_>>(),
            order
        );
    }
}

#[test]
fn planar_pattern_edits_replace_saved_linking() {
    let part = example_part();
    for kind in [OpKind::Facing, OpKind::FlatFinish] {
        let mut draft = Draft::new("coupon.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        let mut op = Operation {
            id: "cut".into(),
            setup: "top".into(),
            ..Operation::new(kind)
        };
        op.overrides.insert("linking".into(), json!("one-way"));
        draft.engine.operations.push(op);
        let edit = draft.ops.entry("cut".into()).or_default();
        edit.params.insert("linking".into(), json!("oneWay"));

        let prepared = draft.prepare(&part).unwrap();
        assert_eq!(prepared.operations[0].overrides["linking"], "oneWay");

        draft
            .edit_op(Some(&part), "cut", &json!({"params":{"pattern":"zigzag"}}))
            .unwrap();
        let prepared = draft.prepare(&part).unwrap();
        assert_eq!(prepared.operations[0].overrides["pattern"], "zigzag");
        assert!(!prepared.operations[0].overrides.contains_key("linking"));
        assert!(!draft.ops["cut"].params.contains_key("linking"));

        draft
            .edit_op(
                Some(&part),
                "cut",
                &json!({"params":{"pattern":"parallel","linking":"oneWay"}}),
            )
            .unwrap();
        let prepared = draft.prepare(&part).unwrap();
        assert_eq!(prepared.operations[0].overrides["linking"], "oneWay");

        draft
            .edit_op(Some(&part), "cut", &json!({"reset":["pattern"]}))
            .unwrap();
        assert!(
            draft.prepare(&part).unwrap().operations[0]
                .overrides
                .is_empty()
        );
    }
}

#[test]
fn withdrawn_methods_cannot_be_added_copied_or_selected() {
    let part = example_part();
    let mut draft = Draft::new("coupon.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    draft.engine.operations.push(Operation {
        id: "face".into(),
        setup: "top".into(),
        ..Operation::new(OpKind::Facing)
    });
    let cases = [
        ("restRough", OpKind::RestRough, "clear_material", "rest"),
        (
            "steepShallow",
            OpKind::SteepShallowFinish,
            "finish_faces",
            "steep_shallow",
        ),
        ("scallop", OpKind::ScallopFinish, "finish_faces", "scallop"),
        (
            "rotary_rough",
            OpKind::RotaryRough,
            "clear_material",
            "rotary_rough",
        ),
    ];
    for (client, native, command, method) in cases {
        for kind in [client, native.as_str()] {
            let body = json!({"kind":kind, "setup":"top"});
            let error = draft.edit("add", None, &body, None, &part).unwrap_err();
            assert_eq!(error, spec::picker::WITHDRAWN_REASON);
        }
        let edit = json!({"command":command, "method":method});
        let error = draft.change_method("face", &edit).unwrap_err();
        assert_eq!(error, spec::picker::WITHDRAWN_REASON);
        assert_eq!(draft.engine.operations.len(), 1);
        assert_eq!(draft.engine.operations[0].kind, OpKind::Facing);

        draft.engine.operations.push(Operation {
            id: "saved".into(),
            setup: "top".into(),
            ..Operation::new(native)
        });
        let error = draft
            .edit("duplicate", Some("saved"), &json!({}), None, &part)
            .unwrap_err();
        assert_eq!(error, spec::picker::WITHDRAWN_REASON);
        assert_eq!(draft.engine.operations.len(), 2);
        assert_eq!(draft.engine.operations.pop().unwrap().kind, native);
    }
}

#[test]
fn changing_products_reports_the_stock_pick_that_becomes_the_part() {
    use chipwise_cam::{analyse_step, analyse_step_product, bodies};

    let step = include_bytes!("../../../../cam/fixtures/coupons/bodies-assembly.step");
    let plate = analyse_step(step).unwrap();
    let products = bodies::bodies(&plate);
    let at = |z: f64| {
        products
            .iter()
            .find(|body| body.bounds.is_some_and(|b| (b.min[2] - z).abs() < 1e-6))
            .unwrap()
    };
    let (stock, fixture) = (at(-1.), at(-6.));
    let mut draft = Draft::new("assembly.step", &plate.sha256);
    draft.add_setup("top", None).unwrap();
    draft.engine.bodies.stock = Some(stock.id.clone());
    draft.engine.bodies.fixture = Some(fixture.id.clone());

    let block = analyse_step_product(step, stock.product).unwrap();
    let (next, report) = draft.reimport(&plate, &block);
    let next = next.expect("a dropped body role is cleared");
    assert_eq!(next.engine.setups[0].id, "top");
    assert_eq!(next.engine.bodies.stock, None);
    assert_eq!(next.engine.bodies.fixture, Some(fixture.id.clone()));
    assert_eq!(
        report["detached"],
        json!([{"kind":"body", "id":"stock", "picks":[stock.id]}])
    );
}

#[test]
fn rotary_orientation_can_be_authored_restored_and_cleared() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "generated".into(),
        setup: "top".into(),
        ..Operation::new(OpKind::Facing)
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
    let mut restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
    let job = restored.prepare(&part).unwrap();
    assert_eq!(job.operations.len(), 1);
    assert_eq!(
        serde_json::to_value(&job.operations[0].orientation).unwrap(),
        rotary
    );

    let axis = json!({"kind":"tool_axis","axis":[0.0,0.6,0.8]});
    restored
        .edit_op(None, "generated", &json!({"orientation":axis}))
        .unwrap();
    let malformed = json!({"orientation":{"kind":"tool_axis","axis":[0,1]}});
    assert!(restored.edit_op(None, "generated", &malformed).is_err());
    assert_eq!(
        serde_json::to_value(&restored.engine.operations[0].orientation).unwrap(),
        axis
    );
    restored
        .edit_op(None, "generated", &json!({"orientation":null}))
        .unwrap();
    assert!(
        restored.prepare(&part).unwrap().operations[0]
            .orientation
            .is_none()
    );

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
        .edit("settings", None, &json!({"stock":{"top":3.}}), None, &part)
        .unwrap();
    draft.add_setup("top", None).unwrap();
    draft
        .edit(
            "setupSettings",
            Some("top"),
            &json!({"wcs":"G55"}),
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
    draft.engine.setups[0].work_offset = "G54".into();
    draft.engine.setups[1].work_offset = "G54".into();
    draft.engine.setups[1].origin.reference = Reference::Part;
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.setups[0].work_offset, "G54");
    assert!(native.setups[1].work_offset.is_empty());
    assert_eq!(native.setups[1].origin.reference, Reference::Part);
    assert_eq!(native.setups[2].work_offset, "G56");
}

#[test]
fn rotary_axis_and_round_stock_replacement_apply_as_one_edit() {
    use chipwise_cam::{BarAxis, Size, Stock};

    let part = example_part();
    let centre: [f64; 3] = std::array::from_fn(|i| (part.bbox.min[i] + part.bbox.max[i]) / 2.);
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.settings["machine"]["profileId"] = json!("xyza-table");
    draft.add_setup("top", Some("vise")).unwrap();
    draft
        .edit(
            "setupEdit",
            Some("top"),
            &json!({
                "fixture":"none", "chuck":{}, "threeAxis":false,
                "rotaryAxis":{"point":centre,"direction":[1,0,0]},
                "stock":{"mode":"cylinder","axis":"x","grow":2,"ends":1}
            }),
            None,
            &part,
        )
        .unwrap();
    let previous = draft.settings["stock"].clone();
    let too_narrow = draft.edit(
        "setupEdit",
        Some("top"),
        &json!({
            "x":{"direction":[0,1,0]},
            "rotaryAxis":{"point":centre,"direction":[0,1,0]},
            "stock":{"mode":"cylinder","axis":"y","diameter":0.001}
        }),
        None,
        &part,
    );
    assert!(too_narrow.unwrap_err().contains("narrower than the part"));
    assert_eq!(draft.settings["stock"], previous);
    assert_eq!(
        draft.setup_settings["top"]["rotaryAxis"]["direction"],
        json!([1, 0, 0])
    );
    draft
        .edit(
            "setupEdit",
            Some("top"),
            &json!({
                "x":{"direction":[0,1,0]},
                "rotaryAxis":{"point":centre,"direction":[0,1,0]},
                "stock":{"mode":"cylinder","axis":"y","grow":2,"ends":1}
            }),
            None,
            &part,
        )
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    assert!(matches!(
        job.stock,
        Stock::Round {
            axis: BarAxis::Y,
            diameter: Size::Grow(2.),
            ..
        }
    ));
    assert_eq!(job.setups[0].rotary_axis.unwrap().direction, [0., 1., 0.]);
    assert!(job.setups[0].chuck.is_some());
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
    let mut restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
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

    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    draft.settings["workholding"] = json!("plate");
    draft.engine.setups.push(Setup {
        fixture: Some(SetupFixture::Vise),
        ..Setup::default()
    });
    draft.setup_fixtures.insert("top".into(), "vise".into());

    let prepared = draft.prepare(&part).unwrap();
    let planned = plan_for_part(&part, prepared).unwrap();
    draft.reconcile(&planned);
    let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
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
        ..Operation::new(OpKind::Facing)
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
    // The invalid speed travels with its operation only so the planner can
    // refuse that operation by name; it never reaches a cut.
    assert_eq!(native.operations[0].overrides["spindle_rpm"], -5);
    assert_eq!(
        authoring::option_problem(&native.operations[0]).as_deref(),
        Some("Spindle: Enter a positive number.")
    );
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
    let draft = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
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
        "items":[
            {"id":"jaw-stop","name":"Jaw stop","kind":"box","min":[3,4,1],"max":[6,7,5],"appliesTo":["operation-1"]},
            {"id":"datum","kind":"keepout","corner":"-X-Y","size":[8,9],"depth":2}
        ]
    });
    draft
        .edit("fixtures", None, &fixture_edit, None, &part)
        .unwrap();
    let native = serde_json::to_value(draft.prepare(&part).unwrap().fixtures).unwrap();
    assert_eq!(native["items"][0]["name"], "Jaw stop");
    assert_eq!(native["items"][0]["appliesTo"], json!(["operation-1"]));
    assert_eq!(native["items"][1]["corner"], "-X-Y");
    assert_eq!(native["items"][1]["depth"], 2.);

    let mut invalid = fixture_edit.clone();
    invalid["items"][0]["max"] = json!([2, 3, 0]);
    assert!(draft.edit("fixtures", None, &invalid, None, &part).is_err());
    // A vise belongs to a setup, never to the job (#45).
    invalid = fixture_edit.clone();
    invalid["vise"] = json!({"gripDepth":6});
    let error = draft
        .edit("fixtures", None, &invalid, None, &part)
        .unwrap_err();
    assert!(error.contains("each setup"), "{error}");
    assert_eq!(draft.fixtures, fixture_edit);
}

#[test]
fn corner_blend_override_survives_projection_and_clears_to_profile() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    for value in [json!(0.05), json!("unbounded"), Value::Null] {
        draft
            .edit(
                "settings",
                None,
                &json!({"machine":{"cornerBlendMm":value}}),
                None,
                &part,
            )
            .unwrap();
        draft.engine = draft.prepare(&part).unwrap();
        assert_eq!(
            serde_json::to_value(draft.engine.machine_overrides.corner_blend_mm).unwrap(),
            value
        );
    }
    for value in [json!(0), json!(-1), json!("unlimited")] {
        assert!(
            draft
                .edit(
                    "settings",
                    None,
                    &json!({"machine":{"cornerBlendMm":value}}),
                    None,
                    &part
                )
                .is_err()
        );
    }
}

#[test]
fn settings_patch_projects_e3_job_fields() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    assert_eq!(draft.settings["coolant"], "off");
    draft
        .edit(
            "settings",
            None,
            &json!({
                "material":"acetal",
                "machine":{"profileId":"generic-vmc-linuxcnc","powerKw":0.8,"rpmMin":6000.,"rpmMax":24000.,"maxFeed":1200.,"rigidTap":true},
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
    // A job has no zero or work offset of its own; its setups do.
    assert!(
        draft
            .edit("settings", None, &json!({"wcs":"G55"}), None, &part)
            .is_err()
    );
    assert!(matches!(
        prepared.stock,
        Stock::Bounds {
            min: [-65., -45., -1.],
            max: [65., 45., 28.]
        }
    ));
    assert!(prepared.tools.restrict);
    assert_eq!(prepared.tools.allowed, ["T1"]);
    assert_eq!(prepared.tools.shortest_stickout, Some(false));
    assert_eq!(prepared.prefs.plastic_finish, Some(false));
    assert!(matches!(prepared.coolant, Coolant::Off));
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
        ..Operation::new(OpKind::OutsideProfile)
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
    assert!(
        draft
            .edit("duplicate", Some("profile"), &json!({}), None, &part)
            .unwrap_err()
            .contains("Contour containment")
    );
    draft
        .edit_op(None, "profile", &json!({"reset":["containment"]}))
        .unwrap();
    assert!(
        draft.prepare(&part).unwrap().operations[0]
            .overrides
            .is_empty()
    );
}

#[test]
fn flat_finish_containment_reaches_the_planner_until_cleared() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "floor".into(),
        ..Operation::new(OpKind::FlatFinish)
    });
    let rectangle = json!({"minX":0,"maxX":10,"minY":0,"maxY":10});
    draft
        .edit_op(None, "floor", &json!({"params":{"containment":rectangle}}))
        .unwrap();
    assert_eq!(
        draft.prepare(&part).unwrap().operations[0].overrides["containment"],
        rectangle
    );
    draft
        .edit_op(None, "floor", &json!({"reset":["containment"]}))
        .unwrap();
    assert!(
        draft.prepare(&part).unwrap().operations[0]
            .overrides
            .is_empty()
    );
}

#[test]
fn explicit_tab_positions_reach_native_contour_and_can_be_reset() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "profile".into(),
        ..Operation::new(OpKind::OutsideProfile)
    });
    draft
        .edit(
            "edit",
            Some("profile"),
            &json!({"params":{
                "holdingTabs":true,"tabPlane":"center","tabPlacement":"positions","tabWidth":3,"tabHeight":1,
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
            "plane":"center","placement":"positions","width":3,"height":1,"shape":"rectangle","positions":[[-20.,-40.],[20.,-40.]]
        })
    );
    draft
        .edit_op(None, "profile", &json!({"params":{"tabShape":"triangle"}}))
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(
        native.operations[0].overrides["tabs"],
        json!({
            "plane":"center","placement":"positions","width":3,"height":1,"shape":"triangle","positions":[[-20.,-40.],[20.,-40.]]
        })
    );
    assert!(draft.limitations_details().is_empty());
    draft
        .edit_op(None, "profile", &json!({"reset":["tabPlane"]}))
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(
        native.operations[0].overrides["tabs"],
        json!({
            "placement":"positions","width":3,"height":1,"shape":"triangle","positions":[[-20.,-40.],[20.,-40.]]
        })
    );
    for (params, input) in [
        (
            json!({"tabPlacement":"spacing","tabSpacing":22}),
            json!({"spacing_mm":22}),
        ),
        (
            json!({"tabPlacement":"auto","tabCount":5}),
            json!({"count":5}),
        ),
        (
            json!({"tabPlacement":"positions"}),
            json!({"positions":[[-20.,-40.],[20.,-40.]]}),
        ),
    ] {
        draft
            .edit_op(None, "profile", &json!({"params":params}))
            .unwrap();
        let native = draft.prepare(&part).unwrap();
        let tabs = &native.operations[0].overrides["tabs"];
        for key in ["spacing_mm", "count", "positions"] {
            assert_eq!(tabs.get(key), input.get(key), "{params}");
        }
    }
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

#[test]
fn explicit_tab_plane_edit_preserves_native_spacing_without_placement() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    let mut op = Operation {
        id: "profile".into(),
        ..Operation::new(OpKind::OutsideProfile)
    };
    op.overrides
        .insert("tabs".into(), json!({"spacing_mm":22,"width":2,"height":3}));
    draft.engine.operations.push(op);
    draft
        .edit_op(None, "profile", &json!({"params":{"tabPlane":"center"}}))
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    assert_eq!(
        job.operations[0].overrides["tabs"],
        json!({"plane":"center","placement":"spacing","spacing_mm":22,"width":2,"height":3,"shape":"rectangle"})
    );
}

#[test]
fn finishing_parameters_require_one_supported_boundary_and_ordered_limits() {
    let legacy = json!({"minX":1,"maxX":6,"minY":2,"maxY":8});
    let mut draft = Draft::new("cube.step", "test-part");
    let finish_kinds = ["parallel_finish", "waterline_finish", "scallop_finish"];
    let rest_kinds = ["rest_rough", "rest", "pencil"];
    for kind in finish_kinds.into_iter().chain(rest_kinds).chain(["facing"]) {
        draft.engine.operations.push(Operation {
            id: kind.into(),
            setup: "top".into(),
            ..Operation::new(kind.parse().unwrap())
        });
    }
    let sources = [
        json!({"kind":"rectangle","minX":1,"maxX":6,"minY":2,"maxY":8}),
        json!({"kind":"edgeLoop","edges":["edge-0","edge-2"]}),
        json!({"kind":"silhouette"}),
    ];
    for kind in finish_kinds {
        for source in &sources {
            for mode in ["inside", "center", "on", "exterior_only", "overhang"] {
                draft
                    .edit_op(None, kind, &json!({"params":{"containment":legacy}}))
                    .unwrap();
                let boundary = json!({"source":source,"mode":mode,"offset":-0.25});
                let limits =
                    json!({"boundary":boundary,"avoid":[],"height":{"bottom":-1},"slopeMax":90});
                draft
                    .edit_op(None, kind, &json!({"params":limits}))
                    .unwrap();
                let edit = &draft.ops[kind];
                assert!(!edit.params.contains_key("containment"));
                assert_eq!(edit.params["boundary"], boundary);
            }
        }
        for invalid in [
            json!({"boundary":[]}),
            json!({"boundary":{"mode":"inside","source":{"kind":"edgeLoop","edges":[]}}}),
            json!({"boundary":{"mode":"inside","source":{"kind":"edgeLoop","edges":["edge-01"]}}}),
            json!({"boundary":{"mode":"inside","source":{"kind":"edgeLoop","edges":["edge-0","edge-0"]}}}),
            json!({"boundary":{"mode":"inside","source":{"kind":"rectangle","minX":2,"maxX":1,"minY":1,"maxY":2}}}),
            json!({"boundary":{"mode":"bogus","source":{"kind":"silhouette"}}}),
            json!({"boundary":{"mode":"inside","source":{"kind":"silhouette","edges":["edge-0"]}}}),
            json!({"boundary":{"mode":"center","source":{"kind":"silhouette"},"unknown":true}}),
            json!({"boundary":{"mode":"center","source":{"kind":"silhouette"}},"containment":legacy}),
            json!({"height":{"bottom":10,"top":-1}}),
            json!({"height":{}}),
            json!({"slopeMax":"steep", "slope_to_deg":75}),
            json!({"height":{"top":3,"advice":"ignore"}}),
            json!({"avoid":{"name":"zone"}}),
            json!({"avoid":[{"name":"zone","faces":[],"unknown":true}]}),
            json!({"avoid":[{"name":"zone","faces":[]}]}),
            json!({"avoid":[{"name":"zone","faces":["face-01"]}]}),
            json!({"avoid":[{"name":"","faces":["face-0"]}]}),
            json!({"avoid":[{"name":"zone","faces":["face-0"],"clearance":-1}]}),
            json!({"avoid":[{"name":"native","geometry":{"faces":[]}}]}),
        ] {
            let mut candidate = draft.clone();
            assert!(
                candidate
                    .edit_op(None, kind, &json!({"params":invalid}))
                    .is_err(),
                "{invalid}"
            );
        }
    }
    for kind in rest_kinds {
        let limits = json!({
            "containment":legacy,
            "avoid":[{"name":"Keep clear","faces":["face-0"]}],
            "height":{"bottom":-1,"top":3},
            "slopeMax":85,
        });
        draft
            .edit_op(None, kind, &json!({"params":limits}))
            .unwrap();
        assert_eq!(draft.ops[kind].params, *limits.as_object().unwrap());
        let mut candidate = draft.clone();
        assert!(
            candidate
                .edit_op(
                    None,
                    kind,
                    &json!({"params":{"boundary":{"mode":"on","source":{"kind":"silhouette"}}}}),
                )
                .is_err()
        );
    }
    for key in ["boundary", "containment", "avoid", "height", "slopeMax"] {
        assert!(
            draft
                .edit_op(None, "facing", &json!({"params":{key:0}}))
                .is_err(),
            "{key}"
        );
    }
}

#[test]
fn conflicting_saved_slope_spellings_survive_projection_and_reset_together() {
    let part = example_part();
    for native_only in [false, true] {
        let mut draft = Draft::new("part.step", &part.sha256);
        let fields = json!({"slopeMax":"steep","slope_to_deg":null});
        let mut op = Operation {
            id: "finish".into(),
            ..Operation::new(OpKind::ParallelFinish)
        };
        if native_only {
            op.overrides = fields.as_object().unwrap().clone();
        } else {
            draft.ops.entry(op.id.clone()).or_default().params =
                fields.as_object().unwrap().clone();
        }
        draft.engine.operations.push(op);
        let native = draft.prepare(&part).unwrap();
        let projected = &native.operations[0];
        let issues = selection_issues(projected, None, Some(&part));
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].0, "slope_to_deg");
        assert!(issues[0].1.contains("Conflicting"));
        assert!(
            draft
                .edit("duplicate", Some("finish"), &json!({}), None, &part)
                .is_err()
        );
        draft
            .edit_op(Some(&part), "finish", &json!({"reset":["slopeMax"]}))
            .unwrap();
        assert!(
            draft.prepare(&part).unwrap().operations[0]
                .overrides
                .is_empty()
        );
    }
}

/// A saved selection the planner must refuse reaches it from either layer of
/// the job file. The operation can still be renamed and disabled, cannot be
/// duplicated, and is clean again once the named settings are reset.
#[test]
fn invalid_saved_selections_reach_the_planner_and_reset_from_either_layer() {
    let part = Part {
        analysis: json!({"faces":[{"id":0}]}),
        ..example_part()
    };
    const ID: &str = "restricted";
    let finish = spec::targets::PARALLEL_FINISH;
    let boundary = json!({"source":{"kind":"silhouette"},"mode":"inside"});
    let rectangle = json!({"minX":1,"maxX":6,"minY":2,"maxY":8});
    for (kind, fields, refused) in [
        (finish, json!({"boundary":[]}), vec!["boundary"]),
        (
            spec::targets::FACING,
            json!({"boundary":boundary}),
            vec!["boundary"],
        ),
        (
            finish,
            json!({"boundary":boundary,"containment":rectangle}),
            vec!["boundary", "containment"],
        ),
        (
            finish,
            json!({"height":{"bottom":10,"top":1}}),
            vec!["height"],
        ),
        (finish, json!({"avoid":{"name":"Side"}}), vec!["avoid"]),
        (finish, json!({"slopeMax":"steep"}), vec!["slope_to_deg"]),
        // These deserialize but cannot resolve against this part.
        (
            finish,
            json!({"avoid":[{"name":"Lost face","faces":["face-9999"]}],"slopeMin":-1}),
            vec!["avoid", "slope_from_deg"],
        ),
    ] {
        for native_only in [false, true] {
            let mut saved = Draft::new("part.step", &part.sha256);
            let mut op = Operation {
                id: ID.into(),
                setup: "top".into(),
                ..Operation::new(kind)
            };
            let case = format!("{kind} {fields} native_only={native_only}");
            let fields = fields.as_object().unwrap().clone();
            if native_only {
                op.overrides = fields
                    .into_iter()
                    .map(|(key, value)| {
                        let native = if key == "slopeMax" {
                            "slope_to_deg".into()
                        } else {
                            key
                        };
                        (native, value)
                    })
                    .collect();
            } else {
                saved.ops.entry(op.id.clone()).or_default().params = fields;
            }
            saved.engine.operations.push(op);
            let mut draft = read_draft(serde_json::to_value(&saved).unwrap()).unwrap();
            let issues = |draft: &Draft| -> Vec<&'static str> {
                draft
                    .prepare(&part)
                    .unwrap()
                    .operations
                    .iter()
                    .flat_map(|op| selection_issues(op, None, Some(&part)))
                    .map(|(key, _)| key)
                    .collect()
            };
            assert_eq!(issues(&draft), refused, "{case}");
            assert!(
                draft
                    .edit("duplicate", Some(ID), &json!({}), None, &part)
                    .is_err(),
                "{case}"
            );
            // Unrelated edits stay possible while the selection is refused.
            for body in [
                json!({"name":"Renamed"}),
                json!({"enabled":false}),
                json!({"enabled":true}),
            ] {
                draft
                    .edit_op(Some(&part), ID, &body)
                    .unwrap_or_else(|error| panic!("{case} {body}: {error}"));
            }
            assert_eq!(issues(&draft), refused, "{case}");
            let reset: Vec<_> = refused.iter().map(|key| client_param(key)).collect();
            draft
                .edit_op(Some(&part), ID, &json!({"reset":reset}))
                .unwrap();
            assert!(issues(&draft).is_empty(), "{case}");
            assert!(draft.ops[ID].params.is_empty(), "{case}");
            assert!(
                draft
                    .engine
                    .operations
                    .iter()
                    .all(|op| op.overrides.is_empty()),
                "{case}"
            );
        }
    }
}

#[test]
fn authored_dwell_maps_to_native_dwell_seconds() {
    let params = Map::new();
    let (with_dwell, without): (Vec<_>, Vec<_>) = engine_catalog()
        .iter()
        .filter(|operation| operation["available"] != false)
        .filter_map(|operation| operation["id"].as_str())
        .partition(|&kind| supports_parameter(kind, fields::DWELL.native));
    assert!(!with_dwell.is_empty() && !without.is_empty());
    for kind in with_dwell {
        assert_eq!(
            native_param(kind, fields::DWELL.client),
            Some(fields::DWELL.native),
            "{kind}"
        );
        assert!(
            !awaiting_param(kind, fields::DWELL.client, &json!(0.5), &params),
            "{kind}"
        );
    }
    for kind in without {
        assert_eq!(native_param(kind, fields::DWELL.client), None, "{kind}");
    }
}

/// No disabled item is regenerated on a settings edit or reopen.
#[test]
fn disabled_rows_remain_in_place_with_their_original_cause() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    for id in ["switched-off", "operator-off", "deleted", "off-by-hand"] {
        draft.engine.operations.push(Operation {
            id: id.into(),
            setup: "top".into(),
            enabled: id == "operator-off",
            status: Some(
                if id == "off-by-hand" {
                    "planned"
                } else {
                    "disabled"
                }
                .into(),
            ),
            reason: Some("Incoming stock stands 2.95 mm above the floor.".into()),
            ..Operation::new(OpKind::FlatFinish)
        });
    }
    draft
        .edit_op(None, "operator-off", &json!({"enabled":false}))
        .unwrap();
    draft
        .edit("delete", Some("deleted"), &json!({}), None, &part)
        .unwrap();
    let restored = read_draft(serde_json::to_value(&draft).unwrap()).unwrap();
    let statuses: Vec<_> = restored
        .prepare(&part)
        .unwrap()
        .operations
        .into_iter()
        .map(|op| (op.id, op.enabled, op.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("switched-off".into(), false, Some("disabled".into())),
            ("operator-off".into(), false, None),
            ("deleted".into(), false, None),
            ("off-by-hand".into(), false, None),
        ]
    );
}

/// A saved operation that does not plan from its job file stays listed as
/// refused through later plans and saves, until the operator deletes it.
#[test]
fn a_saved_operation_that_does_not_plan_stays_listed_as_refused() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut saved = Draft::new("cube.step", &part.sha256);
    let missing = "top-roughing-rest-0000000000000000";
    saved.engine.operations.push(Operation {
        id: missing.into(),
        setup: "top".into(),
        name: "Rough floor rest Z-11".into(),
        status: Some("planned".into()),
        ..Operation::new(OpKind::Roughing)
    });
    let mut draft = read_draft(serde_json::to_value(&saved).unwrap()).unwrap();
    let plan =
        |draft: &Draft| plan_for_part(&part, draft.prepare_for_plan(&part).unwrap()).unwrap();
    for _ in 0..2 {
        let planned = plan(&draft);
        assert!(planned.job.operations.iter().all(|op| op.id != missing));
        draft.reconcile(&planned);
        let op = draft
            .engine
            .operations
            .iter()
            .find(|op| op.id == missing)
            .expect("the unloaded operation stays listed");
        assert!(op.enabled);
        assert_eq!(op.status.as_deref(), Some("refused"));
        assert_eq!(op.reason.as_deref(), Some(UNLOADED_REASON));
        draft = read_draft(serde_json::to_value(&draft).unwrap()).unwrap();
    }
    draft
        .edit("delete", Some(missing), &json!({}), None, &part)
        .unwrap();
    let planned = plan(&draft);
    draft.reconcile(&planned);
    assert!(draft.unloaded.is_empty());
    assert!(
        draft
            .engine
            .operations
            .iter()
            .all(|op| op.id != missing || !op.enabled)
    );
}

#[test]
fn every_saved_row_keeps_its_order_even_without_overrides() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    for (index, id) in ["suggested", "ordered", "authored"].into_iter().enumerate() {
        draft.engine.operations.push(Operation {
            id: id.into(),
            setup: "top".into(),
            enabled: false,
            order: Some(7 + index as u32),
            targets: (id == "authored").then(OperationTargets::default),
            ..Operation::new(OpKind::FlatFinish)
        });
    }
    draft.ops.entry("ordered".into()).or_default().ordered = true;
    let orders: Vec<_> = draft
        .prepare(&part)
        .unwrap()
        .operations
        .into_iter()
        .map(|op| (op.id, op.order))
        .collect();
    assert_eq!(
        orders,
        [
            ("suggested".into(), Some(7)),
            ("ordered".into(), Some(8)),
            ("authored".into(), Some(9)),
        ]
    );
}

/// One bulk cutting edit applies to every operation in its scope that has
/// the value, names the ones it skipped, and changes nothing when any value
/// it would write is invalid.
#[test]
fn bulk_cutting_edits_apply_by_tool_selection_and_material_or_not_at_all() {
    let part = example_part();
    let mut draft = Draft::new("plate.step", &part.sha256);
    let milled = |id: &str, kind: &str, tool: &str| Operation {
        id: id.into(),
        name: id.into(),
        calculated: Some(json!({"tool": tool})),
        params: json!({
            "rpm": {"value": 6000.0}, "feed": {"value": 1200.0}, "plunge": {"value": 300.0},
        }),
        readouts: json!({"surfaceSpeed": 240.0, "chipLoad": 0.05}),
        ..Operation::new(kind.parse().unwrap())
    };
    let hole = |id: &str, tool: &str, cycle: &str| {
        let mut op = milled(id, "holes", tool);
        op.calculated = Some(json!({"tool": tool, "operation_kind": cycle}));
        op
    };
    draft.engine.operations = vec![
        milled(
            "face-1",
            chipwise_cam::spec::targets::FACING.as_str(),
            "em12",
        ),
        hole("bore-1", "em6", "bore"),
        milled(
            "profile-1",
            chipwise_cam::spec::targets::OUTSIDE_PROFILE.as_str(),
            "em6",
        ),
        hole("drill-1", "dr6", "drill"),
    ];
    let material = draft.settings["material"].clone();
    assert!(material.is_string());
    let edited = |draft: &Draft, id: &str, key: &str| {
        draft
            .ops
            .get(id)
            .and_then(|edit| edit.params.get(key))
            .and_then(Value::as_f64)
    };
    let bulk = |draft: &mut Draft, scope: Value, field: &str, value: f64| {
        draft.edit(
            "bulk_feeds",
            None,
            &json!({"scope": scope, "field": field, "value": value}),
            None,
            &part,
        )
    };

    // By tool: both operations that cut with it, and no other.
    let by_tool = bulk(&mut draft, json!({"tool": "em6"}), "feed", 600.).unwrap();
    assert_eq!(
        by_tool["bulkEdit"]["applied"],
        json!(["bore-1", "profile-1"])
    );
    assert_eq!(by_tool["bulkEdit"]["skipped"], json!([]));
    assert_eq!(edited(&draft, "bore-1", "feed"), Some(600.));
    assert_eq!(edited(&draft, "profile-1", "feed"), Some(600.));
    assert_eq!(edited(&draft, "face-1", "feed"), None);
    assert_eq!(edited(&draft, "drill-1", "feed"), None);

    // By selection.
    let selected = json!({"ops": ["face-1", "drill-1"]});
    bulk(&mut draft, selected.clone(), "rpm", 4500.).unwrap();
    assert_eq!(edited(&draft, "face-1", "rpm"), Some(4500.));
    assert_eq!(edited(&draft, "drill-1", "rpm"), Some(4500.));
    assert_eq!(edited(&draft, "bore-1", "rpm"), None);

    // Surface speed scales the planned 6000 rpm at 240 m/min to 320 m/min.
    bulk(&mut draft, json!({"ops": ["face-1"]}), "surfaceSpeed", 320.).unwrap();
    assert_eq!(edited(&draft, "face-1", "rpm"), Some(8000.));

    // Chip load scales the planned 1200 mm/min at 0.05 mm to 0.06 mm. A
    // drill feeds per revolution, so it is skipped and named.
    let chip = bulk(&mut draft, selected.clone(), "chipLoad", 0.06).unwrap();
    assert_eq!(chip["bulkEdit"]["applied"], json!(["face-1"]));
    assert_eq!(chip["bulkEdit"]["skipped"][0]["id"], "drill-1");
    assert_eq!(edited(&draft, "face-1", "feed"), Some(1440.));
    assert_eq!(edited(&draft, "drill-1", "feed"), None);

    // By material: every operation's speeds and feeds to 90%.
    let scaled = bulk(
        &mut draft,
        json!({"material": material}),
        "scaleSpeeds",
        90.,
    )
    .unwrap();
    assert_eq!(
        scaled["bulkEdit"]["applied"],
        json!(["face-1", "bore-1", "profile-1", "drill-1"])
    );
    for id in ["face-1", "bore-1", "profile-1", "drill-1"] {
        assert_eq!(edited(&draft, id, "rpm"), Some(5400.), "{id}");
        assert_eq!(edited(&draft, id, "feed"), Some(1080.), "{id}");
        assert_eq!(edited(&draft, id, "plunge"), Some(270.), "{id}");
    }
    let other = bulk(
        &mut draft,
        json!({"material": "unobtainium"}),
        "scaleSpeeds",
        90.,
    );
    assert_eq!(other.unwrap_err(), "Choose the job's current material.");

    // One invalid value stops the whole edit.
    let before = serde_json::to_value(&draft).unwrap();
    let invalid = bulk(&mut draft, selected, "feed", 1_000_000.).unwrap_err();
    assert!(invalid.contains("No operations were edited."), "{invalid}");
    assert_eq!(serde_json::to_value(&draft).unwrap(), before);
    let unknown = bulk(
        &mut draft,
        json!({"ops": ["face-1", "missing"]}),
        "rpm",
        5000.,
    );
    assert!(unknown.is_err());
    assert_eq!(serde_json::to_value(&draft).unwrap(), before);
}

#[test]
fn each_setup_keeps_its_own_vise() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    draft.add_setup("bottom", None).unwrap();
    let ids: Vec<String> = draft.engine.setups.iter().map(|s| s.id.clone()).collect();
    let set = |draft: &mut Draft, id: &str, vise: Value| {
        draft
            .edit(
                "setupSettings",
                Some(id),
                &json!({"vise":vise}),
                None,
                &part,
            )
            .unwrap();
    };
    set(&mut draft, &ids[1], json!({"jawWidth":100.0}));
    // A second value keeps the first; null clears one.
    set(&mut draft, &ids[1], json!({"gripDepth":8.0}));
    set(
        &mut draft,
        &ids[0],
        json!({"jawWidth":200.0, "clearance":2.0}),
    );
    set(&mut draft, &ids[0], json!({"clearance":null}));
    let native = draft.prepare(&part).unwrap();
    let vise = |index: usize| native.setups[index].vise.clone().unwrap();
    assert_eq!((vise(0).jaw_width, vise(0).grip_depth), (200.0, None));
    assert_eq!(vise(0).clearance, 1.0, "default clearance once cleared");
    assert_eq!((vise(1).jaw_width, vise(1).grip_depth), (100.0, Some(8.0)));
    let error = draft
        .edit(
            "setupSettings",
            Some(&ids[1]),
            &json!({"vise":{"jawWidth":-1}}),
            None,
            &part,
        )
        .unwrap_err();
    assert!(error.contains("vise.jawWidth"), "{error}");
}

#[test]
fn each_setup_states_its_own_fixture_clearance() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    draft.add_setup("bottom", None).unwrap();
    let ids: Vec<String> = draft.engine.setups.iter().map(|s| s.id.clone()).collect();
    draft
        .edit(
            "setupSettings",
            Some(&ids[1]),
            &json!({"fixtureClearance":2.5}),
            None,
            &part,
        )
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.setups[0].fixture_clearance, None);
    assert_eq!(native.setups[1].fixture_clearance, Some(2.5));
    let error = draft
        .edit(
            "setupSettings",
            Some(&ids[1]),
            &json!({"fixtureClearance":-1}),
            None,
            &part,
        )
        .unwrap_err();
    assert!(error.contains("fixture clearance"), "{error}");
}

#[test]
fn stock_construction_and_placement_survive_edit_and_reopen() {
    let mut part = example_part();
    part.bbox.max[2] = 20.;
    let mut draft = Draft::new("blank.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let placement = json!([
        {"anchor":"center","offset":1.}, {"anchor":"minus","offset":2.}, {"anchor":"plus","offset":1.}
    ]);
    draft
        .edit(
            "settings",
            None,
            &json!({"stock":{"mode":"box","extra":[4.,6.,5.],"placement":placement}}),
            None,
            &part,
        )
        .unwrap();
    let reopened = serde_json::to_vec(&draft).unwrap();
    let mut draft: Draft = serde_json::from_slice(&reopened).unwrap();
    let resolved = draft.prepare(&part).unwrap();
    let initial = resolved.stock.bounds(part.bbox).unwrap();
    assert_eq!(
        initial,
        Bounds {
            min: [-63., -42., -4.],
            max: [61., 44., 21.]
        }
    );

    draft
        .edit(
            "settings",
            None,
            &json!({"stock":{"extra":null,"size":[124.,86.,25.]}}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(
        draft
            .prepare(&part)
            .unwrap()
            .stock
            .bounds(part.bbox)
            .unwrap(),
        initial
    );
    draft
        .edit(
            "settings",
            None,
            &json!({"stock":{"size":[124.,86.,30.]}}),
            None,
            &part,
        )
        .unwrap();
    let resized = draft.prepare(&part).unwrap();
    assert_eq!(
        resized.stock.bounds(part.bbox).unwrap(),
        Bounds {
            min: [-63., -42., -9.],
            max: [61., 44., 21.]
        }
    );
    assert_eq!(draft.settings["stock"]["placement"], placement);
    assert_eq!(
        serde_json::to_value(&resized.setups[0].origin).unwrap(),
        serde_json::to_value(&resolved.setups[0].origin).unwrap()
    );

    let mut larger = part.bbox;
    larger.max[2] = 22.;
    let relative = resolved.stock.bounds(larger).unwrap();
    assert_eq!([relative.min[2], relative.max[2]], [-4., 23.]);
    let absolute = resized.stock.bounds(larger).unwrap();
    assert_eq!([absolute.min[2], absolute.max[2]], [-7., 23.]);
}

#[test]
fn stock_placement_refuses_outside_model_and_accounts_for_the_chuck() {
    let part = Bounds {
        min: [2., -3., -4.],
        max: [22., 3., 4.],
    };
    let outside = native_stock(
        &json!({
            "mode":"box","extra":[4.,0.,0.],"placement":[{"anchor":"center","offset":-3.},{},{}]
        }),
        part,
    )
    .unwrap();
    assert!(outside.bounds(part).unwrap_err().contains("enclose"));
    let mut bar = native_stock(
        &json!({
            "mode":"cylinder","axis":"x","grow":1.,"extraLength":5.,
            "axialPlacement":{"anchor":"plus","offset":1.}
        }),
        part,
    )
    .unwrap();
    let blank = bar.bar(part).unwrap().unwrap();
    assert_eq!([blank.start[0], blank.end[0]], [-2., 23.]);
    if let Stock::Round { stick_out, .. } = &mut bar {
        *stick_out = [4., 1.];
    }
    assert_eq!(bar.bar(part).unwrap().unwrap(), blank);
    if let Stock::Round { stick_out, .. } = &mut bar {
        stick_out.swap(0, 1);
    }
    assert!(bar.bar(part).unwrap_err().contains("chuck stick-out"));
}

/// A cylinder stock setting is a fixed diameter or a radial grow round the
/// part, never both.
#[test]
fn cylinder_stock_is_a_diameter_or_a_radial_grow() {
    let part = chipwise_cam::Bounds {
        min: [0., -3., -4.],
        max: [20., 3., 4.],
    };
    let grown = super::native_stock(
        &json!({"mode":"cylinder","axis":"x","grow":1.,"ends":2.}),
        part,
    )
    .unwrap();
    assert_eq!(
        grown,
        Stock::Round {
            axis: chipwise_cam::BarAxis::X,
            diameter: chipwise_cam::Size::Grow(1.),
            length: chipwise_cam::Size::Grow(2.),
            stick_out: [0.; 2],
            place: None,
        }
    );
    assert!((grown.bar(part).unwrap().unwrap().radius - 6.).abs() < 1e-12);
    for refused in [
        json!({"mode":"cylinder","axis":"x","grow":1.,"diameter":10.}),
        json!({"mode":"cylinder","axis":"x"}),
    ] {
        assert!(super::native_stock(&refused, part).is_err(), "{refused}");
    }
}

/// A fixed bar too short for the part and its stick-out from the chuck is
/// refused when the job is prepared, not left for every plan to fail on.
#[test]
fn a_bar_too_short_for_its_chuck_is_refused() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    draft.engine.setups.push(Setup {
        chuck: Some(serde_json::from_value(json!({})).unwrap()),
        ..Setup::default()
    });
    // The 25.4 mm cube and the chuck's 10 mm grip and 25 mm stick-out.
    let bar = |length: f64| json!({"mode":"cylinder","axis":"x","diameter":40.,"height":length});
    draft.settings["stock"] = bar(60.);
    let error = draft.prepare(&part).unwrap_err();
    assert!(error.contains("stick-out"), "{error}");
    draft.settings["stock"] = bar(61.);
    draft.prepare(&part).unwrap();
}

/// A vise grip the stock cannot take is refused with the range it can: the
/// 25.4 mm cube keeps 1 mm clear above the jaws.
#[test]
fn a_vise_grip_deeper_than_the_stock_allows_is_refused() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    draft.engine.setups.push(Setup::default());
    let height = {
        let job = draft.prepare(&part).unwrap();
        let frame =
            chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0]).unwrap();
        frame.stock.max[2] - frame.stock.min[2]
    };
    let grip = |depth: f64| {
        let mut draft = draft.clone();
        draft
            .edit(
                "setupSettings",
                Some(&draft.engine.setups[0].id.clone()),
                &json!({"vise":{"gripDepth":depth}}),
                None,
                &part,
            )
            .map(drop)
    };
    grip(height - 2.).unwrap();
    let error = grip(height).unwrap_err();
    assert!(
        error.contains(&format!("under {:.2} mm", height - 1.)),
        "{error}"
    );
}

fn shop_mill(id: &str, diameter: f64) -> Value {
    json!({
        "id":id, "name":"Shop end mill", "type":"end_mill", "diameter":diameter,
        "flutes":3, "flute_length":15.0, "overall_length":50.0, "shank_diameter":6.0,
        "stickout":20.0, "holder_diameter":20.0, "holder_length":30.0,
    })
}

#[test]
fn shop_pool_follows_the_saved_capture_until_refreshed() {
    let part = example_part();
    let mut draft = Draft::new("coupon.step", &part.sha256);
    let settings = json!({"tools":{"shopOnly":true}});
    let error = draft
        .edit("settings", None, &settings, None, &part)
        .unwrap_err();
    assert!(error.contains("no planning-compatible tools"), "{error}");
    draft.shop_tools = vec![shop_mill("em12", 5.)];
    draft
        .edit("settings", None, &settings, None, &part)
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    assert!(job.tools.restrict);
    let [selected] = job.tools.allowed.as_slice() else {
        panic!("expected one pool tool")
    };
    assert_ne!(selected, "em12");
    let available = chipwise_cam::effective_tool_library(&job).unwrap();
    assert_eq!(available["tools"][0]["id"], *selected);
    assert_eq!(available["tools"][0]["diameter"].as_f64(), Some(5.));
    let mut restored = read_draft(json!(draft)).unwrap();
    assert!(restored.shop_tools.is_empty());
    assert_eq!(
        restored.prepare(&part).unwrap().tools.allowed.as_slice(),
        [selected.as_str()]
    );
    restored.shop_tools = vec![shop_mill("em12", 6.)];
    restored
        .edit("settings", None, &settings, None, &part)
        .unwrap();
    assert_eq!(
        restored.prepare(&part).unwrap().tools.allowed.as_slice(),
        [selected.as_str()]
    );
    restored
        .edit(
            "settings",
            None,
            &json!({"tools":{"shopOnly":true},"refreshShopTools":true}),
            None,
            &part,
        )
        .unwrap();
    assert_ne!(
        restored.prepare(&part).unwrap().tools.allowed.as_slice(),
        [selected.as_str()]
    );
    restored
        .edit(
            "settings",
            None,
            &json!({"tools":{"shopOnly":false}}),
            None,
            &part,
        )
        .unwrap();
    assert!(!restored.prepare(&part).unwrap().tools.restrict);
}

#[test]
fn shop_tool_selection_survives_catalog_changes_and_number_reuse() {
    let part = example_part();
    let mut draft = Draft::new("coupon.step", &part.sha256);
    draft.engine.setups.push(Setup::default());
    for id in ["first", "second"] {
        draft.engine.operations.push(Operation {
            id: id.into(),
            setup: draft.engine.setups[0].id.clone(),
            ..Operation::new(OpKind::Facing)
        });
    }
    let mut initial = shop_mill("em12", 5.);
    let recipe = json!(cutting::CutRecipe::for_tool(&initial).unwrap());
    initial["recipe"] = recipe.clone();
    draft.shop_tools = vec![initial.clone()];
    let mut expected = initial.clone();
    expected["diameter"] = json!(5);
    let select = |draft: &mut Draft, op, expected| {
        draft.edit(
            "edit",
            Some(op),
            &json!({"shopTool":"em12","shopSnapshot":expected}),
            None,
            &part,
        )
    };
    select(&mut draft, "first", expected).unwrap();
    let first = draft.ops["first"].tool_id.clone().unwrap();
    assert_ne!(first, "em12");
    let mut revised = initial.clone();
    revised["diameter"] = json!(6);
    draft.shop_tools = vec![revised.clone()];
    let before = json!(draft);
    let stale = select(&mut draft, "second", initial).unwrap_err();
    assert!(stale.contains("changed"), "{stale}");
    assert_eq!(json!(draft), before);
    select(&mut draft, "second", revised.clone()).unwrap();
    let second = draft.ops["second"].tool_id.clone().unwrap();
    assert_ne!(first, second);
    let restored = read_draft(json!(draft)).unwrap();
    let job = restored.prepare(&part).unwrap();
    assert_eq!(job.operations[0].overrides["tool"], first);
    assert_eq!(job.operations[1].overrides["tool"], second);
    assert_eq!(json!(job.operations[0].recipe), recipe);
    let catalog = restored.tool_catalog().unwrap();
    let find = |id: &str| {
        catalog::rows(&catalog["tools"])
            .find(|tool| tool["id"] == id)
            .unwrap()
    };
    assert_eq!(find(&first)["diameter"].as_f64(), Some(5.));
    assert_eq!(find(&second)["diameter"].as_f64(), Some(6.));
    assert_eq!(find("em12")["diameter"].as_f64(), Some(12.));
    assert_ne!(find(&first)["number"], find(&second)["number"]);
    assert_ne!(find(&first)["number"], find("em12")["number"]);
    let copied = draft
        .edit(
            "copy_shop_tool",
            None,
            &json!({
                "shopTool":"em12", "shopSnapshot":revised,
            }),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(copied["toolId"], second);
    draft.shop_tools.clear();
    assert!(
        select(&mut draft, "first", revised)
            .unwrap_err()
            .contains("unavailable")
    );
    assert_eq!(draft.ops["first"].tool_id.as_deref(), Some(first.as_str()));
}

#[test]
fn workbench_catalog_serializes_axis_modes() {
    let kinds = catalog::libraries()["operationKinds"].as_array().unwrap();
    let schema = |kind: OpKind| {
        let choice = kinds
            .iter()
            .find(|choice| choice["nativeKind"] == kind.as_str())
            .unwrap_or_else(|| panic!("missing catalog operation {kind}"));
        &choice["schema"]
    };
    let rotary = ["xyza-table", "xyzac-table-table"];
    for (kind, chart, axis, machines) in [
        (
            OpKind::WrappedTrace,
            "cylinder",
            "solver-owned",
            &rotary[..],
        ),
        (
            OpKind::WrappedPocket,
            "cylinder",
            "solver-owned",
            &rotary[..],
        ),
        (OpKind::RotaryRough, "cylinder", "solver-owned", &rotary[..]),
        (OpKind::RotaryFinish, "cylinder", "radial", &rotary[..]),
        (
            OpKind::SwarfFinish,
            "plane",
            "solver-owned",
            &["xyz", "xyza-table", "xyzac-table-table"][..],
        ),
    ] {
        let cells = schema(kind)["app_supported"].as_array().unwrap();
        assert_eq!(cells.len(), machines.len(), "{kind}");
        for machine in machines {
            let cell = json!({"chart":chart, "axis":axis, "machine":machine});
            assert!(cells.contains(&cell), "{kind} is missing {cell}");
        }
    }
    for (kind, machines) in [
        (OpKind::Trace, &rotary[..]),
        (OpKind::SwarfFinish, &["xyzac-table-table"][..]),
    ] {
        let cells = &schema(kind)["capabilities"]["supported"];
        let cylinder: Vec<_> = catalog::rows(cells)
            .filter(|cell| cell["chart"] == "cylinder")
            .collect();
        assert_eq!(cylinder.len(), machines.len(), "{kind}");
        for machine in machines {
            let cell = json!({"chart":"cylinder", "axis":"solver-owned", "machine":machine});
            assert!(cylinder.contains(&&cell), "{kind} is missing {cell}");
        }
    }
}

#[test]
fn cutter_types_follow_the_method_even_before_picking_geometry() {
    let choices = catalog::operation_kinds();
    let types = |id: &str| {
        let choice = choices.iter().find(|choice| choice["id"] == id).unwrap();
        catalog::operation_schema(choice)["toolTypes"].clone()
    };
    assert_eq!(types("drill"), json!(["drill"]));
    assert_eq!(types("peck"), json!(["drill"]));
    assert_eq!(types("bore"), json!(["end_mill"]));
    assert_eq!(types("reaming"), json!(["reamer"]));
    assert_eq!(types("spot"), json!(["spot_drill"]));
    assert!(
        types("parallel")
            .as_array()
            .unwrap()
            .contains(&json!("end_mill"))
    );
}

#[test]
fn facing_offers_only_row_patterns() {
    let patterns = |kind: &str| {
        let schema = catalog::operation_schema(&json!({"id":kind, "nativeKind":kind}));
        let pattern = schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == "pattern")
            .unwrap();
        pattern["choices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|choice| choice["value"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(patterns("facing"), ["zigzag", "parallel"]);
    assert_eq!(
        patterns("flat_finish"),
        ["parallel", "zigzag", "offset", "offset-outside-in"]
    );
}

#[test]
fn only_contour_advertises_a_side_and_offset_on_each_chain() {
    let mut contours = 0;
    for choice in catalog::operation_kinds() {
        let schema = catalog::operation_schema(&choice);
        let contour = choice["nativeKind"] == OpKind::OutsideProfile.as_str();
        if contour {
            contours += 1;
            assert_eq!(choice["id"], "contour");
            assert_eq!(choice["name"], "2D Contour");
        }
        let placement = schema["targets"]["geometry"]["roles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|role| role["chainPlacement"] == true);
        assert_eq!(placement, contour, "{}", choice["id"]);
    }
    assert_eq!(contours, 1);
}

#[test]
fn facing_keeps_the_automatic_mill_on_a_bad_stickout() {
    let part = example_part();
    let mut draft = Draft::new("coupon.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "face".into(),
        setup: "top".into(),
        calculated: Some(json!({"tool":"fm25","stickout_mm":6.})),
        ..Operation::new(OpKind::Facing)
    });
    let reason = draft
        .edit_op(Some(&part), "face", &json!({"params":{"stickout":30.}}))
        .unwrap_err();
    assert!(reason.contains("25.000 mm"), "{reason}");
    assert_eq!(
        draft.engine.operations[0].calculated.as_ref().unwrap()["tool"],
        "fm25"
    );
}

#[test]
fn an_invalid_stickout_preserves_the_tool_and_a_shorter_tool_resets_the_pin() {
    let part = example_part();
    let mut draft = Draft::new("coupon.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "cut".into(),
        setup: "top".into(),
        ..Operation::new(OpKind::OutsideProfile)
    });
    let catalog = draft.tool_catalog().unwrap();
    let allowance = |id| {
        catalog["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == id)
            .unwrap()["stickout"]
            .as_f64()
            .unwrap()
    };
    let (long, short) = (allowance("em12"), allowance("em3"));
    assert!(long > short);
    let previous = (long + short) / 2.0;
    draft
        .edit_op(
            Some(&part),
            "cut",
            &json!({"toolId":"em12","params":{"stickout":previous}}),
        )
        .unwrap();
    let message = draft
        .edit_op(
            Some(&part),
            "cut",
            &json!({"params":{"stickout":long + 1.0}}),
        )
        .unwrap_err();
    assert!(message.contains(&format!("{long:.3} mm")), "{message}");
    assert_eq!(draft.ops["cut"].params["stickout"], previous);
    assert_eq!(draft.ops["cut"].tool_id.as_deref(), Some("em12"));
    let notice = draft
        .edit_op(Some(&part), "cut", &json!({"toolId":"em3"}))
        .unwrap()
        .unwrap();
    assert!(notice.contains(&format!("{short:.3} mm")), "{notice}");
    assert!(!draft.ops["cut"].params.contains_key("stickout"));
    assert_eq!(draft.ops["cut"].tool_id.as_deref(), Some("em3"));
}

/// A stickout or trace depth picked on the part is kept as the pick in its
/// own setting, read again from the part on every plan; a typed number
/// replaces it (#83).
#[test]
fn a_picked_stickout_stays_linked_until_a_number_is_typed() {
    let mut part = example_part();
    // One face of two triangles: a square at Z5 and Z2.
    part.mesh = json!({
        "positions": [0., 0., 5., 1., 0., 5., 1., 1., 2., 0., 1., 2.],
        "indices": [0, 1, 2, 0, 2, 3],
        "faces": [[0, 2]],
        "edges": [[0., 0., 5., 10., 0., 5.]],
    });
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.setups.push(Setup::default());
    draft.engine.operations.push(Operation {
        id: "generated".into(),
        setup: "top".into(),
        ..Operation::new(OpKind::Facing)
    });
    let pick = |draft: &mut Draft, value: Value| {
        draft
            .edit_op(
                Some(&part),
                "generated",
                &json!({"params":{"stickout":value}}),
            )
            .unwrap();
        draft.prepare(&part).unwrap().operations[0]
            .overrides
            .clone()
    };
    let overrides = pick(&mut draft, chipwise_cam::spec::face_pick("face-0"));
    // The face's deepest point.
    assert_eq!(overrides["reach_point"][2], json!(2.), "{overrides:?}");
    assert!(!overrides.contains_key("stickout_mm"), "{overrides:?}");
    let overrides = pick(&mut draft, json!({"edge":"edge-0","at":0.25}));
    assert_eq!(
        overrides["reach_point"],
        json!([2.5, 0., 5.]),
        "{overrides:?}"
    );
    let overrides = pick(&mut draft, json!(30.0));
    assert_eq!(overrides["stickout_mm"], json!(30.0), "{overrides:?}");
    assert!(!overrides.contains_key("reach_point"), "{overrides:?}");
}

/// A populated document from before blank imports. Keep its exact rows.
fn pocket_document(part: &Part) -> Draft {
    let mut draft = Draft::new("pocket.step", &part.sha256);
    let mut planner = chipwise_cam::Planner::default();
    let job = planner
        .with_suggested_setups(part, draft.prepare(part).unwrap())
        .unwrap();
    let plan = planner.outline(part, job, crate::plan::registry()).unwrap();
    draft.reconcile(&plan);
    for op in &mut draft.engine.operations {
        if let Some(tool) = op.calculated.as_ref().and_then(|c| c["tool"].as_str()) {
            op.overrides.insert("tool".into(), json!(tool));
        }
    }
    draft
}

#[test]
fn a_draft_without_operation_results_replans_its_authored_cuts() {
    let step = include_bytes!("../../../../cam/fixtures/coupons/holes.step");
    let part = chipwise_cam::analyse_step(step).unwrap();
    let mut draft = Draft::new("holes.step", &part.sha256);
    let setup = draft.add_setup("top", None).unwrap();
    let facing = draft
        .edit(
            "add",
            None,
            &json!({
                "kind":"facing", "setup":setup, "toolId":"fm25",
                "targets":{"filter":"allTopFaces"}
            }),
            None,
            &part,
        )
        .unwrap();
    let facing = facing["opId"].as_str().unwrap();
    draft
        .edit(
            "add",
            None,
            &json!({"kind":"drill", "setup":setup, "targets":{"filter":"allHoles"}}),
            None,
            &part,
        )
        .unwrap();
    let plan = |part: &Part, draft: &Draft| {
        plan_for_part(part, draft.prepare_for_plan(part).unwrap()).unwrap()
    };
    let recipe = draft.engine.operations[0]
        .recipe
        .expect("authored cutter recipe");
    let initial = plan(&part, &draft);
    let original_face = &initial.job.operations[0];
    assert_eq!(original_face.id, facing);
    assert_eq!(original_face.status.as_deref(), Some("planned"));
    assert!(!initial.job.operations[1].regions.is_empty());
    let feed = original_face.params["feed"]["value"].as_f64().unwrap() * 0.85;
    let width = original_face.params["stepover"]["value"].as_f64().unwrap() * 0.75;
    let edit = json!({"params":{"feed":feed, "stepover":width, "totalDepth":0.5}});
    let apply = |draft: &mut Draft, part: &Part| {
        draft.edit("edit", Some(facing), &edit, None, part).unwrap();
    };

    draft.reconcile(&initial);
    let mut saved = draft.clone();
    apply(&mut saved, &part);
    assert!(!saved.engine.operations[1].regions.is_empty());
    saved.omit_operation_results();
    let saved = read_draft(json!(saved)).unwrap();
    assert!(saved.engine.operations[1].regions.is_empty());
    assert_eq!(saved.engine.operations[0].recipe, Some(recipe));
    for (saved_op, authored_op) in saved.engine.operations.iter().zip(&draft.engine.operations) {
        assert_eq!(saved_op.id, authored_op.id);
        assert_eq!(saved_op.order, authored_op.order);
        assert_eq!(json!(saved_op.targets), json!(authored_op.targets));
    }

    let fresh_part = chipwise_cam::analyse_step(step).unwrap();
    apply(&mut draft, &fresh_part);
    let fresh = plan(&fresh_part, &draft);
    let restored_part = chipwise_cam::analyse_step(step).unwrap();
    let restored = plan(&restored_part, &saved);
    let cut = &restored.job.operations[0];
    assert_eq!(cut.status.as_deref(), Some("planned"));
    assert_eq!(cut.params["feed"]["value"], feed);
    assert_eq!(cut.params["stepover"]["value"], width);
    assert_eq!(cut.params["totalDepth"]["value"], 0.5);
    assert!(!restored.job.operations[1].regions.is_empty());
    assert_eq!(json!(restored.job.operations), json!(fresh.job.operations));
    assert_eq!(json!(restored.programs), json!(fresh.programs));
}

#[test]
fn a_saved_disabled_row_cannot_enable_itself_during_a_replan() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ))
    .unwrap();
    let mut draft = pocket_document(&part);
    let plan =
        |draft: &Draft| plan_for_part(&part, draft.prepare_for_plan(&part).unwrap()).unwrap();
    let planned = plan(&draft);
    draft.reconcile(&planned);
    let wall = draft
        .engine
        .operations
        .iter_mut()
        .find(|op| op.kind == OpKind::OutsideProfile && op.name.starts_with("Finish pocket wall"))
        .expect("pocket wall finish");
    let id = wall.id.clone();
    // As the plan saves a suggestion it could not make.
    wall.enabled = false;
    wall.status = Some("disabled".into());
    wall.reason = Some("Incoming stock stands 16 mm above the floor.".into());
    draft.omit_operation_results();
    draft = read_draft(serde_json::to_value(&draft).unwrap()).unwrap();
    let wall = draft
        .engine
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert!(draft.switched_off(wall));
    assert_eq!(
        wall.reason.as_deref(),
        Some("Incoming stock stands 16 mm above the floor.")
    );
    let planned = plan(&draft);
    draft.reconcile(&planned);
    let wall = draft
        .engine
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert!(!wall.enabled, "{:?}", wall.reason);
    draft.edit_op(None, &id, &json!({"enabled":true})).unwrap();
    assert!(
        draft
            .prepare(&part)
            .unwrap()
            .operations
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .enabled
    );
}

#[test]
fn changing_stock_or_machine_keeps_every_authored_setup() {
    let part =
        chipwise_cam::analyse_step(include_bytes!("../../../../cam/samples/shaft-groove.step"))
            .unwrap();
    let mut draft = Draft::new("shaft.step", &part.sha256);
    draft.settings["workholding"] = json!("none");
    draft.settings["stock"] = json!({"mode":"cylinder", "axis":"x","diameter":24., "ends":1.});
    let top = draft.add_setup("top", None).unwrap();
    let bottom = draft.add_setup("bottom", None).unwrap();
    let mut planner = chipwise_cam::Planner::default();
    for machine in ["generic-mill", "xyza-table", "generic-mill"] {
        draft.settings["machine"]["profileId"] = json!(machine);
        let job = draft.prepare_for_plan(&part).unwrap();
        let outline = planner
            .outline(&part, job, crate::plan::registry())
            .unwrap();
        assert_eq!(
            outline.job.setups.iter().map(|s| &s.id).collect::<Vec<_>>(),
            [&top, &bottom],
            "{machine}"
        );
        assert!(outline.job.operations.is_empty());
        draft.reconcile(&outline);
        draft = read_draft(serde_json::to_value(&draft).unwrap()).unwrap();
    }
}

#[test]
fn new_rows_follow_the_document_when_order_is_implicit_or_tied() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut original = Draft::new("order.step", &part.sha256);
    original.add_setup("top", None).unwrap();
    let ids = [
        "ffffffff-ffff-4fff-9fff-ffffffffffff",
        "00000000-0000-4000-8000-000000000001",
    ];
    for id in ids {
        original.engine.operations.push(Operation {
            id: id.into(),
            setup: "top".into(),
            targets: Some(OperationTargets::default()),
            enabled: false,
            ..Operation::new(OpKind::Facing)
        });
    }
    for order in [None, Some(5)] {
        let mut draft = original.clone();
        for op in &mut draft.engine.operations {
            op.order = order;
        }
        assert_eq!(draft.visible_in_setup("top"), ids);
        let outline = chipwise_cam::Planner::default()
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                crate::plan::registry(),
            )
            .unwrap();
        draft.reconcile(&outline);
        let restored = read_draft(serde_json::to_value(draft).unwrap()).unwrap();
        assert_eq!(restored.visible_in_setup("top"), ids);
        assert!(restored.engine.operations.iter().all(|o| !o.enabled));
    }
}

#[test]
fn importing_and_adding_a_setup_never_create_toolpaths() {
    for bytes in [
        include_bytes!("../../../../cam/samples/bracket.step").as_slice(),
        include_bytes!("../../../../cam/fixtures/coupons/pocket.step").as_slice(),
    ] {
        let part = chipwise_cam::analyse_step(bytes).unwrap();
        let mut draft = Draft::new("part.step", &part.sha256);
        let empty = draft.prepare_for_plan(&part).unwrap();
        assert!(empty.setups.is_empty() && empty.operations.is_empty());
        let setup = draft.add_setup("top", None).unwrap();
        for action in ["suggest", "autoToolpaths"] {
            assert!(
                draft
                    .edit(action, Some(&setup), &json!({}), None, &part)
                    .is_err()
            );
        }
        let mut file = serde_json::to_value(&draft).unwrap();
        file["every_face"] = json!(true);
        file["engine"]["setups"][0]["suggest"] = json!(true);
        let mut restored = read_draft(file).unwrap();
        for current in [&mut draft, &mut restored] {
            let outline = chipwise_cam::Planner::default()
                .outline(
                    &part,
                    current.prepare_for_plan(&part).unwrap(),
                    crate::plan::registry(),
                )
                .unwrap();
            current.reconcile(&outline);
            assert_eq!(current.engine.setups.len(), 1);
            assert!(current.engine.operations.is_empty());
        }
    }
}

#[test]
fn a_floor_rest_that_loses_its_rougher_stays_listed_until_it_returns() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ))
    .unwrap();
    let mut draft = pocket_document(&part);
    let outline = |draft: &Draft| {
        chipwise_cam::Planner::default()
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                crate::plan::registry(),
            )
            .unwrap()
    };
    draft.reconcile(&outline(&draft));
    let rougher = draft
        .engine
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Roughing && !op.id.contains("-roughing-rest-"))
        .unwrap()
        .id
        .clone();
    let rest = draft
        .engine
        .operations
        .iter()
        .find(|op| op.id.contains("-roughing-rest-"))
        .unwrap()
        .id
        .clone();
    for enabled in [false, true] {
        draft
            .edit_op(None, &rougher, &json!({"enabled":enabled}))
            .unwrap();
        draft.reconcile(&outline(&draft));
        let op = draft
            .engine
            .operations
            .iter()
            .find(|op| op.id == rest)
            .unwrap();
        assert!(op.enabled);
        assert_eq!(op.reason.as_deref(), (!enabled).then_some(UNLOADED_REASON));
        assert_eq!(draft.unloaded.contains(&rest), !enabled);
    }
}

#[test]
fn face_sets_must_partition_the_picked_faces() {
    let faces = json!(["face-3", 7, "face-5", 11]);
    let with = |sizes: Value| json!({"faces":faces, (FACE_SET_SIZES):sizes});
    for sizes in [json!([1, 3]), json!([2, 1, 1]), json!([1, 1, 1, 1])] {
        let stored = decode_targets(&with(sizes.clone())).unwrap();
        assert_eq!(json!(stored.face_set_sizes), sizes);
        assert_eq!(stored.faces, [3, 7, 5, 11]);
    }
    for sizes in [json!([4]), Value::Null] {
        assert!(
            decode_targets(&with(sizes))
                .unwrap()
                .face_set_sizes
                .is_empty()
        );
    }
    assert!(
        decode_targets(&json!({(FACE_SET_SIZES):[]}))
            .unwrap()
            .face_set_sizes
            .is_empty()
    );
    for sizes in [
        json!([]),
        json!([0, 4]),
        json!([2, 3]),
        json!([1, 2]),
        json!([5]),
        json!([1.5, 2.5]),
        json!([-1, 5]),
        json!(["2", "2"]),
        json!(4),
        json!({"0":4}),
        json!([u64::MAX, 5]),
    ] {
        let reason = decode_targets(&with(sizes.clone())).unwrap_err();
        assert!(reason.contains("face set"), "{sizes}: {reason}");
    }
    // One face under both spellings would sit in two sets.
    let reason =
        decode_targets(&json!({"faces":["face-3", 3], (FACE_SET_SIZES):[1, 1]})).unwrap_err();
    assert!(reason.contains("only one face set"), "{reason}");
    // Only faces are grouped.
    assert!(
        decode_targets(&json!({"edges":["edge-1"], (FACE_SET_SIZES):[1]}))
            .unwrap_err()
            .contains("face set")
    );
    assert!(decode_targets(&json!({"faces":["face-3", 3]})).is_ok());
}

#[test]
fn face_sets_survive_save_and_open_independently_of_cut_parameters() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let picks = json!(["face-3", "face-7", "face-5"]);
    let grouped = json!({"faces":picks, (FACE_SET_SIZES):[1, 2]});
    let added = draft
        .edit(
            "add",
            None,
            &json!({"kind":"flatFinish","setup":"top","targets":grouped}),
            None,
            &part,
        )
        .unwrap();
    let id = added["opId"].as_str().unwrap().to_owned();
    // A grouping that does not split the faces is refused; the saved one stays.
    let stale = json!({"targets":{"faces":["face-3", "face-7"], (FACE_SET_SIZES):[1, 2]}});
    assert!(draft.edit_op(Some(&part), &id, &stale).is_err());
    let saved_targets = |draft: &Draft| {
        json!(
            draft
                .engine
                .operations
                .iter()
                .find(|op| op.id == id)
                .unwrap()
                .targets
        )
    };
    assert_eq!(
        saved_targets(&draft),
        json!(decode_targets(&grouped).unwrap())
    );

    let mut restored = read_draft(serde_json::to_value(&draft).unwrap()).unwrap();
    assert_eq!(saved_targets(&restored), saved_targets(&draft));
    let planned = |draft: &Draft| {
        let job = draft.prepare(&part).unwrap();
        let mut op = job.operations.into_iter().find(|op| op.id == id).unwrap();
        op.targets.as_mut().unwrap().face_set_sizes.clear();
        assert_eq!(op.targets.as_ref().unwrap().faces, [3, 7, 5]);
        serde_json::to_value(op).unwrap()
    };
    let first = planned(&restored);

    // Regrouping the same faces, or ungrouping them, plans the same operation.
    for (sizes, saved) in [(json!([2, 1]), Some(json!([2, 1]))), (json!([3]), None)] {
        restored
            .edit_op(
                Some(&part),
                &id,
                &json!({"targets":{"faces":picks, (FACE_SET_SIZES):sizes}}),
            )
            .unwrap();
        let targets = saved_targets(&restored);
        assert_eq!(targets.get(FACE_SET_SIZES), saved.as_ref());
        assert_eq!(planned(&restored), first);
    }

    // Changing method keeps the sets while their faces are kept, and drops
    // them with the faces.
    let thirds = json!({"targets":{"faces":picks, (FACE_SET_SIZES):[1, 1, 1]}});
    restored.edit_op(Some(&part), &id, &thirds).unwrap();
    restored
        .change_method(&id, &json!({"command":"finish_faces","method":"parallel"}))
        .unwrap();
    let targets = saved_targets(&restored);
    assert_eq!(targets[FACE_SET_SIZES], json!([1, 1, 1]));
    assert_eq!(decode_targets(&targets).unwrap().faces, [3, 7, 5]);
    restored
        .change_method(&id, &json!({"command":"trace","method":"planar"}))
        .unwrap();
    assert_eq!(saved_targets(&restored)[FACE_SET_SIZES], json!([1, 1, 1]));
    restored
        .change_method(&id, &json!({"command":"trace","method":"wrapped"}))
        .unwrap();
    let parked = restored.engine.operations[0]
        .unresolved_targets
        .as_ref()
        .unwrap();
    assert_eq!(parked.faces, [3, 7, 5]);
    assert_eq!(parked.face_set_sizes, [1, 1, 1]);
    let targets = saved_targets(&restored);
    assert!(targets.get(FACE_SET_SIZES).is_none(), "{targets}");
    assert!(decode_targets(&targets).unwrap().faces.is_empty());
}

#[test]
fn face_sets_follow_their_faces_onto_a_changed_model() {
    use chipwise_cam::analyse_step;

    let old = analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let new = analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/blind-hole-moved.step"
    ))
    .unwrap();
    // The hole wall first, then every other face.
    let ids = |part: &Part| -> Vec<u64> {
        let faces = part.analysis["faces"].as_array().unwrap();
        let wall = faces.iter().filter(|face| face["kind"] == "cylinder");
        let rest = faces.iter().filter(|face| face["kind"] != "cylinder");
        wall.chain(rest)
            .map(|face| face["id"].as_u64().unwrap())
            .collect()
    };
    let (before, after) = (ids(&old), ids(&new));
    assert_eq!(before.len(), after.len());
    let mut draft = Draft::new("blind-hole.step", &old.sha256);
    let grouped = json!({"faces":before, (FACE_SET_SIZES):[1, before.len() - 1]});
    draft.add_setup("top", None).unwrap();
    draft
        .edit(
            "add",
            None,
            &json!({"kind":"flatFinish","setup":"top","targets":grouped}),
            None,
            &old,
        )
        .unwrap();
    let (next, report) = draft.reimport(&old, &new);
    let next = next.unwrap_or_else(|| panic!("{report}"));
    let targets = next.engine.operations[0].targets.as_ref().unwrap();
    assert_eq!(json!(targets.face_set_sizes), grouped[FACE_SET_SIZES]);
    let faces = targets.faces.clone();
    // The wall stays a set of its own; every face is kept exactly once.
    let kind = |id: u64| {
        new.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["id"] == id)
            .map(|face| face["kind"].clone())
    };
    assert_eq!(kind(faces[0]), Some(json!("cylinder")));
    assert_eq!(
        faces.iter().collect::<BTreeSet<_>>(),
        after.iter().collect::<BTreeSet<_>>()
    );
}

#[test]
fn a_saved_workbench_pin_cannot_disappear_when_the_editor_is_removed() {
    for (kind, key, value) in [
        (OpKind::Roughing, "strategy", json!("zigzag")),
        (OpKind::EdgeChamfer, "angle", json!(60.)),
        (OpKind::Trace, "leadOverlap", json!(2.)),
        (
            OpKind::WaterlineFinish,
            "cutDirection",
            json!("conventional"),
        ),
    ] {
        let mut op = Operation::new(kind);
        let edit: OpEdit = serde_json::from_value(json!({"params": {(key):value}})).unwrap();
        carry_refused_options(&mut op, &edit);
        assert!(authoring::option_problem(&op).is_some(), "{kind} {key}");
        reset_op_param(&mut op, &mut edit.clone(), key);
        assert_eq!(authoring::option_problem(&op), None);
    }
}

#[test]
fn selecting_a_tool_snapshots_the_recipe_and_keeps_authored_changes() {
    let part = example_part();
    let mut draft = Draft::new("plate.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let add = |d: &mut Draft, tool: &str| {
        d.edit(
            "add",
            None,
            &json!({"kind":"roughing", "setup":"top","toolId":tool}),
            None,
            &part,
        )
        .unwrap()["opId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let old = add(&mut draft, "em6");
    let mut recipe = draft.engine.operations[0].recipe.unwrap();
    let before = recipe;
    draft
        .edit(
            "edit",
            Some(&old),
            &json!({"params":{"feed":321.5}}),
            None,
            &part,
        )
        .unwrap();
    recipe.rpm = 4321.;
    recipe.feed = 532.;
    recipe.stepdown = 1.25;
    draft
        .save_tool("em6", &json!({"recipe":{"rpm":recipe.rpm}}))
        .unwrap();
    draft
        .save_tool(
            "em6",
            &json!({"recipe":{"feed":recipe.feed,"stepdown":recipe.stepdown}}),
        )
        .unwrap();
    assert!(
        draft
            .save_tool("em6", &json!({"recipe":{"rpm":null}}))
            .is_err()
    );
    assert!(
        draft
            .save_tool("em6", &json!({"recipe":{"feed":-1}}))
            .is_err()
    );
    let new = add(&mut draft, "em6");
    let mut draft = read_draft(json!(draft)).unwrap();
    let job = draft.prepare(&part).unwrap();
    let pick = |job: &Job, id: &str| {
        job.operations
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .recipe
            .unwrap()
    };
    assert_eq!(pick(&job, &old), before);
    assert_eq!(pick(&job, &new), recipe);
    let index = draft
        .engine
        .operations
        .iter()
        .position(|op| op.id == old)
        .unwrap();
    let pending = &mut draft.engine.operations[index];
    pending.calculated = Some(json!({"tool":"em6","feed_mm_min":321.5}));
    pending.params = json!({"stepdown_mm":{"value":3.0}});
    pending.readouts = json!({"chipLoad":0.012});
    draft
        .edit("edit", Some(&old), &json!({"toolId":"em4"}), None, &part)
        .unwrap();
    let changed = &draft.engine.operations[index];
    assert!(changed.calculated.is_none());
    assert!(changed.params.is_null() && changed.readouts.is_null());
    let job = draft.prepare(&part).unwrap();
    assert_eq!(pick(&job, &old).stepdown, 2.);
    assert_eq!(
        job.operations
            .iter()
            .find(|o| o.id == old)
            .unwrap()
            .overrides["feed_mm_min"],
        321.5
    );
    draft
        .edit(
            "edit",
            Some(&old),
            &json!({"reset":["toolId"]}),
            None,
            &part,
        )
        .unwrap();
    let restored = draft.prepare(&part).unwrap();
    let op = restored.operations.iter().find(|o| o.id == old).unwrap();
    assert!(op.recipe.is_none());
    assert!(op.overrides.get("tool").is_none());
}

#[test]
fn adaptive_reports_the_one_sided_limit_without_overwriting_the_request() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ))
    .unwrap();
    let mut draft = Draft::new("pocket.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    draft
        .edit(
            "add",
            None,
            &json!({"kind":adaptive::KIND,"setup":"top","toolId":"em6"}),
            None,
            &part,
        )
        .unwrap();
    let mut job = draft.prepare(&part).unwrap();
    let mut planner = chipwise_cam::Planner::default();
    let mut step = |job: &Job| {
        let result = planner
            .outline(&part, job.clone(), crate::plan::registry())
            .unwrap();
        result.job.operations[0].params["stepover_mm"].clone()
    };
    job.operations[0]
        .overrides
        .insert("stepover_mm".into(), json!(4.2));
    let clipped = step(&job);
    assert_eq!(clipped["value"], 4.2);
    assert_eq!(clipped["limitedToMm"], 3.0);
    assert_eq!(clipped["limitedBy"], "oneSidedClimb");
    job.prefs.max_engagement_pct = Some(20.);
    let lower = step(&job);
    assert_eq!(lower["limitedToMm"], 1.2);
    assert!(lower.get("limitedBy").is_none());
    job.prefs.max_engagement_pct = None;
    assert_eq!(step(&job), clipped);
}

#[test]
fn roughing_width_follows_the_saved_cut_until_a_limit_is_pinned() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/coupons/pocket.step"
    ))
    .unwrap();
    let registry = crate::plan::registry();
    let mut planner = chipwise_cam::Planner::default();
    for (tool, diameter, width) in [("em6", 6., 1.2), ("em4", 4., 1.4)] {
        let mut draft = Draft::new("pocket.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        draft
            .edit(
                "add",
                None,
                &json!({"kind":"adaptive","setup":"top","toolId":tool}),
                None,
                &part,
            )
            .unwrap();
        let mut job = draft.prepare(&part).unwrap();
        let mut inspect = |job: &Job| {
            let result = planner.outline(&part, job.clone(), registry).unwrap();
            result.job.operations[0].params.clone()
        };
        let fraction = |params: &Value| params["max_engagement_pct"]["value"].as_f64().unwrap();
        let initial = inspect(&job);
        assert!((fraction(&initial) - 15.).abs() < 1e-10, "{initial}");
        job.operations[0]
            .overrides
            .insert("stepover_mm".into(), json!(width));
        let wider = inspect(&job);
        assert!(
            (fraction(&wider) * diameter / 100. - width).abs() < 1e-10,
            "{wider}"
        );
        assert_eq!(wider["max_engagement_pct"]["source"], "auto");
        assert!(wider["stepover_mm"].get("limitedToMm").is_none());
        job.prefs.max_engagement_pct = Some(10.);
        let capped = inspect(&job);
        assert_eq!(fraction(&capped), 10.);
        assert_eq!(capped["max_engagement_pct"]["source"], "job");
        assert_eq!(capped["stepover_mm"]["value"], width);
        assert_eq!(capped["stepover_mm"]["limitedToMm"], diameter / 10.);
        job.operations[0]
            .overrides
            .insert("max_engagement_pct".into(), json!(50.));
        let pinned = inspect(&job);
        assert_eq!(fraction(&pinned), 50.);
        assert_eq!(pinned["max_engagement_pct"]["calc"], 10.);
        assert!(pinned["stepover_mm"].get("limitedToMm").is_none());
        job.operations[0].overrides.remove("max_engagement_pct");
        assert_eq!(inspect(&job), capped);
        job.prefs.max_engagement_pct = None;
        job.operations[0].overrides.remove("stepover_mm");
        assert_eq!(inspect(&job), initial);
        job.operations[0].recipe.as_mut().unwrap().stepover = diameter * 0.25;
        let recipe = inspect(&job);
        assert_eq!(fraction(&recipe), 25.);
        assert_eq!(recipe["stepover_mm"]["source"], "recipe");
    }
}

#[test]
fn ordinary_planning_uses_the_recipe_even_when_the_calculator_would_choose_differently() {
    let part = chipwise_cam::analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let registry = crate::plan::registry();
    let mut planner = chipwise_cam::Planner::default();
    let id = draft
        .edit(
            "add",
            None,
            &json!({"kind":"facing","setup":"top","toolId":"em6"}),
            None,
            &part,
        )
        .unwrap()["opId"]
        .as_str()
        .unwrap()
        .to_owned();
    let recipe = draft.engine.operations[0].recipe.unwrap();
    let mut doc = draft.prepare(&part).unwrap();
    for (material, machine) in [("aluminum", "generic-mill"), ("titanium", "generic-mill")] {
        doc.material = material.into();
        doc.machine = machine.into();
        let plan = planner.outline(&part, doc.clone(), registry).unwrap();
        assert_eq!(plan.job.operations.len(), 1);
        let op = &plan.job.operations[0];
        let values = op.calculated.as_ref().unwrap();
        assert_eq!(values["recipe"], "Default", "{values}");
        assert_eq!(values["spindle_rpm"], recipe.rpm);
        assert_eq!(values["feed_mm_min"], recipe.feed);
        assert_eq!(values["stepdown_mm"], recipe.stepdown);
        assert_eq!(values["stepover_mm"], recipe.stepover);
        assert!(!op.readouts["powerKw"].is_number());
    }
    let before = json!(draft);
    let report = draft.calculate_cut(&part, &id, registry).unwrap();
    assert!(
        report
            .iter()
            .any(|field| field["key"] == "rpm" && field["value"] != recipe.rpm),
        "{report:?}"
    );
    assert_eq!(json!(draft), before);
    let mut unset = draft.prepare(&part).unwrap();
    unset.operations[0].overrides.remove("tool");
    let held = planner.outline(&part, unset, registry).unwrap();
    let op = &held.job.operations[0];
    assert!(op.calculated.as_ref().is_none_or(|c| c["tool"].is_null()));
    assert!(
        op.readouts["calculationNote"]
            .as_str()
            .unwrap()
            .contains("Choose a tool")
    );
}

#[test]
fn surface_edits_repair_one_detached_row_without_losing_the_other() {
    let mut part = example_part();
    part.mesh = json!({"faces":[[0,2],[2,3],[5,0]]});
    let mut draft = Draft::new("example.step", &part.sha256);
    let mut op = Operation::new(OpKind::ParallelFinish);
    op.id = "finish".into();
    let row =
        |face: u32, role: &str| json!({"selector":{"faces":[face]}, "role":role, "params":{}});
    op.group_overrides =
        serde_json::from_value(json!([row(8, "machine"), row(9, "avoid")])).unwrap();
    draft.engine.operations.push(op);
    let mut save = |rows: Value| draft.replace_group_overrides("finish", &rows, None, &part);
    assert!(save(json!([row(0, "machine"), row(2, "avoid")])).is_err());
    save(json!([row(0, "machine"), row(9, "avoid")])).unwrap();
    assert!(save(json!([row(0, "machine"), row(0, "machine")])).is_err());
    save(json!([row(0, "machine"), row(0, "avoid")])).unwrap();
    let saved = &draft.engine.operations[0].group_overrides;
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[1].role, feature_groups::SurfaceRole::Avoid);
}

#[test]
fn scallop_height_and_pass_angle_edits_replace_saved_aliases_in_both_layers() {
    let part = example_part();
    let mut draft = Draft::new("example.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let added = draft
        .edit(
            "add",
            None,
            &json!({
                "kind":"parallel", "setup":"top", "targets":{"whole":true},
                "params":{"stepover":1.2},
            }),
            None,
            &part,
        )
        .unwrap();
    let id = added["opId"].as_str().unwrap();
    let height = &fields::SCALLOP_HEIGHT;
    let angle = &fields::PASS_ANGLE;
    let mut saved = json!(draft);
    for (field, value) in [(height, json!(0.010)), (angle, json!(20.0))] {
        saved["engine"]["operations"][0]["overrides"][field.client] = value.clone();
        saved["ops"][id]["params"][field.native] = value;
    }
    let mut draft = read_draft(saved).unwrap();
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"params":{(height.native):0.0054,(angle.client):35.0}}),
            None,
            &part,
        )
        .unwrap();

    let check = |draft: &Draft, expected: [(f64, &spec::Setting); 2]| {
        let prepared = draft.prepare(&part).unwrap();
        let overrides = &prepared.operations[0].overrides;
        for (value, field) in expected {
            assert_eq!(overrides[field.native], value);
            assert!(!overrides.contains_key(field.client));
            assert_eq!(draft.ops[id].params[field.client], value);
            assert!(!draft.ops[id].params.contains_key(field.native));
        }
        assert_eq!(overrides[fields::STEPOVER.native], 1.2);
    };
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"name":"Inspect finish"}),
            None,
            &part,
        )
        .unwrap();
    let before_reset = json!(draft);
    check(
        &read_draft(before_reset.clone()).unwrap(),
        [(0.0054, height), (35.0, angle)],
    );
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"reset":[height.client,angle.native]}),
            None,
            &part,
        )
        .unwrap();
    let reopened = read_draft(json!(draft)).unwrap();
    let prepared = reopened.prepare(&part).unwrap();
    for field in [height, angle] {
        for key in [field.native, field.client] {
            assert!(!reopened.ops[id].params.contains_key(key));
            assert!(!prepared.operations[0].overrides.contains_key(key));
        }
    }
    assert_eq!(
        prepared.operations[0].overrides[fields::STEPOVER.native],
        1.2
    );
    check(
        &read_draft(before_reset).unwrap(),
        [(0.0054, height), (35.0, angle)],
    );
}

#[test]
fn surface_opening_edits_round_trip_and_reset_operation_and_group_pins() {
    let mut part = example_part();
    part.mesh = json!({"faces":[[0,2],[2,3]]});
    let mut draft = Draft::new("example.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let body = json!({
        "kind":"parallel", "setup":"top", "targets":{"whole":true},
        "params":{"machineOverOpenings":false}
    });
    let added = draft.edit("add", None, &body, None, &part).unwrap();
    let id = added["opId"].as_str().unwrap();
    let pin = |draft: &Draft| {
        draft.prepare(&part).unwrap().operations[0]
            .overrides
            .get("machine_over_openings")
            .cloned()
    };
    let groups = json!([
        {"selector":{"faces":[0,1]},"params":{"machineOverOpenings":true}},
        {"selector":{"faces":[1]},"params":{"machineOverOpenings":false}}
    ]);
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"groupOverrides":groups}),
            None,
            &part,
        )
        .unwrap();
    let mut draft = read_draft(json!(draft)).unwrap();
    assert_eq!(pin(&draft), Some(json!(false)));
    assert_eq!(
        json!(draft.prepare(&part).unwrap().operations[0].group_overrides),
        groups
    );

    let invalid = json!({"params":{"machineOverOpenings":"false"}});
    assert!(draft.check_options("edit", Some(id), &invalid).is_err());
    let invalid = json!({"groupOverrides":[
        {"selector":{"faces":[1]},"role":"avoid","params":{"machineOverOpenings":false}}
    ]});
    assert!(draft.edit("edit", Some(id), &invalid, None, &part).is_err());

    let mut inherited = groups.clone();
    inherited[1]["params"] = json!({});
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"groupOverrides":inherited}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(json!(draft.engine.operations[0].group_overrides), inherited);
    draft
        .edit(
            "edit",
            Some(id),
            &json!({"reset":["machine_over_openings"]}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(pin(&read_draft(json!(draft)).unwrap()), None);

    let flat = json!({"kind":"flatFinish","params":{"machineOverOpenings":false}});
    assert!(draft.check_options("add", None, &flat).is_err());
}

#[test]
fn explicit_scope_survives_only_a_method_with_the_same_population() {
    for (before, compatible) in [(OpKind::FlatFinish, false), (OpKind::WaterlineFinish, true)] {
        let mut op = Operation::new(before);
        op.set_targets(OperationTargets {
            whole: true,
            ..Default::default()
        });
        authoring::change_method(&mut op, authoring::CommandId::FinishFaces, "parallel");
        assert_eq!(op.kind, OpKind::ParallelFinish);
        assert_eq!(op.targets.unwrap().whole, compatible);
        assert_eq!(op.unresolved_targets.is_some_and(|t| t.whole), !compatible);
    }
}

#[test]
fn adaptive_roughing_survives_draft_restore_and_reset_and_rejects_conflicting_choices() {
    use adaptive::KIND;

    let part = example_part();
    let mut draft = Draft::new("plate.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let body =
        json!({"kind":KIND,"setup":"top","targets":{"whole":true},"params":{"stepover":1.2}});
    let added = draft.edit("add", None, &body, None, &part).unwrap();
    let id = added["opId"].as_str().unwrap();
    let mut draft = read_draft(json!(draft)).unwrap();
    let check = |draft: &Draft| {
        let job = draft.prepare(&part).unwrap();
        let op = &job.operations[0];
        assert_eq!(op.method.as_deref(), Some(KIND));
        assert_eq!(catalog::display_kind(op, &Value::Null), KIND);
        assert!(!op.overrides.contains_key("roughing_planner"));
        assert_eq!(authoring::option_problem(op), None);
        assert!(op.targets.as_ref().unwrap().whole);
    };
    check(&draft);
    let mut conflicting = json!(draft);
    conflicting["ops"][id]["kind"] = json!("continuous");
    assert!(read_draft(conflicting).is_err());
    let mut invalid = json!(draft);
    invalid["ops"][id]["params"]["roughing_planner"] = json!(KIND);
    let invalid = read_draft(invalid).unwrap().prepare(&part).unwrap();
    assert_eq!(invalid.operations[0].method.as_deref(), Some(KIND));
    assert!(
        authoring::option_problem(&invalid.operations[0])
            .unwrap()
            .contains("Unknown option")
    );
    for edit in [
        json!({"params":{"strategy":"zigzag"}}),
        json!({"params":{"roughing_planner":KIND}}),
        json!({"params":{"roughing_planner":{"source":"calc"}}}),
    ] {
        assert!(draft.edit("edit", Some(id), &edit, None, &part).is_err());
        check(&draft);
    }
    draft
        .edit("edit", Some(id), &json!({"reset":"all"}), None, &part)
        .unwrap();
    assert!(draft.ops[id].params.is_empty());
    check(&read_draft(json!(draft)).unwrap());
}

#[test]
fn contour_bottom_pin_is_replaced_or_reset_with_heights() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    let mut operation = Operation::new(OpKind::OutsideProfile);
    operation.id = "profile".into();
    operation
        .overrides
        .insert(fields::FLOOR_Z.native.into(), json!(-10.));
    draft.engine.operations.push(operation);

    let edited = json!({"params":{"heights":{"bottom":{"from":"contour","offset":0.3}}}});
    draft.edit_op(None, "profile", &edited).unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(
        native.operations[0].overrides["heights"],
        edited["params"]["heights"]
    );
    assert!(
        !native.operations[0]
            .overrides
            .contains_key(fields::FLOOR_Z.native)
    );
    draft
        .edit_op(None, "profile", &json!({"reset":["heights"]}))
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert!(
        !native.operations[0]
            .overrides
            .contains_key(fields::HEIGHTS.native)
    );
    assert!(
        !native.operations[0]
            .overrides
            .contains_key(fields::FLOOR_Z.native)
    );

    draft
        .edit_op(None, "profile", &json!({"params":{"floorZ":-12.}}))
        .unwrap();
    draft
        .edit_op(None, "profile", &json!({"reset":["heights"]}))
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert!(
        !native.operations[0]
            .overrides
            .contains_key(fields::FLOOR_Z.native)
    );
}

#[test]
fn finish_link_settings_round_trip_duplicate_reindex_and_reset() {
    let part = example_part();
    for kind in ["parallel", "waterline"] {
        let mut draft = Draft::new("part.step", &part.sha256);
        draft.add_setup("top", None).unwrap();
        let body = json!({"kind":kind, "setup":"top", "params":{
            "finishStart":{"point":[-5.0,3.0,9.0]}, "finishEnd":[4.0,1.0,6.0],
            "finishLeads":"custom", "leadInLine":0.5, "leadOutDifferent":true, "leadOutVertical":1.2,
            "allowFinishRamps":true, "ramp":127.0, "rampAngle":2.0
        }});
        draft.check_options("add", None, &body).unwrap();
        let added = draft.edit("add", None, &body, None, &part).unwrap();
        let id = added["opId"].as_str().unwrap();
        let copy = draft
            .edit("duplicate", Some(id), &json!({}), None, &part)
            .unwrap();
        let copy = copy["opId"].as_str().unwrap();
        let mut draft = read_draft(json!(draft)).unwrap();
        draft
            .edit(
                "edit",
                Some(copy),
                &json!({"orientation":{"kind":"rotary","a":90}}),
                None,
                &part,
            )
            .unwrap();
        let job = draft.prepare(&part).unwrap();
        assert_eq!(job.operations.len(), 2);
        for op in &job.operations {
            assert_eq!(op.overrides["finish_start"], json!([-5., 3., 9.]));
            assert_eq!(op.overrides["finish_end"], json!([4., 1., 6.]));
            assert_eq!(op.overrides["finish_leads"], "custom");
            assert_eq!(op.overrides["lead_in_line_mm"], 0.5);
            assert_eq!(op.overrides["lead_out_different"], true);
            assert_eq!(op.overrides["lead_out_vertical_radius_mm"], 1.2);
            assert_eq!(op.overrides["allow_finish_ramps"], true);
            assert_eq!(op.overrides["ramp_mm_min"], 127.0);
            assert_eq!(op.overrides["ramp_angle_deg"], 2.0);
            assert_eq!(authoring::option_problem(op), None);
        }
        draft
            .edit(
                "edit",
                Some(copy),
                &json!({"reset":["finish_start","finishEnd","allowFinishRamps"]}),
                None,
                &part,
            )
            .unwrap();
        let restored = read_draft(json!(draft)).unwrap().prepare(&part).unwrap();
        for op in restored.operations {
            for key in ["finish_start", "finish_end", "allow_finish_ramps"] {
                assert_eq!(op.overrides.contains_key(key), op.id == id, "{kind} {key}");
            }
            assert_eq!(op.overrides["ramp_angle_deg"], 2.0);
            assert_eq!(
                authoring::inactive_finish_parameter(&op, &fields::RAMP_ANGLE),
                op.id == copy
            );
        }
    }
}

#[test]
fn named_heights_survive_save_and_copy_and_reset_only_the_chosen_slot() {
    use heights::RoughingDepth;
    let part = example_part();
    let mut draft = Draft::new("part.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    let pins = json!({"clearance":{"from":"stockTop","offset":9},"bottom":{"from":"modelBottom","offset":2}});
    let body =
        json!({"kind":"adaptive","setup":"top","targets":{"whole":true},"params":{"heights":pins}});
    let added = draft.edit("add", None, &body, None, &part).unwrap();
    let id = added["opId"].as_str().unwrap();
    assert_eq!(
        draft.engine.operations[0].roughing_depth,
        RoughingDepth::ModelBottom
    );
    draft.engine.operations[0].roughing_depth = RoughingDepth::FeatureFloor;
    let mut cleared = read_draft(json!(draft)).unwrap();
    cleared
        .edit("edit", Some(id), &json!({"reset":["heights"]}), None, &part)
        .unwrap();
    assert_eq!(
        cleared.engine.operations[0].roughing_depth,
        RoughingDepth::FeatureFloor
    );
    let mut draft = read_draft(json!(draft)).unwrap();
    let copy = draft
        .edit("duplicate", Some(id), &json!({}), None, &part)
        .unwrap();
    let copy_id = copy["opId"].as_str().unwrap();
    draft
        .edit(
            "edit",
            Some(copy_id),
            &json!({"reset":["heights.bottom"]}),
            None,
            &part,
        )
        .unwrap();
    let restored = read_draft(json!(draft)).unwrap().prepare(&part).unwrap();
    let original = restored.operations.iter().find(|o| o.id == id).unwrap();
    let duplicate = restored
        .operations
        .iter()
        .find(|o| o.id == copy_id)
        .unwrap();
    assert_eq!(original.roughing_depth, RoughingDepth::FeatureFloor);
    assert_eq!(duplicate.roughing_depth, RoughingDepth::ModelBottom);
    assert_eq!(original.overrides["heights"], pins);
    assert_eq!(
        duplicate.overrides["heights"],
        json!({"clearance":pins["clearance"]})
    );
}

#[test]
fn heights_reset_keeps_independent_contact_and_can_clear_it_separately() {
    let part = example_part();
    let mut draft = Draft::new("example.step", &part.sha256);
    let mut op = Operation::new(OpKind::ParallelFinish);
    op.id = "surface".into();
    op.overrides
        .insert(fields::HEIGHT.native.into(), json!({"top":-1, "bottom":-6}));
    op.overrides
        .insert(fields::FLOOR_Z.native.into(), json!(-8.));
    draft.engine.operations.push(op);
    // Clearing the contact limit on the native job retains its upper
    // selection bound as well as the independently authored floor.
    let mut upper = read_draft(json!(draft)).unwrap();
    upper
        .edit_op(None, "surface", &json!({"reset":["height.bottom"]}))
        .unwrap();
    let prepared = upper.prepare(&part).unwrap();
    assert_eq!(
        prepared.operations[0].overrides["height"],
        json!({"top":-1})
    );
    assert_eq!(
        prepared.operations[0].overrides[fields::FLOOR_Z.native],
        -8.
    );

    // Workbench sends all displayed pins on a travel edit.
    let pins = json!({
        "top":{"from":"origin","offset":-1.},
        "bottom":{"from":"origin","offset":-8.},
        "feed":{"from":"modelTop","offset":5.}
    });
    draft
        .edit_op(
            None,
            "surface",
            &json!({"reset":["heights"], "params":{"heights":pins}}),
        )
        .unwrap();
    let prepared = draft.prepare(&part).unwrap();
    let saved = &prepared.operations[0].overrides;
    assert_eq!(saved["height"], json!({"top":-1, "bottom":-6}));
    assert_eq!(saved["heights"], json!({"feed":pins["feed"]}));
    assert_eq!(saved[fields::FLOOR_Z.native], -8.);

    // A real new reference is authored even at the same coordinate.
    let mut conflict = read_draft(json!(draft)).unwrap();
    let named = json!({"top":{"from":"modelTop","offset":-1.}});
    conflict
        .edit_op(None, "surface", &json!({"params":{"heights":named}}))
        .unwrap();
    let prepared = conflict.prepare(&part).unwrap();
    assert_eq!(prepared.operations[0].overrides["heights"], named);
    assert_eq!(
        prepared.operations[0].overrides["height"],
        json!({"bottom":-6})
    );
    let overlap = json!({"params":{"height":{"top":-2.}}});
    assert!(
        conflict
            .edit_op(None, "surface", &overlap)
            .unwrap_err()
            .contains("Set each height once")
    );

    let mut only_contact = read_draft(json!(draft)).unwrap();
    only_contact
        .edit_op(None, "surface", &json!({"reset":["heights"]}))
        .unwrap();
    let prepared = only_contact.prepare(&part).unwrap();
    assert!(!prepared.operations[0].overrides.contains_key("heights"));
    assert_eq!(
        prepared.operations[0].overrides["height"],
        json!({"bottom":-6})
    );

    draft
        .edit_op(None, "surface", &json!({"reset":["height.bottom"]}))
        .unwrap();
    let prepared = draft.prepare(&part).unwrap();
    assert_eq!(
        prepared.operations[0].overrides["heights"],
        json!({"feed":pins["feed"]})
    );
    assert_eq!(
        prepared.operations[0].overrides["height"],
        json!({"top":-1})
    );
    assert_eq!(
        prepared.operations[0].overrides[fields::FLOOR_Z.native],
        -8.
    );
}

#[test]
fn heights_can_clear_one_flat_axis_without_discarding_a_malformed_selection() {
    let part = example_part();
    let mut draft = Draft::new("example.step", &part.sha256);
    let mut op = Operation::new(OpKind::FlatFinish);
    op.id = "floor".into();
    op.overrides
        .insert(fields::HEIGHT.native.into(), json!([-3., -3.]));
    draft.engine.operations.push(op);
    draft
        .edit_op(None, "floor", &json!({"reset":["heights.bottom"]}))
        .unwrap();
    let prepared = draft.prepare(&part).unwrap();
    assert_eq!(
        prepared.operations[0].overrides["height"],
        json!({"top":-3.})
    );
    draft
        .edit_op(None, "floor", &json!({"reset":["heights"]}))
        .unwrap();
    assert!(
        !draft.prepare(&part).unwrap().operations[0]
            .overrides
            .contains_key("height")
    );

    draft.engine.operations[0]
        .overrides
        .insert(fields::HEIGHT.native.into(), json!([3., -3.]));
    draft
        .edit_op(None, "floor", &json!({"reset":["heights"]}))
        .unwrap();
    assert_eq!(
        draft.engine.operations[0].overrides["height"],
        json!([3., -3.])
    );
    draft
        .edit_op(None, "floor", &json!({"reset":["height"]}))
        .unwrap();
    assert!(
        !draft.prepare(&part).unwrap().operations[0]
            .overrides
            .contains_key("height")
    );
}

#[test]
fn heights_echo_does_not_rewrite_a_native_flat_band_or_create_pins() {
    let part = example_part();
    for band in [json!([-3, 0.]), json!({"bottom":-3, "top":0})] {
        let mut draft = Draft::new("example.step", &part.sha256);
        let mut op = Operation::new(OpKind::FlatFinish);
        op.id = "floor".into();
        op.overrides
            .insert(fields::HEIGHT.native.into(), band.clone());
        draft.engine.operations.push(op);
        let mut pins = json!({"top":{"from":"origin"}, "bottom":{"from":"origin","offset":-3.}});
        let patch = |pins: &Value| json!({"reset":["heights"], "params":{"heights":pins}});
        draft.edit_op(None, "floor", &patch(&pins)).unwrap();
        let prepared = draft.prepare(&part).unwrap();
        let saved = &prepared.operations[0].overrides;
        assert_eq!(saved["height"], band);
        assert!(!saved.contains_key("heights"));

        pins["clearance"] = json!({"from":"stockTop","offset":7});
        draft.edit_op(None, "floor", &patch(&pins)).unwrap();
        let prepared = read_draft(json!(draft)).unwrap().prepare(&part).unwrap();
        let saved = &prepared.operations[0].overrides;
        assert_eq!(saved["height"], band);
        assert_eq!(saved["heights"], json!({"clearance":pins["clearance"]}));

        // Reset just the upper end. Preserve the lower integer verbatim.
        pins.as_object_mut().unwrap().remove("top");
        draft.edit_op(None, "floor", &patch(&pins)).unwrap();
        let prepared = draft.prepare(&part).unwrap();
        let saved = &prepared.operations[0].overrides;
        assert_eq!(saved["height"], json!({"bottom":-3}));
        assert_eq!(saved["heights"], json!({"clearance":pins["clearance"]}));
    }
}
