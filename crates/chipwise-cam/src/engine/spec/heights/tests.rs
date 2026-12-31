use crate::spec::OpKind;
use serde_json::{Map, Value, json};

use super::*;
use crate::engine::spec::targets::{FACING, HOLES, PARALLEL_FINISH, ROUGHING};

/// Stock 2..-30 around a part 0..-25, chart origin at the model origin.
fn upright() -> Value {
    json!({
        "origin_model": [0.0, 0.0, 0.0],
        "rotation": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        "stock": {"min": [-50.0, -50.0, -30.0], "max": [50.0, 50.0, 2.0]},
        "part_bounds": {"min": [-45.0, -45.0, -25.0], "max": [45.0, 45.0, 0.0]},
    })
}

/// The same part flipped: the tool axis is model -Z and the chart origin
/// sits on the model's underside. Stock and part bounds are in that chart,
/// as the operation-local setup supplies them.
fn flipped() -> Value {
    json!({
        "origin_model": [0.0, 0.0, -25.0],
        "rotation": [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        "stock": {"min": [-50.0, -50.0, -27.0], "max": [50.0, 50.0, 5.0]},
        "part_bounds": {"min": [-45.0, -45.0, -25.0], "max": [45.0, 45.0, 0.0]},
    })
}

fn overrides(heights: Value) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert(KEY.into(), heights);
    map
}

fn resolve(kind: OpKind, setup: &Value, heights: Value) -> Result<Resolved, String> {
    resolve_for(kind, &overrides(heights), setup).map(|resolved| resolved.expect("heights"))
}

#[test]
fn no_heights_leave_the_operation_untouched() {
    for value in [Value::Null, json!({})] {
        let mut map = overrides(value.clone());
        let before = map.clone();
        assert_eq!(apply(ROUGHING, &mut map, &upright()).unwrap(), None);
        assert_eq!(map, before);
    }
    let mut empty = Map::new();
    assert_eq!(apply(ROUGHING, &mut empty, &upright()).unwrap(), None);
    assert!(empty.is_empty());
}

#[test]
fn stock_center_follows_the_original_blank_in_each_approach() {
    let height = json!({"bottom": {"from":"stockCenter", "offset":-0.25}});
    let bottom = |setup: Value| {
        resolve(OpKind::OutsideProfile, &setup, height.clone())
            .unwrap()
            .at(Slot::Bottom)
            .unwrap()
    };
    assert_eq!(bottom(upright()), -14.25);
    assert_eq!(bottom(flipped()), -11.25);
    // Model Z = -25 - chart Z after flipping.
    assert_eq!((-25.0 - bottom(flipped())) - bottom(upright()), 0.5);
    assert!(
        !Slot::Clearance
            .references(HeightSupport::TURNING)
            .contains(&Reference::StockCenter)
    );
}

#[test]
fn tabs_change_the_default_height_without_overwriting_a_chosen_depth() {
    let profile = OpKind::OutsideProfile;
    let resolve = |value: &Value| {
        resolve_for_contour(profile, value, &upright(), Some(-3.)).map(Option::unwrap)
    };
    let mut settings = json!({"tabs":{"plane":"center"}});
    let centered = resolve(&settings).unwrap();
    assert_eq!(centered.at(Slot::Bottom), Some(-14.));
    assert_eq!(centered.readout()["bottom"]["defaultFrom"], "stockCenter");
    settings["heights"] = json!({"bottom":{"from":"contour","offset":-0.5}});
    assert_eq!(resolve(&settings).unwrap().at(Slot::Bottom), Some(-3.5));
    settings["heights"] = Value::Null;
    settings["floor_z_mm"] = json!(-14.1);
    assert_eq!(resolve(&settings).unwrap().at(Slot::Bottom), Some(-14.1));
    settings["floor_z_mm"] = Value::Null;
    settings["breakthrough_mm"] = json!(0.2);
    assert!(resolve(&settings).unwrap_err().contains("Breakthrough"));
    settings["tabs"] = json!({"plane":"bottom"});
    assert_eq!(resolve(&settings).unwrap().at(Slot::Bottom), Some(-30.));
    settings["tabs"] = Value::Null;
    settings["breakthrough_mm"] = Value::Null;
    assert_eq!(resolve(&settings).unwrap().at(Slot::Bottom), Some(-3.));
}

#[test]
fn references_and_offsets_resolve_along_the_operation_axis() {
    let resolved = resolve(
        ROUGHING,
        &upright(),
        json!({
            "clearance": {"from": "retract", "offset": 10},
            "retract": {"from": "stockTop", "offset": 3},
            "feed": {"from": "modelTop", "offset": 1},
            "bottom": {"from": "origin", "offset": -12.5},
        }),
    )
    .unwrap();
    assert_eq!(resolved.at(Slot::Retract), Some(5.0));
    assert_eq!(resolved.at(Slot::Clearance), Some(15.0));
    assert_eq!(resolved.at(Slot::Feed), Some(1.0));
    assert_eq!(resolved.at(Slot::Bottom), Some(-12.5));
    assert_eq!(
        resolved.get(Slot::Top),
        None,
        "unset heights stay automatic"
    );
}

#[test]
fn heights_offer_manual_coordinates_as_well_as_picks_and_offsets() {
    let all = HeightSupport {
        holes: true,
        chamfer_depth: true,
        ..HeightSupport::MILLING
    };
    for slot in Slot::ALL {
        assert!(
            slot.references(all).contains(&Reference::Origin),
            "{slot:?} needs to represent a saved absolute level"
        );
    }
}

#[test]
fn a_flipped_setup_measures_up_along_its_own_axis() {
    let heights = json!({
        "clearance": {"from": "stockTop", "offset": 15},
        "retract": {"from": "modelTop", "offset": 5},
        "bottom": {"from": "selection", "point": [10.0, 0.0, -20.0], "offset": -0.5},
    });
    let down = resolve(ROUGHING, &flipped(), heights.clone()).unwrap();
    // Stock top in the flipped chart is 5; above it is model -Z.
    assert_eq!(down.at(Slot::Clearance), Some(20.0));
    assert_eq!(down.at(Slot::Retract), Some(5.0));
    // Model z -20 is 5 mm into the part from the flipped face at model z -25.
    assert_eq!(down.at(Slot::Bottom), Some(-5.5));
    let upright = resolve(ROUGHING, &upright(), heights).unwrap();
    assert_eq!(upright.at(Slot::Clearance), Some(17.0));
    assert_eq!(upright.at(Slot::Bottom), Some(-20.5));

    let frame = HeightFrame::from_setup(&flipped()).unwrap();
    let point = frame.point_at(20.0);
    assert_eq!(
        point,
        [0.0, 0.0, -45.0],
        "positive levels move along model -Z"
    );
}

#[test]
fn unset_references_use_fusion_defaults() {
    let resolved = resolve(
        ROUGHING,
        &upright(),
        json!({"clearance": {"from": "retract"}, "feed": {"from": "top", "offset": 2}}),
    )
    .unwrap();
    assert_eq!(resolved.at(Slot::Clearance), Some(2.0 + 5.0));
    assert_eq!(resolved.at(Slot::Feed), Some(2.0 + 2.0));
}

#[test]
fn loops_order_and_unused_heights_are_refused() {
    let looped = resolve(
        ROUGHING,
        &upright(),
        json!({"clearance": {"from": "retract"}, "retract": {"from": "clearance"}}),
    )
    .unwrap_err();
    assert!(looped.contains("loop"), "{looped}");

    let order = resolve(
        ROUGHING,
        &upright(),
        json!({"clearance": {"from": "stockTop", "offset": 1}, "retract": {"from": "stockTop", "offset": 4}}),
    )
    .unwrap_err();
    assert!(
        order.starts_with("Clearance height (3.000 mm) must be at or above retract height"),
        "{order}"
    );

    let top = resolve(ROUGHING, &upright(), json!({"top": {"from": "stockTop"}})).unwrap_err();
    assert_eq!(top, "Top height is not used by Adaptive Roughing yet.");

    let hole = resolve(
        ROUGHING,
        &upright(),
        json!({"bottom": {"from": "holeBottom"}}),
    )
    .unwrap_err();
    assert!(
        hole.contains("not used") || hole.contains("hole operations"),
        "{hole}"
    );
}

#[test]
fn shape_errors_name_the_height() {
    for (heights, message) in [
        (
            json!({"retract": {"from": "retract"}}),
            "Retract height cannot refer to itself.",
        ),
        (
            json!({"top": {"from": "disabled"}}),
            "Only the feed height can be disabled",
        ),
        (
            json!({"bottom": {"from": "selection"}}),
            "needs a picked point",
        ),
        (
            json!({"clearance": {"from": "stockTop", "point": [0, 0, 0]}}),
            "takes no point",
        ),
        (
            json!({"bottom": {"from": "chamferWidth"}}),
            "needs a positive value",
        ),
        (
            json!({"breakThroughDepth": 1.0}),
            "only with a through exit",
        ),
        (json!({"clearance": {"from": "sky"}}), "Invalid heights"),
    ] {
        let error = Heights::parse(&heights).unwrap_err();
        assert!(error.contains(message), "{heights}: {error}");
    }
}

#[test]
fn apply_writes_the_planner_keys_and_a_readout() {
    let mut map = overrides(json!({
        "clearance": {"from": "stockTop", "offset": 15},
        "bottom": {"from": "modelBottom", "offset": 1},
    }));
    let readout = apply(ROUGHING, &mut map, &upright()).unwrap().unwrap();
    assert_eq!(map[settings::CLEARANCE.native], json!(17.0));
    assert_eq!(map[settings::FLOOR_Z.native], json!(-24.0));
    assert_eq!(
        readout,
        json!({"clearance": {"z": 17.0}, "bottom": {"z": -24.0}})
    );
}

#[test]
fn surface_finishing_takes_a_top_height_as_its_height_limit() {
    let mut map = overrides(json!({"top": {"from": "modelTop", "offset": -3}}));
    map.insert(settings::HEIGHT.native.into(), json!({"bottom": -20.0}));
    apply(PARALLEL_FINISH, &mut map, &upright()).unwrap();
    assert_eq!(
        map[settings::HEIGHT.native],
        json!({"bottom": -20.0, "top": -3.0})
    );
}

#[test]
fn holes_take_hole_relative_and_drill_heights() {
    let resolved = resolve(
        HOLES,
        &upright(),
        json!({
            "retract": {"from": "holeTop", "offset": 2},
            "bottom": {"from": "holeBottom", "offset": -0.5},
            "drillTipThroughBottom": true,
            "breakThroughDepth": 1.5,
        }),
    )
    .unwrap();
    assert_eq!(
        resolved.get(Slot::Retract),
        Some(Level::Hole {
            anchor: HoleAnchor::Top,
            offset: 2.0
        })
    );
    assert_eq!(
        resolved.get(Slot::Bottom),
        Some(Level::Hole {
            anchor: HoleAnchor::Bottom,
            offset: -0.5
        })
    );
    // The readout names what each hole measures from, not one level.
    assert_eq!(
        resolved.readout(),
        json!({"retract": {"hole": "top", "offset": 2.0},
            "bottom": {"hole": "bottom", "offset": -0.5}})
    );
    let mut map = overrides(json!({"drillTipThroughBottom": true, "breakThroughDepth": 1.5}));
    apply(HOLES, &mut map, &upright()).unwrap();
    assert_eq!(map[settings::BREAKTHROUGH.native], json!(1.5));

    let plane = resolve(
        HOLES,
        &upright(),
        json!({"clearance": {"from": "holeTop", "offset": 5}}),
    )
    .unwrap_err();
    assert!(plane.contains("one plane"), "{plane}");
    let chamfer = resolve(
        HOLES,
        &upright(),
        json!({"bottom": {"from": "chamferWidth", "value": 0.5}}),
    )
    .unwrap();
    assert_eq!(
        chamfer.get(Slot::Bottom),
        Some(Level::Chamfer {
            diameter: false,
            value: 0.5,
            offset: 0.0
        })
    );
}

#[test]
fn hole_exits_and_point_references_follow_the_cycle() {
    for (kind, choice, exit, chamfer) in [
        (
            OpKind::Drilling,
            "drilling",
            Some(ThroughBottom::DrillPoint),
            true,
        ),
        (HOLES, "peck", Some(ThroughBottom::DrillPoint), true),
        (HOLES, "bore", Some(ThroughBottom::FlatEnd), false),
        (OpKind::Bore, "bore", Some(ThroughBottom::FlatEnd), false),
        (OpKind::Counterbore, "counterbore", None, false),
        (OpKind::Reaming, "reaming", None, false),
        (OpKind::Spot, "spot", None, true),
        (OpKind::Tap, "tap", None, false),
        (OpKind::Thread, "threadMill", None, false),
    ] {
        let support = HeightSupport::for_client(kind.spec(), choice);
        assert_eq!(support.through_bottom, exit, "{choice}");
        assert_eq!(support.chamfer_depth, chamfer, "{choice}");
        assert!(support.holes && support.bottom);
        let description = support.describe();
        assert_eq!(description["throughBottom"], json!(exit));
        for through in [true, false] {
            let request = json!({"drillTipThroughBottom": through});
            let result = resolve(kind, &upright(), request);
            assert_eq!(result.is_ok(), exit.is_some(), "{choice}: {result:?}");
        }
    }
}

#[test]
fn a_second_breakthrough_cannot_silently_replace_the_first() {
    let key = settings::BREAKTHROUGH.native;
    for kind in [OpKind::Drilling, HOLES, OpKind::Bore] {
        for value in [
            json!({"drillTipThroughBottom": false}),
            json!({"drillTipThroughBottom": true, "breakThroughDepth": 0}),
        ] {
            let mut map = overrides(value);
            map.insert(key.into(), json!(0.3));
            assert!(
                apply(kind, &mut map, &upright())
                    .unwrap_err()
                    .contains("once")
            );
            assert_eq!(map[key], 0.3);
        }
        let mut map = overrides(json!({"drillTipThroughBottom": true, "breakThroughDepth": 0}));
        for _ in 0..2 {
            apply(kind, &mut map, &upright()).unwrap();
            assert_eq!(map[key], 0.0);
        }
    }
}

#[test]
fn support_is_published_per_strategy() {
    let roughing = HeightSupport::for_spec(ROUGHING.spec());
    assert!(roughing.clearance && roughing.retract && roughing.feed && roughing.bottom);
    assert!(!roughing.top && !roughing.holes);
    let holes = HeightSupport::for_spec(HOLES.spec());
    // Holes feed from the feed height, their cycle R plane (#90).
    assert!(holes.holes && holes.through_bottom.is_some() && holes.bottom && holes.feed);
    let finish = HeightSupport::for_spec(PARALLEL_FINISH.spec());
    assert!(finish.top && finish.bottom);
    let described = holes.describe();
    let bottom = &described["heights"][4];
    assert_eq!(bottom["key"], "bottom");
    assert!(
        bottom["references"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["value"] == "chamferDiameter")
    );
}

/// A bar of radius 12 on a rotary along model x, around a part reaching
/// from radius 10 to 12.
fn on_the_rotary() -> Value {
    let mut setup = upright();
    setup["rotary_line"] = json!({
        "point": [-1.0, 0.0, 0.0], "direction": [1.0, 0.0, 0.0], "along": [0.0, 62.0],
        "stock_radius": 12.0, "model_min_radius": 10.0, "model_max_radius": 12.0,
    });
    setup
}

#[test]
fn heights_of_a_cut_that_turns_the_part_are_radii_about_the_rotary() {
    use crate::engine::spec::targets::WRAPPED_POCKET;
    let frame = HeightFrame::for_operation(WRAPPED_POCKET, &on_the_rotary()).unwrap();
    assert_eq!(frame.surface, HeightSurface::Cylinder);
    assert_eq!(frame.level_of([30.0, 3.0, -4.0]), 5.0);
    let resolved = resolve(
        WRAPPED_POCKET,
        &on_the_rotary(),
        json!({"clearance": {"from": "stockTop", "offset": 20}}),
    )
    .unwrap();
    assert_eq!(resolved.at(Slot::Clearance), Some(32.0));
    assert_eq!(resolved.surface, HeightSurface::Cylinder);
    // The radius is applied when the cut links, not as a planar clearance.
    let mut map = overrides(json!({"clearance": {"from": "stockTop", "offset": 20}}));
    apply(WRAPPED_POCKET, &mut map, &on_the_rotary()).unwrap();
    assert!(!map.contains_key(settings::CLEARANCE.native));
    // Only the clearance radius is honoured by a turning cut.
    let refused = resolve(
        WRAPPED_POCKET,
        &on_the_rotary(),
        json!({"retract": {"from": "stockTop", "offset": 2}}),
    );
    assert!(refused.is_err());
}

#[test]
fn a_fixed_axis_cut_on_the_rotary_keeps_planes_along_its_axis() {
    let frame = HeightFrame::for_operation(ROUGHING, &on_the_rotary()).unwrap();
    assert_eq!(frame, HeightFrame::from_setup(&upright()).unwrap());
}

/// An unrelated value in resolved setup data cannot author operation heights.
#[test]
fn operation_heights_ignore_setup_data() {
    let mut setup = upright();
    setup["heights"] = json!({
        "clearance": {"from": "stockTop", "offset": 20},
        "retract": {"from": "modelTop", "offset": 4},
    });
    for kind in [ROUGHING, FACING] {
        assert!(resolve_for(kind, &Map::new(), &setup).unwrap().is_none());
        let own = resolve(
            kind,
            &setup,
            json!({"retract": {"from": "stockTop", "offset": 3}}),
        )
        .unwrap();
        assert_eq!(own.at(Slot::Clearance), None);
        assert_eq!(own.at(Slot::Retract), Some(5.0));
    }
}

#[test]
fn flat_finish_takes_top_and_bottom_as_its_height_band() {
    let mut map = overrides(json!({
        "top": {"from": "origin", "offset": -2},
        "bottom": {"from": "origin", "offset": -12},
    }));
    apply(crate::spec::targets::FLAT_FINISH, &mut map, &upright()).unwrap();
    assert_eq!(map["height"], json!({"bottom": -12.0, "top": -2.0}));
    assert!(map.get("floor_z_mm").is_none());
}

#[test]
fn contour_height_defaults_and_independent_wall_bands() {
    let kind = OpKind::OutsideProfile;
    let support = HeightSupport::for_spec(kind.spec());
    let schema = support.describe();
    for (slot, from, offset) in [(Slot::Feed, "contour", 5.0), (Slot::Bottom, "contour", 0.0)] {
        let field = &schema["heights"][slot.index()];
        assert_eq!(field["defaultFrom"], from);
        assert_eq!(field["defaultOffset"], offset);
        assert!(slot.references(support).contains(&Reference::Origin));
    }
    assert!(schema["heights"][Slot::Top.index()]["defaultFrom"].is_null());
    assert!(Slot::Top.references(support).contains(&Reference::StockTop));
    let walls = json!({"regions": [
        {"wall_bands": [{"floor_z": -8.0}]},
        {"wall_bands": [{"floor_z": -13.0}]},
    ]});
    let get = |heights: Value, geometry: &Value| {
        resolve_for_target(kind, &overrides(heights), &upright(), geometry)
    };
    let defaults = get(json!({}), &walls).unwrap().unwrap();
    assert_eq!(defaults.at(Slot::Bottom), Some(-13.0));
    assert_eq!(defaults.at(Slot::Feed), Some(-3.0));
    let chosen = json!({"bottom": {"from": "contour", "offset": 1.0}});
    for z in [-8.0, -13.0] {
        let per_band = resolve_for_contour(kind, &overrides(chosen.clone()), &upright(), Some(z))
            .unwrap()
            .unwrap();
        assert_eq!(per_band.at(Slot::Bottom), Some(z + 1.0));
        assert_eq!(per_band.at(Slot::Feed), Some(z + 5.0));
    }

    let guides = json!({"regions": [{"contour_z": -8.0}, {"contour_z": -13.0}]});
    assert!(
        get(chosen, &guides)
            .unwrap_err()
            .contains("different bottom")
    );
    let absolute = get(
        json!({"bottom": {"from": "origin", "offset": -9.0}}),
        &guides,
    )
    .unwrap()
    .unwrap();
    assert_eq!(absolute.at(Slot::Bottom), Some(-9.0));
    assert_eq!(absolute.at(Slot::Feed), Some(-3.0));
    let legacy = Map::from_iter([("floor_z_mm".into(), json!(-10.0))]);
    let old = resolve_for_target(kind, &legacy, &upright(), &guides)
        .unwrap()
        .unwrap();
    assert_eq!(old.at(Slot::Bottom), Some(-10.0));
}

#[test]
fn contour_top_authorship_protects_explicit_levels_and_references() {
    for height in [
        json!({"top":{"from":"stockTop"}}),
        json!({"top":{"from":"origin","offset":-4.0}}),
        json!({"feed":{"from":"top","offset":5.0}}),
    ] {
        assert!(!automatic_contour_top(&overrides(height)).unwrap());
    }
    assert!(automatic_contour_top(&Map::new()).unwrap());
    let clearance = overrides(json!({"clearance":{"from":"stockTop","offset":7.0}}));
    assert!(automatic_contour_top(&clearance).unwrap());
}

#[test]
fn named_heights_cover_every_supported_strategy_and_slot() {
    for &kind in OpKind::ALL {
        let support = HeightSupport::for_spec(kind.spec());
        let schema = support.describe_for(kind);
        if kind == OpKind::Trace {
            // Trace follows a guide with variable signed tip depth.
            assert_eq!(support, HeightSupport::NONE);
            continue;
        }
        assert_ne!(support, HeightSupport::NONE, "{kind}");
        for slot in Slot::ALL {
            let row = &schema["heights"][slot.index()];
            if !support.allows(slot) {
                assert!(
                    row["defaultFrom"].is_null() && row["defaultLabel"].is_null(),
                    "{kind}: {row}"
                );
                continue;
            }
            let from = &row["defaultFrom"];
            if let Some(label) = row["defaultLabel"].as_str() {
                assert!(
                    !label.is_empty() && label != "Automatic" && from.is_null(),
                    "{kind}: {row}"
                );
            } else {
                assert!(row["defaultOffset"].is_number(), "{kind}: {row}");
                assert!(
                    row["references"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r["value"] == *from),
                    "{kind}: {row}"
                );
            }
        }
    }
}

#[test]
fn named_heights_follow_the_floor_not_its_containment_or_the_last_plan() {
    use crate::Operation;
    let mut op = Operation::new(ROUGHING);
    let plan = |op: &Operation, target: Value, setup: Value| {
        let mut copy = op.clone();
        let report = apply_operation(&mut copy, &setup, &target)
            .unwrap()
            .unwrap();
        assert_eq!(copy.overrides.get(KEY), op.overrides.get(KEY));
        (
            report["bottom"].clone(),
            copy.overrides.get(settings::FLOOR_Z.native).cloned(),
        )
    };
    let whole = json!({"floor_z":-24.5, "feature_floor_z":-8.});
    let selected = json!({"selected_floor_z":-9., "roughing_region":{}});
    for target in [
        whole.clone(),
        json!({"roughing_region":{}, "chain_bounded_roughing":true}),
    ] {
        let (row, floor) = plan(&op, target, upright());
        assert_eq!(row["defaultFrom"], "modelBottom");
        assert_eq!(row["defaultOffset"], 0.);
        assert_eq!(floor, Some(json!(-25.)));
    }
    let (row, floor) = plan(&op, selected.clone(), flipped());
    assert_eq!(row["defaultFrom"], "selectedFloor");
    assert_eq!(floor, Some(json!(-9.)));
    op.overrides = overrides(json!({"bottom":{"from":"selectedFloor", "offset":0.3}}));
    assert_eq!(plan(&op, selected.clone(), upright()).1, Some(json!(-8.7)));
    assert!(
        apply_operation(&mut op.clone(), &upright(), &whole)
            .unwrap_err()
            .contains("Select a machining floor")
    );
    op.overrides =
        overrides(json!({"bottom":{"from":"selection", "point":[0.,0.,-20.], "offset":0.5}}));
    for target in [selected, whole.clone()] {
        assert_eq!(plan(&op, target, flipped()).1, Some(json!(-4.5)));
    }
    let old: Operation = serde_json::from_value(json!({"kind":"roughing"})).unwrap();
    let (row, floor) = plan(&old, whole, upright());
    assert_eq!(row["canReset"], true);
    assert_eq!(floor, None);
    let (row, floor) = plan(
        &Operation::new(ROUGHING),
        json!({"rotary_floor_z":-12.}),
        flipped(),
    );
    assert!(row["defaultLabel"].as_str().unwrap().contains("Rotary"));
    assert_eq!(floor, None);
    let facing = Operation::new(FACING);
    assert_eq!(
        plan(&facing, json!({"floor_z":0.}), upright()).1,
        Some(json!(0.))
    );
    assert_eq!(
        plan(
            &facing,
            json!({"floor_z":-5., "stand_off_points":[[0.,0.,-5.]]}),
            upright()
        )
        .1,
        Some(json!(-5.))
    );
}

#[test]
fn native_selection_bands_resolve_only_the_axes_they_own() {
    let flat = OpKind::FlatFinish;
    for raw in [json!([-5, -5.]), json!({"bottom":-5., "top":-5})] {
        let mut map = overrides(json!({"feed":{"from":"top", "offset":2.}}));
        map.insert(settings::HEIGHT.native.into(), raw);
        let before = map.clone();
        let report = apply(flat, &mut map, &flipped()).unwrap().unwrap();
        assert_eq!(report["top"]["z"], -5.);
        assert_eq!(report["bottom"]["z"], -5.);
        assert_eq!(report["feed"]["z"], -3.);
        assert_eq!(map, before);
        assert!(!map.contains_key(settings::FLOOR_Z.native));
    }
    for raw in [json!([]), json!({}), json!([3., 2.]), json!({"bottom":"5"})] {
        let mut map = Map::from_iter([(settings::HEIGHT.native.into(), raw)]);
        assert!(apply(flat, &mut map, &upright()).is_err());
    }
    for kind in [PARALLEL_FINISH, OpKind::Rest] {
        let mut map = overrides(json!({"bottom":{"from":"modelBottom","offset":2.}}));
        let contact = json!({"bottom":-12, "top":-2});
        let mut native = Map::from_iter([(settings::HEIGHT.native.into(), contact.clone())]);
        let before = native.clone();
        let report = apply(kind, &mut native, &upright()).unwrap().unwrap();
        assert_eq!(report["top"]["z"], -2.);
        assert_eq!(native, before);
        map.insert(settings::HEIGHT.native.into(), contact.clone());
        let report = apply(kind, &mut map, &upright()).unwrap().unwrap();
        assert_eq!(report["bottom"]["z"], -23.);
        assert_eq!(report["top"]["z"], -2.);
        assert_eq!(map[settings::FLOOR_Z.native], -23.);
        assert_eq!(map[settings::HEIGHT.native], contact);
        map.insert(settings::HEIGHT.native.into(), json!([-12., -2.]));
        assert!(apply(kind, &mut map, &upright()).is_err());
    }
}
