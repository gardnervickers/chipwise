use std::time::Instant;

use chipwise_geom::{Aabb3, Point3, PointIn};
use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};
use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::{Bounds, Job, analyse_step, effective_tool_library, engine, engine::environment};

#[test]
fn flat_finish_passes_the_authored_machining_boundary_to_the_shared_resolver() {
    use chipwise_camcore::select::{BoundaryGeometry, ToolContainment};

    let geometry = json!({"target_faces":[0], "flat_levels":[{"faces":[0], "z":0.}]});
    let tool = json!({"id":"mill", "type":"end_mill", "diameter":2., "flute_length":5.});
    for (mode, tool_mode) in [
        ("inside", ToolContainment::Inside),
        ("center", ToolContainment::Center),
        ("overhang", ToolContainment::Overhang),
        ("exterior_only", ToolContainment::Outside),
    ] {
        let op = json!({
            "calculated":{"feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.},
            "overrides":{"stepover_mm":0.75, "boundary":{
                "source":{"kind":"rectangle","minX":1.,"maxX":5.,"minY":1.,"maxY":5.},
                "mode":mode, "offset":-0.2
            }}
        });
        let calls = std::cell::Cell::new(0);
        plan_with_stub(&Planner, &geometry, Some(&tool), &op, &|input, _| {
            let [boundary] = &input.selection().containment[..] else {
                panic!("expected one machining boundary");
            };
            assert!(matches!(boundary.geometry, BoundaryGeometry::Chart(_)));
            assert_eq!(boundary.tool, tool_mode);
            assert_eq!(boundary.offset, -0.2);
            calls.set(calls.get() + 1);
            Ok(PlannedOperation::default())
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
    }
}

// Coupons with flat floors: a pocket, a pocket floor broken by a boss, and
// a pocket on each of two sides. Each pocket's floor and each setup's top
// face is one flat finish.
const COUPONS: [(&str, &[u8], usize); 3] = [
    (
        "pocket",
        include_bytes!("../../../../../cam/fixtures/coupons/pocket.step"),
        2,
    ),
    (
        "boss-pocket",
        include_bytes!("../../../../../cam/fixtures/coupons/boss-pocket.step"),
        2,
    ),
    (
        "flip",
        include_bytes!("../../../../../cam/fixtures/coupons/flip.step"),
        4,
    ),
];

const TOP_PREP: FloorPreparation = FloorPreparation {
    skin_mm: 0.2,
    at_model_top: true,
};

#[test]
fn contact_is_an_equivalent_width_even_at_a_point_outside_the_part() {
    use chipwise_camcore::pipeline::{PlanError, Stage};

    let setup = json!({"origin_model":[1.,2.,3.],"rotation":[[1,0,0],[0,1,0],[0,0,1]],
        "part_bounds":{"min":[0.,0.,-5.],"max":[3.,6.,0.]}});
    let mut source = PlanError::new(
        &OpId("floor".into()),
        Stage::Linking,
        Some(Point3::new(5., 7., 2.)),
        PlanErrorKind::ExcessFinishStock,
        "An angular observation.",
    );
    source.finish_stock = Some(FinishStockEvidence {
        dimension: FinishStockLimit::EquivalentWidth {
            contact_rad: std::f64::consts::FRAC_PI_2,
            checked_angle_rad: std::f64::consts::FRAC_PI_4,
            sample_height_mm: 0.42,
        },
        configured_limit_mm: 1.,
        checked_limit_mm: 1.03,
        observed_mm: Some(4.),
        stock_above_tip_mm: None,
    });
    let diagnostic = floor_link_error(source.into(), &setup, true, TOP_PREP).diagnostic(&setup);
    assert_eq!(diagnostic["finishStockLimit"], "equivalentWidth");
    assert!(diagnostic.get("finishStockObservedMm").is_none());
    assert_eq!(diagnostic["equivalentSideWidthMm"], 4.);
    assert_eq!(diagnostic["flankContactLimitDegrees"], 45.);
    assert_eq!(diagnostic["flankContactDegrees"], 90.);
    assert_eq!(diagnostic["flankSampleHeightMm"], 0.42);
    assert_eq!(diagnostic["at"], json!({"frame":"setup","xyz":[4.,5.,-1.]}));
    let detail = diagnostic["detail"].as_str().unwrap();
    assert!(detail.contains("An angular observation."), "{detail}");
    assert!(
        !detail.contains("Rough") && !detail.contains("allowance"),
        "{detail}"
    );
}

#[test]
fn flat_finish_depth_advice_uses_the_measurement_independent_of_error_wording() {
    use chipwise_camcore::pipeline::{PlanError, Stage};

    let setup = json!({"origin_model":[1.,2.,3.],"rotation":[[1,0,0],[0,1,0],[0,0,1]]});
    let mut source = PlanError::new(
        &OpId("floor".into()),
        Stage::Linking,
        Some(Point3::new(5., 7., 2.)),
        PlanErrorKind::ExcessFinishStock,
        "Reworded linker explanation.",
    );
    source.finish_stock = Some(FinishStockEvidence {
        dimension: FinishStockLimit::Depth,
        configured_limit_mm: 0.2,
        checked_limit_mm: 0.23,
        observed_mm: Some(1.17),
        stock_above_tip_mm: None,
    });
    let diagnostic = floor_link_error(
        source.into(),
        &setup,
        false,
        FloorPreparation {
            skin_mm: 0.12,
            at_model_top: false,
        },
    )
    .diagnostic(&setup);
    assert_eq!(diagnostic["code"], "finish_stock");
    assert_eq!(diagnostic["at"], json!({"frame":"setup","xyz":[4.,5.,-1.]}));
    assert_eq!(diagnostic["finishStockObservedMm"], 1.17);
    assert_eq!(diagnostic["finishStockLimitMm"], 0.2);
    assert_eq!(diagnostic["finishStockCheckedLimitMm"], 0.23);
    let detail = diagnostic["detail"].as_str().unwrap();
    assert!(detail.starts_with(
        "Incoming stock stands 1.17 mm above the floor at setup X4.00, Y5.00, Z-1.00 mm."
    ));
    assert!(detail.contains("Adaptive Roughing in the same orientation"));
    assert!(detail.contains("0.12 mm above the programmed cut"));
    assert!(!detail.contains("overhang"));
    assert!(!detail.contains("Reworded"));

    let mut unresolved = PlanError::new(
        &OpId("floor".into()),
        Stage::Linking,
        Some(Point3::new(5., 7., 2.)),
        PlanErrorKind::FinishStockUnresolved,
        "Stock query exceeds the planning boundary budget of 100 samples.",
    );
    unresolved.finish_stock = Some(FinishStockEvidence {
        dimension: FinishStockLimit::Depth,
        configured_limit_mm: 0.2,
        checked_limit_mm: 0.23,
        observed_mm: None,
        stock_above_tip_mm: None,
    });
    let diagnostic =
        floor_link_error(unresolved.into(), &setup, false, TOP_PREP).diagnostic(&setup);
    assert_eq!(diagnostic["code"], "finish_stock_unresolved");
    assert_eq!(diagnostic["at"], json!({"frame":"setup","xyz":[4.,5.,-1.]}));
    assert!(diagnostic.get("finishStockObservedMm").is_none());
    assert!(
        diagnostic["detail"]
            .as_str()
            .unwrap()
            .contains("Inspect stock just before this pass")
    );
    assert!(
        !diagnostic["detail"]
            .as_str()
            .unwrap()
            .contains("Rough this")
    );
}

#[test]
fn flat_finish_default_coupon_operations_on_precleared_stock() {
    const FLOOR_PLAN_BUDGET_MS: f64 = 5_000.0;
    let enforce_budget =
        std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1");
    let registry = engine::NextRegistry::production();
    let cancellation = chipwise_camcore::pipeline::CancellationToken::default();
    let mut checked_untouched_top = false;
    for (sample, step, expected_floors) in COUPONS {
        let part = analyse_step(step).unwrap();
        // Resolve the default job's exact operations and feeds without
        // cutting its rectangular blank or changing its fixtures.
        let default_job = crate::Planner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                &engine::NextRegistry::default(),
            )
            .unwrap();
        let job = &default_job.job;
        let stock_bounds = job.stock.bounds(part.bbox).unwrap();
        let library = effective_tool_library(job).unwrap();
        let machine = job
            .machine_overrides
            .resolve(job.machine_definition().unwrap())
            .unwrap();
        let chain_geometry = engine::ChainGeometry::default();
        let mut generated = 0;
        for setup in default_job.plan["setups"].as_array().unwrap() {
            for target in setup["operations"].as_array().unwrap() {
                if target["kind"] != "flat_finish" || target["enabled"] != true {
                    continue;
                }
                let operation = job
                    .operations
                    .iter()
                    .find(|op| target["id"] == op.id)
                    .unwrap();
                let depth = target["flat_levels"][0]["z"].as_f64().unwrap();
                let stock = precleared_stock(stock_bounds, setup, depth, job.finish_tolerance_mm);
                let plan_for = |stock: &engine::stock::JobStock,
                                operation: &crate::Operation,
                                target: &Value| {
                    engine::run(
                        registry.planner(operation.kind.as_str()).unwrap(),
                        engine::PlanOperation::unrecorded(operation),
                        target,
                        engine::JobInputs {
                            part: &part,
                            job,
                            stock_bounds,
                            library: &library,
                            machine: &machine,
                            setup,
                            operation_setup: None,
                            index: None,
                            chain_geometry: &chain_geometry,
                            cache_scope: None,
                            production: false,
                            contact_backend: Default::default(),
                            cancellation: &cancellation,
                        },
                        stock,
                        &engine::stock_reads::Reads::new(),
                    )
                };
                let plan = |stock: &engine::stock::JobStock, operation: &crate::Operation| {
                    plan_for(stock, operation, target)
                };
                if sample == "pocket" && operation.name == "Finish top face Z-1" {
                    // The untouched 1 mm top skin is more than a floor finish
                    // takes but within what the cutter can: it plans, and
                    // says where the stock stood.
                    let blank = engine::stock::JobStock::new(stock_bounds, job.finish_tolerance_mm);
                    let planned =
                        plan(&blank, operation).expect("the top skin is within the safe limit");
                    let execution = planned.execution.expect("finishing stock warning");
                    let warning = &execution.readouts[engine::FINISH_STOCK_WARNING];
                    assert_eq!(warning["code"], "finish_stock");
                    assert_eq!(warning["limit"], "depth");
                    assert_eq!(warning["at"]["frame"], "setup");
                    assert!(
                        (warning["finishStockObservedMm"].as_f64().unwrap() - 1.).abs() < 0.005
                    );
                    assert_eq!(warning["findingEvidence"]["severity"], "warning");
                    let notes = execution.notes;
                    assert!(
                        notes.iter().any(|note| note.starts_with(
                            "Finishing through more stock than a finish takes. Incoming stock stands 1.00 mm above the floor at setup"
                        ) && note.contains("Rough this area first") && note.contains("cutter overhang")),
                        "{notes:?}"
                    );
                    let mut grouped = operation.clone();
                    let groups = crate::feature_groups::inspect(grouped.kind, target).unwrap();
                    assert_eq!(groups.len(), 1);
                    grouped.group_overrides = vec![crate::feature_groups::GroupOverride {
                        role: crate::feature_groups::SurfaceRole::Machine,
                        selector: groups[0].selector.clone(),
                        params: serde_json::Map::from_iter([(
                            "additionalAxialStock".into(),
                            json!(0.15),
                        )]),
                    }];
                    let edited = plan(&blank, &grouped).expect("a tangent floor cut leaves stock");
                    let Some(crate::intent::Target::Floor(goal)) =
                        edited.intent().map(|intent| &intent.target)
                    else {
                        panic!("expected an edited floor objective")
                    };
                    assert_eq!(goal.planes[0].cut_z, depth + 0.15);
                    let path = edited.path.as_ref().expect("checked finishing motion");
                    assert!(path.cutting_length() > 0.0);
                    let z = path
                        .spans
                        .iter()
                        .filter_map(|span| match span {
                            Span::ConstantAxis { moves, .. } => Some(moves),
                            _ => None,
                        })
                        .flatten()
                        .filter(|m| m.kind == MoveKind::Cut)
                        .flat_map(|m| [m.curve.start(), m.curve.end()])
                        .map(|p| {
                            goal.frame
                                .frame
                                .inverse()
                                .apply_point(PointIn::new(p))
                                .into_inner()
                                .z
                        })
                        .fold(f64::INFINITY, f64::min);
                    assert!((z - (depth + 0.15)).abs() < 1e-6);
                    // The STEP pocket's 14 mm wide mouth ends in a real
                    // floor four millimetres below this selected rim.
                    let bottom = depth - 4.0;
                    let cleared =
                        precleared_stock(stock_bounds, setup, bottom, job.finish_tolerance_mm);
                    // A width left behind when switching back from an explicit
                    // bridge must not expand the target or alter any stroke.
                    let default = plan(&cleared, operation).unwrap();
                    let Some(crate::intent::Target::Floor(goal)) =
                        default.intent().map(|intent| &intent.target)
                    else {
                        panic!("expected a floor objective")
                    };
                    assert_eq!(goal.opening_mode, super::FloorOpeningMode::Overhang);
                    assert!(goal.opening_floor_faces.is_empty());
                    for width in [0., 15.] {
                        let mut changed = operation.clone();
                        changed
                            .overrides
                            .insert("opening_mode".into(), json!("overhang"));
                        changed
                            .overrides
                            .insert("cut_over_holes_mm".into(), json!(width));
                        let edited = plan(&cleared, &changed).unwrap();
                        assert_eq!(edited.intent(), default.intent());
                        assert_eq!(edited.path, default.path);
                    }
                    for (mode, width, cap, bridges, cuts_bottom) in [
                        ("overhang", 0.0, Some(15.0), true, false),
                        ("overhang", 15.0, Some(0.0), false, false),
                        ("keep", 15.0, None, false, false),
                        ("keep", 15.0, Some(15.0), true, false),
                        ("over", 15.0, None, true, false),
                        ("overAndInto", 15.0, None, true, true),
                        ("overAndInto", 15.0, Some(15.0), true, false),
                        ("overAndInto", 15.0, Some(0.0), false, false),
                        ("overAndInto", 13.0, None, false, false),
                    ] {
                        let mut edited = operation.clone();
                        edited.overrides.insert("opening_mode".into(), json!(mode));
                        edited
                            .overrides
                            .insert("cut_over_holes_mm".into(), json!(width));
                        if let Some(cap) = cap {
                            edited.group_overrides = vec![crate::feature_groups::GroupOverride {
                                role: crate::feature_groups::SurfaceRole::Machine,
                                selector: groups[0].selector.clone(),
                                params: serde_json::Map::from_iter([(
                                    "cutOverHoles".into(),
                                    json!(cap),
                                )]),
                            }];
                        }
                        let planned = plan(&cleared, &edited)
                            .unwrap_or_else(|error| panic!("{mode} {width}: {error}"));
                        let Some(crate::intent::Target::Floor(goal)) =
                            planned.intent().map(|intent| &intent.target)
                        else {
                            panic!("expected a floor objective");
                        };
                        assert_eq!(goal.opening_floor_faces.len(), usize::from(cuts_bottom));
                        let to_chart = goal.frame.frame.inverse();
                        let mut crossed = false;
                        let mut deepest = f64::INFINITY;
                        for mov in planned
                            .path
                            .as_ref()
                            .unwrap()
                            .spans
                            .iter()
                            .filter_map(|span| match span {
                                Span::ConstantAxis { moves, .. } => Some(moves),
                                _ => None,
                            })
                            .flatten()
                            .filter(|m| m.kind == MoveKind::Cut)
                        {
                            let length = mov.curve.length();
                            for i in 0..=10 {
                                let part = mov.curve.point_at(length * f64::from(i) / 10.0);
                                let z = to_chart.apply_point(PointIn::new(part)).into_inner().z;
                                deepest = deepest.min(z);
                                crossed |= (z - depth).abs() < 1e-6
                                    && part.x.abs() < 3.0
                                    && part.y.abs() < 3.0;
                            }
                        }
                        assert_eq!(crossed, bridges, "{mode} {width}");
                        let expected_depth = if cuts_bottom { bottom } else { depth };
                        assert!(
                            (deepest - expected_depth).abs() < 1e-6,
                            "{mode} {width}: {deepest}"
                        );
                        if cuts_bottom {
                            let Err(error) = plan(&blank, &edited) else {
                                panic!("the unroughed pocket must fail its stock check");
                            };
                            assert_eq!(error.diagnostic(setup)["code"], "finish_stock");
                        }
                    }
                    let lower = setup["operations"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|candidate| {
                            candidate["kind"] == "flat_finish"
                                && candidate["flat_levels"][0]["z"]
                                    .as_f64()
                                    .is_some_and(|z| (z - bottom).abs() < 1e-6)
                        })
                        .expect("modeled lower floor");
                    let lower_faces = flat_target_faces(lower).unwrap();
                    let mut combined = target.clone();
                    combined["target_faces"] = json!(
                        flat_target_faces(target)
                            .unwrap()
                            .union(&lower_faces)
                            .collect::<Vec<_>>()
                    );
                    combined["flat_levels"]
                        .as_array_mut()
                        .unwrap()
                        .extend(lower["flat_levels"].as_array().unwrap().iter().cloned());
                    let mut grouped = operation.clone();
                    grouped.group_overrides = serde_json::from_value(json!([{
                        "selector":{"faces":lower_faces},
                        "params":{"additionalAxialStock":0.2}
                    }]))
                    .unwrap();
                    for (base, extra) in [(0.0, 0.2), (0.3, 0.2), (0.3, 0.0)] {
                        grouped
                            .overrides
                            .insert("bottom_allowance_mm".into(), json!(base));
                        if extra == 0.0 {
                            grouped.group_overrides.clear();
                        }
                        let planned = plan_for(&cleared, &grouped, &combined).unwrap();
                        let Some(crate::intent::Target::Floor(goal)) =
                            planned.intent().map(|intent| &intent.target)
                        else {
                            panic!("expected two floor levels");
                        };
                        let to_chart = goal.frame.frame.inverse();
                        let expected = [depth + base, bottom + base + extra];
                        let mut length_at_depth = [0.0; 2];
                        for mov in planned
                            .path
                            .as_ref()
                            .unwrap()
                            .spans
                            .iter()
                            .filter_map(|span| match span {
                                Span::ConstantAxis { moves, .. } => Some(moves),
                                _ => None,
                            })
                            .flatten()
                            .filter(|m| m.kind == MoveKind::Cut)
                        {
                            let z_at =
                                |point| to_chart.apply_point(PointIn::new(point)).into_inner().z;
                            let index = expected
                                .iter()
                                .position(|&z| {
                                    (z_at(mov.curve.start()) - z).abs() < 1e-6
                                        && (z_at(mov.curve.end()) - z).abs() < 1e-6
                                })
                                .expect("feed cut belongs to one requested floor");
                            length_at_depth[index] += mov.curve.length();
                        }
                        assert!(
                            length_at_depth.iter().all(|&length| length > 10.0),
                            "{expected:?}: {length_at_depth:?}"
                        );
                    }
                    checked_untouched_top = true;
                }
                let start = Instant::now();
                let result = plan(&stock, operation);
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                let report = match result {
                    Ok(planned) => {
                        // Publishing a plan starts the spindle at this speed.
                        assert!(planned.spindle_rpm.is_some_and(|rpm| rpm > 0.0));
                        let Some(crate::intent::Target::Floor(goal)) =
                            planned.intent().map(|intent| &intent.target)
                        else {
                            panic!("expected a flat finishing objective")
                        };
                        let [plane] = &*goal.planes else {
                            panic!("one selected level")
                        };
                        assert!((plane.nominal_floor_z - depth).abs() < 1e-6);
                        // Each coupon has a top and an enclosed floor, including
                        // both sides of the flip coupon with opposite tool axes.
                        let prep = FloorPreparation::for_goal(goal, setup);
                        assert_eq!(prep.at_model_top, depth == -1., "{sample} {depth}");
                        assert!(!plane.faces.is_empty());
                        let to_chart = goal.frame.frame.inverse();
                        let path = planned.path.as_ref().unwrap();
                        let deepest = path
                            .spans
                            .iter()
                            .filter_map(|span| match span {
                                Span::ConstantAxis { moves, .. } => Some(moves),
                                _ => None,
                            })
                            .flatten()
                            .filter(|m| m.kind == MoveKind::Cut)
                            .flat_map(|m| [m.curve.start(), m.curve.end()])
                            .map(|p| to_chart.apply_point(PointIn::new(p)).into_inner().z)
                            .fold(f64::INFINITY, f64::min);
                        assert!(
                            (deepest - plane.cut_z).abs() < 1e-6,
                            "{deepest} vs {plane:?}"
                        );
                        generated += 1;
                        assert!(path.cutting_length() > 0.0);
                        assert!(
                            path.spans.iter().any(|span| match span {
                                Span::ConstantAxis { moves, .. } =>
                                    moves.iter().any(|m| m.kind == MoveKind::Plunge),
                                _ => false,
                            }),
                            "{}",
                            operation.id
                        );
                        json!({"status":"generated","cut_mm":path.cutting_length(),"tool":path.tool.0})
                    }
                    Err(error) => json!({"status":"refused","reason":error.to_string()}),
                };
                eprintln!(
                    "{}",
                    json!({"sample":sample,"setup":operation.setup,"floor":operation.name,"plan_ms":elapsed_ms,"result":report})
                );
                if enforce_budget {
                    assert!(
                        elapsed_ms < FLOOR_PLAN_BUDGET_MS,
                        "{sample}: {} took {elapsed_ms:.1} ms",
                        operation.name
                    );
                }
            }
        }
        assert_eq!(
            generated, expected_floors,
            "Default {sample} floors with cleared entries"
        );
    }
    assert!(checked_untouched_top);
}

// A lead set on a flat finish goes in where it fits and the planning record
// says why where it does not (#177). The pocket coupon's open top face takes
// it on both patterns. In its closed pocket the rows take it where it clears
// the walls. The offset loop can move off the corner to fit the smaller pair.
#[test]
fn a_set_floor_lead_goes_in_where_it_fits_and_says_why_where_not() {
    use chipwise_camcore::link::LeadObstacle;

    use crate::engine::leads::LeadEnd;
    let mut checked = 0;
    let registry = engine::NextRegistry::production();
    let cancellation = chipwise_camcore::pipeline::CancellationToken::default();
    let (_, step, _) = COUPONS[0];
    let part = analyse_step(step).unwrap();
    let default_job = crate::Planner::default()
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &engine::NextRegistry::default(),
        )
        .unwrap();
    let job = &default_job.job;
    let stock_bounds = job.stock.bounds(part.bbox).unwrap();
    let library = effective_tool_library(job).unwrap();
    let machine = job
        .machine_overrides
        .resolve(job.machine_definition().unwrap())
        .unwrap();
    let chain_geometry = engine::ChainGeometry::default();
    for setup in default_job.plan["setups"].as_array().unwrap() {
        for target in setup["operations"].as_array().unwrap() {
            if target["kind"] != "flat_finish" || target["enabled"] != true {
                continue;
            }
            let base = job
                .operations
                .iter()
                .find(|op| target["id"] == op.id)
                .unwrap();
            let depth = target["flat_levels"][0]["z"].as_f64().unwrap();
            let stock = precleared_stock(stock_bounds, setup, depth, job.finish_tolerance_mm);
            for overrides in [
                json!({}),
                json!({"lead_in_radius_mm": 1.0}),
                json!({"lead_in_radius_mm": 1.0, "pattern": "offset"}),
                json!({"lead_in_radius_mm": 12.0, "pattern": "offset"}),
            ] {
                let mut operation = base.clone();
                for (key, value) in overrides.as_object().unwrap() {
                    operation.overrides.insert(key.clone(), value.clone());
                }
                let planned = engine::run(
                    registry.planner(operation.kind.as_str()).unwrap(),
                    engine::PlanOperation::unrecorded(&operation),
                    target,
                    engine::JobInputs {
                        part: &part,
                        job,
                        stock_bounds,
                        library: &library,
                        machine: &machine,
                        setup,
                        operation_setup: None,
                        index: None,
                        chain_geometry: &chain_geometry,
                        cache_scope: None,
                        production: false,
                        contact_backend: Default::default(),
                        cancellation: &cancellation,
                    },
                    &stock,
                    &engine::stock_reads::Reads::new(),
                );
                let planned = planned.unwrap();
                let moves: Vec<_> = planned
                    .path
                    .iter()
                    .flat_map(|path| &path.spans)
                    .filter_map(|span| match span {
                        Span::ConstantAxis { moves, .. } => Some(moves),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                let horizontal: Vec<_> = moves
                    .iter()
                    .filter(|m| {
                        m.kind == MoveKind::Lead
                            && matches!(m.curve, chipwise_geom::Curve3::Arc { .. })
                            && m.curve.start().z == m.curve.end().z
                    })
                    .map(|m| m.curve)
                    .collect();
                let arcs = horizontal.len();
                let record = &planned.record.leads;
                let label = format!("{} {overrides}: {arcs} arcs, {record:?}", operation.name);
                let offset = overrides.get("pattern").is_some();
                match (operation.name.as_str(), overrides.get("lead_in_radius_mm")) {
                    (_, None) => assert!(arcs == 0 && record.is_empty(), "{label}"),
                    ("Finish top face Z-1", Some(_)) => {
                        assert!(arcs > 0 && record.is_empty(), "{label}")
                    }
                    ("Finish floor Z-5", Some(radius)) if offset && radius == 1.0 => {
                        let [entry, exit] = horizontal.as_slice() else {
                            panic!("{label}")
                        };
                        assert!(record.is_empty(), "{label}");
                        for arc in [entry, exit] {
                            assert!((arc.radius().unwrap() - 1.).abs() < 1e-8, "{label}");
                        }
                        let mut cuts = moves.iter().filter(|m| m.kind == MoveKind::Cut);
                        let first = cuts.next().unwrap().curve;
                        let last = cuts.next_back().unwrap().curve;
                        for (a, b) in [(*entry, first), (last, *exit)] {
                            assert!(a.end().distance(b.start()) < 1e-8, "{label}");
                            assert!(
                                a.tangent_at(a.length()).get().dot(b.tangent_at(0.).get())
                                    > 1. - 1e-8,
                                "{label}"
                            );
                        }
                        // The pocket is 20 by 14 with R3 corners. For a cutter
                        // at least as large as the corner radius, the allowed
                        // centre region is a rectangle. Check the entire lead
                        // curves, including the vertical turn off the floor.
                        let tool = &planned.path.as_ref().unwrap().tool.0;
                        let cutter = library["tools"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|t| t["id"] == tool.as_str())
                            .unwrap();
                        let r = cutter["diameter"].as_f64().unwrap() / 2.;
                        assert!(r >= 3.);
                        for m in moves.iter().filter(|m| m.kind == MoveKind::Lead) {
                            let bb = m.curve.bounds();
                            for p in [bb.min, bb.max] {
                                assert!(p.x.abs() + r <= 10. + job.finish_tolerance_mm, "{p:?}");
                                assert!(p.y.abs() + r <= 7. + job.finish_tolerance_mm, "{p:?}");
                                assert!(p.z >= 6. - job.finish_tolerance_mm, "{p:?}");
                            }
                        }
                    }
                    ("Finish floor Z-5", Some(_)) => {
                        assert_eq!(arcs > 0, !offset, "{label}");
                        // Both ends of the pass that went without say the part was in the way.
                        assert!(
                            [LeadEnd::In, LeadEnd::Out]
                                .iter()
                                .all(|end| record.iter().any(|lead| lead.end == *end
                                    && lead.obstacle == Some(LeadObstacle::Part))),
                            "{label}"
                        );
                    }
                    (name, _) => panic!("unexpected flat finish {name}"),
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 8);
}

pub(in crate::engine) fn precleared_stock(
    bounds: Bounds,
    setup: &Value,
    depth: f64,
    tolerance: f64,
) -> engine::stock::JobStock {
    // Keep a slab below the target as an ideal cleared-stock fixture. The
    // complete STEP model is still the protected part in the app's chain.
    let (frame, axis) = environment::operation_frame(setup).unwrap();
    let cap = frame
        .apply_point(PointIn::new(Point3::new(0.0, 0.0, depth - 2.0 * tolerance)))
        .into_inner();
    let axis = axis.get().to_array();
    let dimension = axis
        .into_iter()
        .position(|component| component.abs() > 0.99)
        .unwrap();
    let other_side = cap[dimension] - 1.0 * axis[dimension];
    let mut min = bounds.min;
    let mut max = bounds.max;
    min[dimension] = cap[dimension].min(other_side);
    max[dimension] = cap[dimension].max(other_side);
    let dexels = DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
        DexelSettings {
            spacing: Some(0.5),
            finish_tolerance: tolerance,
        },
    )
    .unwrap();
    engine::stock::JobStock::with_test_stock(bounds, tolerance, dexels)
}

#[path = "params_tests.rs"]
mod params_tests;

pub(in crate::engine) fn native_kind(library: &str) -> &'static str {
    engine::spec::specs()
        .iter()
        .find(|spec| spec.capabilities.library == Some(library))
        .unwrap()
        .native_kind
        .as_str()
}

pub(in crate::engine) fn assert_parameter_errors(
    planner: &dyn NextPlanner,
    geometry: &Value,
    tool: Option<&Value>,
    baseline: &Value,
    cases: &[(Value, &str)],
) {
    for (patch, expected) in cases {
        let mut authored = baseline.clone();
        for (source, fields) in patch.as_object().unwrap() {
            for (key, value) in fields.as_object().unwrap() {
                authored[source][key] = value.clone();
            }
        }
        let Err(error) = plan_with_stub(planner, geometry, tool, &authored, &|_, _| {
            panic!("Unexpected chain call for {authored}")
        }) else {
            panic!("Expected a parameter error for {authored}");
        };
        assert_eq!(error.to_string(), *expected, "{authored}");
    }
}

/// A kind the planner plans, for authored test operations that leave it out.
pub(in crate::engine) fn with_planner_kind(planner: &dyn NextPlanner, authored: &Value) -> Value {
    let mut authored = authored.clone();
    if authored.get("kind").is_none() {
        let kind = engine::spec::specs()
            .iter()
            .find(|spec| (spec.planner)().planner_type() == planner.planner_type())
            // A stand-in planner takes any kind.
            .map_or(engine::spec::OpKind::Roughing, |spec| spec.native_kind);
        authored["kind"] = json!(kind);
    }
    authored
}

pub(in crate::engine) fn plan_with_stub(
    planner: &dyn NextPlanner,
    geometry: &Value,
    tool: Option<&Value>,
    authored: &Value,
    chain: &PlanChain<'_>,
) -> Result<PlannedOperation, NextPlanError> {
    use crate::{
        Operation, Part, Setup,
        engine::{
            ChainGeometry, JobInputs, OperationChain, frame::OperationFrame, stock::JobStock,
        },
    };

    let setup = Setup::default();
    let job = Job::default();
    let resolved_setup = json!({
        "origin_model": [0., 0., 0.],
        "rotation": [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        "stock": {"min": [0., 0., -10.], "max": [10., 10., 0.]},
        "part_bounds": {"min": [0., 0., -10.], "max": [10., 10., 0.]}
    });
    let (frame, axis) = environment::operation_frame(&resolved_setup).unwrap();
    let part = Part {
        model: None,
        sha256: String::new(),
        bbox: Bounds {
            min: [0., 0., -10.],
            max: [10., 10., 0.],
        },
        analysis: Value::Null,
        mesh: json!({
            "positions": [0., 0., 0., 10., 0., 0., 0., 10., 0.],
            "indices": [0, 1, 2],
            "faces": [[0, 1]]
        }),
    };
    let operation = Operation {
        id: "test-op".into(),
        ..serde_json::from_value(with_planner_kind(planner, authored)).unwrap()
    };
    let machine = crate::cutting::machine_profile(&job.machine).unwrap();
    let machine_definition = crate::catalogs::machine_profile(&job.machine).unwrap();
    let chain_geometry = ChainGeometry::default();
    let stock = JobStock::new(part.bbox, job.finish_tolerance_mm);
    let inputs = JobInputs {
        part: &part,
        job: &job,
        stock_bounds: part.bbox,
        library: &effective_tool_library(&job).unwrap(),
        machine: &machine,
        setup: &resolved_setup,
        operation_setup: None,
        index: None,
        chain_geometry: &chain_geometry,
        cache_scope: None,
        production: true,
        contact_backend: Default::default(),
        cancellation: &Default::default(),
    };
    let operation_chain = OperationChain {
        support_floor: f64::INFINITY,
        crest: None,
        reads: &crate::engine::stock_reads::Reads::new(),
        inputs,
        operation: crate::engine::PlanOperation::unrecorded(&operation),
        job_stock: &stock,
        seeds_rolling_stock: false,
        stock: None,
    };
    planner.plan(
        NextPlanInput {
            resolution: Default::default(),
            job: &job,
            operation: crate::engine::PlanOperation::unrecorded(&operation),
            geometry,
            setup: &setup,
            resolved_setup: &resolved_setup,
            operation_setup: &resolved_setup,
            frame: Ok(OperationFrame { frame, axis }),
            part: &part,
            chain_geometry: &chain_geometry,
            stock: &job.stock,
            stock_bounds: part.bbox,
            tools: &[],
            tool,
            machine: &machine,
            machine_definition,
            chain: &operation_chain,
            contact_backend: inputs.contact_backend,
        },
        chain,
    )
}

#[test]
fn authored_floor_group_controls_the_typed_target_and_the_shared_pattern() {
    let mut geometry = json!({"target_faces":[0], "flat_levels":[{"faces":[0], "z":0.}]});
    crate::feature_groups::bind_floor_patches(&mut geometry, &[]).unwrap();
    let tool = json!({"id":"mill", "type":"end_mill", "diameter":2., "flute_length":5.});
    let op = |allowance: Option<f64>| {
        json!({
            "calculated":{"feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.},
            "overrides":{"stepover_mm":0.75},
            "groupOverrides": allowance.map_or_else(|| json!([]), |value: f64| {
                json!([{"selector":{"faces":[0]},"params":{"additionalAxialStock":value}}])
            }),
        })
    };
    for (allowance, cut_z) in [(Some(0.2), 0.2), (None, 0.)] {
        let calls = std::cell::Cell::new(0);
        let planned = plan_with_stub(
            &Planner,
            &geometry,
            Some(&tool),
            &op(allowance),
            &|input, _| {
                calls.set(calls.get() + 1);
                assert_eq!(input.op.0, "test-op");
                assert_eq!(input.tool.0, "mill");
                assert_eq!(
                    input.selection().avoid.len(),
                    usize::from(allowance.is_some())
                );
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        assert_eq!(calls.get(), 1);
        let Some(crate::intent::Target::Floor(goal)) =
            planned.intent().map(|intent| &intent.target)
        else {
            panic!("expected exact floor target");
        };
        assert_eq!(goal.planes.len(), 1);
        assert_eq!(
            goal.planes[0].faces,
            [chipwise_geom::FaceId(0)].into_iter().collect()
        );
        assert_eq!(goal.planes[0].cut_z, cut_z);
        assert_eq!(goal.planes[0].floor_allowance_mm, allowance);
    }
}
