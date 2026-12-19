use chipwise_camcore::pattern::GuideFootprint;
use serde_json::{Value, json};

use crate::engine::{
    next_floor::tests::{assert_parameter_errors, native_kind, plan_with_stub},
    next_surface::FinishingPlanner,
};

const TOOL_DIAMETER: f64 = 3.0;

fn baseline(library: &str) -> Value {
    let kind = native_kind(library);
    json!({
        "kind": kind,
        "calculated": {
            "operation_kind": kind.strip_suffix("_finish").unwrap(),
            "feed_mm_min": 100., "plunge_mm_min": 50., "spindle_rpm": 1000.,
            "stepover_mm": 1., "stepdown_mm": 0.5
        }
    })
}

fn finishing_errors(library: &str, cases: &[(Value, &str)]) {
    assert_parameter_errors(
        &FinishingPlanner,
        &Value::Null,
        Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
        &baseline(library),
        cases,
    );
}

#[test]
fn surface_shared_parameter_errors() {
    let cases = [
        (
            json!({"calculated": {"operation_kind": "unknown", "feed_mm_min": 0}}),
            "test-op: Select parallel, scallop or waterline finishing",
        ),
        (
            json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
            "test-op: feed_mm_min must be a number",
        ),
        (
            json!({"overrides": {"feed_mm_min": null}}),
            "test-op: feed_mm_min must be a number",
        ),
        (
            json!({"calculated": {"feed_mm_min": "bad"}}),
            "test-op: feed_mm_min must be positive",
        ),
        (
            json!({"overrides": {"feed_mm_min": 0}}),
            "test-op: feed_mm_min must be positive",
        ),
        (
            json!({"overrides": {"plunge_mm_min": "bad"}}),
            "test-op: plunge_mm_min must be a number",
        ),
        (
            json!({"calculated": {"plunge_mm_min": "bad"}}),
            "test-op: plunge_mm_min must be positive",
        ),
        (
            json!({"calculated": {"plunge_mm_min": -1}}),
            "test-op: plunge_mm_min must be positive",
        ),
        (
            json!({"overrides": {"spindle_rpm": "bad"}}),
            "test-op: spindle_rpm must be a number",
        ),
        (
            json!({"calculated": {"spindle_rpm": "bad"}}),
            "test-op: spindle_rpm must be positive",
        ),
        (
            json!({"calculated": {"spindle_rpm": 0}}),
            "test-op: spindle_rpm must be positive",
        ),
        (
            json!({"overrides": {"stock_to_leave_mm": "bad"}}),
            "test-op: stock_to_leave_mm must be a number",
        ),
        (
            json!({"overrides": {"spline_stay_down": "bad"}}),
            "test-op: Spline stay-down linking must be true or false.",
        ),
        (
            json!({"overrides": {"floor_z_mm": "bad"}, "calculated": {
                "params": {"floor_z_mm": {"value": -2}}
            }}),
            "test-op: floor_z_mm must be a number",
        ),
        (
            json!({"overrides": {"boundary": {}, "containment": {}}}),
            "test-op: Only one finishing boundary is supported.",
        ),
        (
            json!({"overrides": {"boundary": {"mode": "center", "source": {
                "kind": "rectangle", "minX": 2, "maxX": 1, "minY": 0, "maxY": 5
            }}}}),
            "test-op: Boundary rectangle needs ordered X and Y bounds.",
        ),
        (
            json!({"overrides": {"containment": "bad"}}),
            "test-op: Containment needs finite X and Y bounds in operation coordinates.",
        ),
        (
            json!({"overrides": {"avoid": [{"name": "fixture", "faces": ["bad"]}]}}),
            "test-op: Avoid zone \"fixture\" has invalid face ID \"bad\".",
        ),
        (
            json!({"overrides": {"height": "bad"}}),
            "test-op: Supply one height object.",
        ),
        (
            json!({"overrides": {"slope_from_deg": "bad", "slope_to_deg": -1}}),
            "test-op: slope_from_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_to_deg": "bad"}}),
            "test-op: slope_to_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_from_deg": 91}}),
            "test-op: slope_from_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_to_deg": -1}}),
            "test-op: slope_to_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_from_deg": 60, "slope_to_deg": 30}}),
            "test-op: The minimum finishing slope exceeds the maximum",
        ),
    ];
    for library in ["Parallel", "Waterline", "Scallop"] {
        finishing_errors(library, &cases);
    }
}

#[test]
fn surface_parallel_parameter_errors() {
    finishing_errors(
        "Parallel",
        &[
            (
                json!({"overrides": {"pass_angle_deg": "bad", "stepover_mm": 0}}),
                "test-op: pass_angle_deg must be a number",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"calculated": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive",
            ),
        ],
    );
}

#[test]
fn surface_parallel_parameter_fallbacks() {
    let mut operation = baseline("Parallel");
    operation["calculated"]["params"] = json!({
        "floor_z_mm": {"value": "bad"},
        "cut_direction": {"value": "unknown"}
    });
    // Rows cut both ways and step across to the next row unless one-way
    // rows are asked for. An unknown value is the default. Either way the
    // linker chooses how to go between rows.
    for (linking, one_way) in [("unknown", false), ("zigzag", false), ("oneWay", true)] {
        operation["overrides"] = json!({"linking": linking, "pattern": "unknown"});
        let planned = plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|input, links| {
                assert_eq!(input.depth, -2.0);
                assert!(!links.transfers.full_retract_between_pieces, "{linking}");
                assert_eq!(
                    links.transfers.cutting_step_max_length == 0.0,
                    one_way,
                    "{linking}"
                );
                Ok(Default::default())
            },
        )
        .unwrap();
        assert_eq!(planned.spindle_rpm, Some(1000.));
    }
}

#[test]
fn surface_waterline_parameter_errors() {
    finishing_errors(
        "Waterline",
        &[
            (
                json!({"overrides": {"stepdown_mm": "bad", "stepover_mm": "bad"}}),
                "test-op: stepdown_mm must be a number",
            ),
            (
                json!({"calculated": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"overrides": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive",
            ),
        ],
    );
}

#[test]
fn surface_scallop_parameter_errors() {
    finishing_errors(
        "Scallop",
        &[
            (
                json!({"overrides": {"max_cusp_height_mm": "bad", "scallop_spiral": "bad"}}),
                "test-op: max_cusp_height_mm must be a number",
            ),
            (
                json!({"overrides": {"max_cusp_height_mm": 0}}),
                "test-op: Enter a positive scallop cusp height in millimetres.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"calculated": {"stepover_mm": 0}}),
                "test-op: stepover_mm must be positive",
            ),
            (
                json!({"overrides": {"scallop_seeds": {}, "scallop_spiral": "bad"}}),
                "test-op: Scallop needs setup-local XYZ seed points. invalid type: map, expected a sequence",
            ),
            (
                json!({"overrides": {"scallop_spiral": "bad"}}),
                "test-op: Scallop spiral must be true or false.",
            ),
        ],
    );
}

#[test]
fn cutting_ramps_need_consent_and_use_the_requested_angle() {
    use chipwise_camcore::link::EntryStyle;

    let ramped = |entry: &[EntryStyle]| -> Vec<f64> {
        entry
            .iter()
            .filter_map(|style| match *style {
                EntryStyle::Helix { ramp_angle, .. }
                | EntryStyle::RampAlongPass { ramp_angle }
                | EntryStyle::RampBeforePass { ramp_angle }
                | EntryStyle::RampZigzag { ramp_angle }
                | EntryStyle::RampFollowingPass { ramp_angle } => Some(ramp_angle.to_degrees()),
                _ => None,
            })
            .collect()
    };
    for (overrides, angle) in [
        (json!({}), None),
        (
            json!({"allow_finish_ramps": false, "ramp_angle_deg": 90., "ramp_mm_min": 23.}),
            None,
        ),
        (json!({"allow_finish_ramps": true}), Some(3.0)),
        (
            json!({"allow_finish_ramps": true, "ramp_angle_deg": 5.0}),
            Some(5.0),
        ),
    ] {
        for library in ["Parallel", "Waterline", "Scallop"] {
            let mut operation = baseline(library);
            operation["calculated"]["ramp_capable"] = json!(true);
            operation["calculated"]["feed_mm_min"] = json!(5000.);
            operation["calculated"]["slotting_feed_mm_min"] = json!(3000.);
            operation["calculated"]["slotting_spindle_rpm"] = json!(1000.);
            operation["overrides"] = overrides.clone();
            plan_with_stub(
                &FinishingPlanner,
                &json!({"floor_z": -2.}),
                Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
                &operation,
                &|input, links| {
                    let angles = ramped(&links.entry.styles);
                    assert!(links.entry.disable_fixture_ramps);
                    assert_eq!(links.transfers.drop_beside_stock_rim, 0.0);
                    let Some(angle) = angle else {
                        assert!(angles.is_empty());
                        assert!(!links.entry.local_ramp_starts);
                        assert!(matches!(
                            links.entry.styles.as_slice(),
                            [EntryStyle::FromOutsideStock { .. }]
                        ));
                        assert_eq!(input.feeds.ramp, input.feeds.cut);
                        return Ok(Default::default());
                    };
                    assert_eq!(links.entry.local_ramp_starts, library == "Parallel");
                    assert!(!angles.is_empty(), "{library}");
                    for entry in angles {
                        assert!((entry - angle).abs() < 1e-9, "{library}: {entry}");
                    }
                    let ramp = if angle > 3. {
                        50.0
                    } else {
                        super::super::ramp_feed::entry_ramp_feed(
                            &operation["calculated"],
                            Some(1000.),
                            50.,
                            5000.,
                            5000.,
                            angle,
                        )
                    };
                    assert!(
                        (input.feeds.ramp - ramp).abs() < 1e-9,
                        "{library}: {}",
                        input.feeds.ramp
                    );
                    Ok(Default::default())
                },
            )
            .unwrap();
        }
    }
    finishing_errors(
        "Parallel",
        &[(
            json!({"overrides": {"allow_finish_ramps":true,"ramp_angle_deg": 90}}),
            "test-op: Ramp angle must be greater than 0 and less than 90 degrees.",
        )],
    );
}

#[test]
fn surface_pieces_stay_on_their_feature_unless_the_toolpath_keeps_its_pattern_order() {
    use chipwise_camcore::link::OrderingMode;

    for (overrides, parallel, waterline) in [
        (
            json!({}),
            OrderingMode::ContinuousRows,
            OrderingMode::ByRegion,
        ),
        (
            json!({"link_order": "pattern"}),
            OrderingMode::AsGiven,
            OrderingMode::ByDepth,
        ),
    ] {
        for (library, ordering) in [("Parallel", parallel), ("Waterline", waterline)] {
            let mut operation = baseline(library);
            operation["overrides"] = overrides.clone();
            plan_with_stub(
                &FinishingPlanner,
                &json!({"floor_z": -2.}),
                Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
                &operation,
                &|_, links| {
                    assert_eq!(links.schedule.ordering, ordering, "{library}");
                    let raster = library == "Parallel";
                    assert_eq!(
                        links.transfers.row_turn_extension,
                        raster.then_some(TOOL_DIAMETER * 0.5)
                    );
                    assert!(!links.entry.local_ramp_starts);
                    Ok(Default::default())
                },
            )
            .unwrap();
        }
    }
}

#[test]
fn surface_access_uses_part_points_and_only_the_active_lead_settings() {
    use chipwise_camcore::link::LeadStyle;
    use chipwise_geom::Point3;

    for library in ["Parallel", "Waterline", "Scallop"] {
        for mode in ["auto", "custom", "none"] {
            let mut op = baseline(library);
            op["overrides"] = json!({
                "finish_leads": mode,
                "finish_start":[7.,-4.,1.], "finish_end":[5.,0.,-8.],
                "lead_in_radius_mm": 1.1, "lead_out_different":true,
                "lead_out_radius_mm":0.4,
            });
            plan_with_stub(
                &FinishingPlanner,
                &json!({"floor_z":-2.}),
                Some(&json!({"id":"test-tool","diameter":TOOL_DIAMETER})),
                &op,
                &|_, options| {
                    assert_eq!(
                        options.schedule.preferred_start,
                        Some(Point3::new(7., -4., 1.))
                    );
                    assert_eq!(
                        options.schedule.preferred_end,
                        Some(Point3::new(5., 0., -8.))
                    );
                    for (styles, radius) in [
                        (&options.leads.inbound, 1.1),
                        (&options.leads.outbound, 0.4),
                    ] {
                        match mode {
                            "auto" => {
                                assert!(matches!(styles[0], LeadStyle::SurfaceRoll { radius: 1.5 }))
                            }
                            "custom" => assert!(
                                matches!(styles[0], LeadStyle::Shape(s) if s.radius == radius),
                                "{styles:?}"
                            ),
                            _ => assert_eq!(styles, &[LeadStyle::None]),
                        }
                    }
                    Ok(Default::default())
                },
            )
            .unwrap();
        }
    }
}

// A pinned waterline shape remains explicit. Other cuts get the shared
// surface lead policy, with one pair of leads per continuous run.
#[test]
fn surface_waterline_offers_a_set_lead_before_its_own_entry() {
    use chipwise_camcore::link::LeadStyle;

    for (overrides, leads) in [
        (json!({}), false),
        (json!({"lead_in_radius_mm": 1.5}), true),
    ] {
        let mut operation = baseline("Waterline");
        operation["overrides"] = overrides;
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|_, links| {
                for styles in [&links.leads.inbound, &links.leads.outbound] {
                    if leads {
                        let [LeadStyle::Shape(lead), LeadStyle::None] = styles.as_slice() else {
                            panic!("{styles:?}");
                        };
                        assert_eq!((lead.radius, lead.vertical_radius), (1.5, 0.0));
                        // No extra descending arc when the author asked for a level lead.
                    } else {
                        assert_eq!(
                            styles.as_slice(),
                            [
                                LeadStyle::SurfaceRoll {
                                    radius: TOOL_DIAMETER / 2.
                                },
                                LeadStyle::None
                            ]
                        );
                    }
                }
                assert!(links.leads.cutting && links.leads.at_run_ends);
                assert_eq!(links.runtime.lead_log.is_some(), leads);
                // One level it cannot enter does not refuse the others.
                assert!(links.schedule.allow_partial_coverage);
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}

#[test]
fn every_surface_finish_keeps_the_passes_it_can_enter() {
    // A scallop over a dome after a deep-stepdown rough meets terraces it
    // cannot enter at a few rings; like the other finishes it leaves those
    // out with a note instead of refusing the whole surface.
    for library in ["Parallel", "Waterline", "Scallop"] {
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &baseline(library),
            &|_, links| {
                assert!(links.schedule.allow_partial_coverage, "{library}");
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}

#[test]
fn scallop_routes_independent_arcs_locally_and_keeps_authored_order() {
    use chipwise_camcore::link::{EntryStyle, OrderingMode};
    for (overrides, order) in [
        (json!({}), OrderingMode::ShortestLink),
        (
            json!({"scallop_seeds": [[1.0, 2.0, 0.0]]}),
            OrderingMode::AsGiven,
        ),
        (json!({"scallop_spiral": true}), OrderingMode::AsGiven),
    ] {
        let mut operation = baseline("Scallop");
        operation["overrides"] = overrides;
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|_, links| {
                assert_eq!(links.schedule.ordering, order);
                assert!(links.transfers.rapid_air_links);
                assert!(matches!(
                    links.entry.styles.first(),
                    Some(EntryStyle::FromOutsideStock { .. })
                ));
                assert_eq!(links.entry.styles.len(), 1);
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}

#[test]
fn surface_intent_rows_follow_the_selected_rectangle_and_search_floor() {
    use crate::intent::{SurfaceFinish, Target as Objective};
    use chipwise_camcore::{
        pattern::{Pass, PatternCtx},
        select::{BoundaryGeometry, Target, ToolContainment},
    };
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{FaceId, Point2, plane2d::Region2, tolerance::ToleranceBudget};
    use std::cell::RefCell;

    // At 1 mm spacing the four horizontal rows leave 0.5 mm at each edge.
    // At 90° an exact 3 mm width needs three rows. A 3.5 mm width needs
    // four, with 0.25 mm on the left and right.
    for (width, height, angle, floor, across) in [
        (8., 4., 0_f64, -2., &[2.5, 3.5, 4.5, 5.5][..]),
        (3., 7., 90., -4., &[3.5, 2.5, 1.5][..]),
        (3.5, 7., 90., -4., &[4.25, 3.25, 2.25, 1.25][..]),
    ] {
        let mut operation = baseline("Parallel");
        operation["overrides"] = json!({
            "containment":{"minX":1., "maxX":1.+width, "minY":2., "maxY":2.+height},
            "pass_angle_deg":angle, "stock_to_leave_mm":0.25, "floor_z_mm":floor
        });
        let geometry = json!({"target_faces":[0], "machining_faces":[0], "selected_floor_z": -5.});
        let guides = RefCell::new(Vec::new());
        let plan = plan_with_stub(
            &FinishingPlanner,
            &geometry,
            Some(&json!({"id":"ball","diameter": TOOL_DIAMETER})),
            &operation,
            &|op, _| {
                assert_eq!(op.allowance, 0.25);
                let boundary = &op.selection().containment[0];
                assert_eq!(boundary.tool, ToolContainment::Center);
                let BoundaryGeometry::Chart(contour) = &boundary.geometry else {
                    panic!()
                };
                let region = Region2::from_contours(vec![contour.clone()], 1e-6).unwrap();
                let ctx = PatternCtx {
                    op: &op.op,
                    chart: op.chart,
                    region: Some(&region),
                    stock: None,
                    cutter: &Cutter::new(
                        CutterShape::Ball {
                            diameter: TOOL_DIAMETER,
                        },
                        8.,
                    )
                    .unwrap(),
                    tolerance: &ToleranceBudget::finishing(),
                    depth: op.depth,
                    cancellation: &Default::default(),
                };
                assert!(op.pattern.authorized_removal(&ctx)?.is_empty());
                for pass in op.pattern.generate(&ctx)? {
                    let Pass::Chart { info, path, .. } = pass else {
                        panic!()
                    };
                    guides.borrow_mut().push((
                        info.depth,
                        path.segments[0].from(),
                        path.segments.last().unwrap().to(),
                    ));
                }
                Ok(Default::default())
            },
        )
        .unwrap();
        let Objective::Surface(goal) = &plan.intent().unwrap().target else {
            panic!()
        };
        let SurfaceFinish::Parallel { selection, rows } = &goal.finish else {
            panic!()
        };
        assert_eq!(selection.target, Target::Faces(vec![FaceId(0)]));
        assert_eq!(goal.floor_z, floor);
        assert_eq!(goal.normal_offset_mm, 0.25);
        assert_eq!(rows.angle_rad, angle.to_radians());
        assert_eq!(rows.stepover_mm, 1.);
        let vertical = angle != 0.;
        let guides = guides.into_inner();
        assert_eq!(guides.len(), across.len());
        for (i, (depth, start, end)) in guides.iter().enumerate() {
            let point = |high| {
                if vertical {
                    Point2::new(across[i], if high { 9. } else { 2. })
                } else {
                    Point2::new(if high { 9. } else { 1. }, across[i])
                }
            };
            assert_eq!(*depth, goal.floor_z);
            assert!(start.distance(point(i % 2 != 0)) < 1e-8);
            assert!(end.distance(point(i % 2 == 0)) < 1e-8);
        }
    }
}

#[test]
fn surface_intent_split_preserves_only_selected_bands_even_when_no_path_remains() {
    use crate::intent::{SurfaceFinish, Target as Objective};
    use chipwise_camcore::select::Target;
    use chipwise_geom::FaceId;
    use std::cell::RefCell;

    for (low, high) in [(0_f64, 25_f64), (30., 60.), (65., 80.)] {
        let mut operation = baseline("Parallel");
        operation["kind"] = json!("steep_shallow_finish");
        operation["overrides"] = json!({
            "slope_from_deg":low,"slope_to_deg":high,
            (super::CROSSOVER_SLOPE.key()):45., (super::SLOPE_OVERLAP.key()):10.,
            "height":{"bottom":-3.5,"top":0.}
        });
        let seen = RefCell::new(Vec::new());
        let plan = plan_with_stub(
            &FinishingPlanner,
            &json!({"machining_faces":[0]}),
            Some(&json!({"id":"ball","diameter": TOOL_DIAMETER})),
            &operation,
            &|op, _| {
                seen.borrow_mut().push(op.selection().clone());
                Ok(Default::default())
            },
        )
        .unwrap();
        let Objective::Surface(goal) = &plan.intent().unwrap().target else {
            panic!()
        };
        let SurfaceFinish::SteepShallow {
            bands,
            steep,
            shallow,
        } = &goal.finish
        else {
            panic!()
        };
        let expected: Vec<_> = [bands.steep(), bands.shallow()]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        assert_eq!(seen.into_inner(), expected);
        assert_eq!(steep.is_some(), high >= 40.);
        assert_eq!(shallow.is_some(), low <= 50.);
        assert_eq!(bands.steep().is_some(), steep.is_some());
        assert_eq!(bands.shallow().is_some(), shallow.is_some());
        for (selection, min, max) in [
            (bands.steep(), low.max(40.), high),
            (bands.shallow(), low, high.min(50.)),
        ] {
            if let Some(selection) = selection {
                assert_eq!(selection.height, Some((-3.5, 0.)));
                assert_eq!(selection.target, Target::Faces(vec![FaceId(0)]));
                let (from, to) = selection.slope.unwrap();
                assert!((from.to_degrees() - min).abs() < 1e-8);
                assert!((to.to_degrees() - max).abs() < 1e-8);
            }
        }
    }
}

#[test]
fn surface_assignment_roles_reach_all_native_finishing_methods() {
    use chipwise_camcore::select::Target;
    use chipwise_geom::FaceId;
    use std::cell::Cell;

    let tool = json!({
        "id":"ball", "type":"ball_mill", "diameter":TOOL_DIAMETER, "flute_length":4.
    });
    let geometry = json!({"machining_faces":[0]});
    let avoid = json!({"selector":{"faces":[0]},"role":"avoid","params":{}});
    let machine = json!({"selector":{"faces":[0]},"role":"machine","params":{}});
    for (library, steep_shallow) in [
        ("Parallel", false),
        ("Waterline", false),
        ("Scallop", false),
        ("Parallel", true),
    ] {
        let mut operation = baseline(library);
        if steep_shallow {
            operation["kind"] = json!("steep_shallow_finish");
        }
        operation["overrides"]["containment"] = json!({"minX":1.,"maxX":4.,"minY":1.,"maxY":4.});
        operation["groupOverrides"] = json!([machine, avoid]);
        let Err(error) = plan_with_stub(
            &FinishingPlanner,
            &geometry,
            Some(&tool),
            &operation,
            &|_, _| {
                panic!("a face assigned Avoid must supply no cutting contact");
            },
        ) else {
            panic!("expected the selected face to be excluded");
        };
        assert!(
            error.to_string().contains("No machining faces remain"),
            "{error}"
        );

        operation["groupOverrides"] = json!([avoid, machine]);
        let calls = Cell::new(0);
        plan_with_stub(
            &FinishingPlanner,
            &geometry,
            Some(&tool),
            &operation,
            &|op, _| {
                calls.set(calls.get() + 1);
                let selection = op.selection();
                assert_eq!(selection.target, Target::Faces(vec![FaceId(0)]));
                assert!(selection.avoid.is_empty());
                assert_eq!(selection.containment.len(), 1);
                Ok(Default::default())
            },
        )
        .unwrap();
        assert!(calls.get() >= 1, "{library}");
    }
}

#[test]
fn surface_intent_scallop_binds_the_corner_radius_and_clips_the_height() {
    use crate::intent::{SurfaceFinish, Target};
    for (radius, cusp) in [(1., 0.125), (2., 0.0625)] {
        let mut operation = baseline("Scallop");
        operation["overrides"] = json!({"height":{"bottom":-7.}, "floor_z_mm":-2.});
        let plan = plan_with_stub(
            &FinishingPlanner,
            &Value::Null,
            Some(&json!({"id":"bull", "type":"bull_mill", "diameter":6., "corner_radius":radius})),
            &operation,
            &|op, _| {
                assert_eq!(op.selection().height, Some((-2., f64::MAX)));
                Ok(Default::default())
            },
        )
        .unwrap();
        let intent = plan.intent().unwrap();
        let Target::Surface(goal) = &intent.target else {
            panic!()
        };
        let SurfaceFinish::Scallop {
            cusp_mm, selection, ..
        } = &goal.finish
        else {
            panic!()
        };
        assert_eq!(*cusp_mm, cusp);
        assert_eq!(selection.height, Some((goal.floor_z, f64::MAX)));
        let value = serde_json::to_value(intent).unwrap();
        assert_eq!(
            intent,
            &serde_json::from_value::<crate::intent::MachiningIntent>(value).unwrap()
        );
    }
}

#[test]
fn both_hybrid_bands_honor_the_same_tip_limit_below_contact_or_at_an_explicit_stop() {
    use std::cell::RefCell;
    for (authored, floor) in [(None, -2.6), (Some(-1.7), -1.7)] {
        let mut operation = baseline("Parallel");
        operation["kind"] = json!("steep_shallow_finish");
        operation["calculated"]["params"]["floor_z_mm"] = json!({"value":floor});
        operation["overrides"] = json!({
            "slope_from_deg":30., "slope_to_deg":60.,
            (super::CROSSOVER_SLOPE.key()):45., (super::SLOPE_OVERLAP.key()):10.
        });
        if let Some(bottom) = authored {
            operation["overrides"]["floor_z_mm"] = json!(bottom);
        }
        let seen = RefCell::new(Vec::new());
        plan_with_stub(
            &FinishingPlanner,
            &json!({"machining_faces":[0], "selected_floor_z":-2.}),
            Some(&json!({"id":"ball","diameter":TOOL_DIAMETER})),
            &operation,
            &|op, _| {
                seen.borrow_mut()
                    .push((op.pattern.guide_footprint(), op.depth));
                Ok(Default::default())
            },
        )
        .unwrap();
        assert_eq!(
            seen.into_inner(),
            vec![
                (GuideFootprint::Tip, floor),
                (GuideFootprint::Contact, floor)
            ]
        );
    }
}
