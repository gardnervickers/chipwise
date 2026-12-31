use std::time::Instant;

use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::{Job, Operation, analyse_step, effective_tool_library, engine};

use crate::engine::trace::params_tests::assert_param_errors;

#[test]
fn wall_reach_context_keeps_the_failed_leg_and_does_not_confuse_flute_and_stickout() {
    use chipwise_camcore::pipeline::{LinkRefusal, StockMotionFailure};
    use chipwise_stockview::{Component, proof::Reason};
    let diagnostic = |height, flute, stickout, component| {
        let mut err = PlanError::new(
            &OpId("wall".into()),
            Stage::Linking,
            None,
            PlanErrorKind::CollisionUnresolved,
            "Check stopped.",
        );
        err.link_refusal = Some(LinkRefusal::StockMotion {
            leg: Some((3, 4)),
            failure: StockMotionFailure::Unresolved {
                component,
                reason: Reason::Work,
            },
        });
        wall_reach_context(err.into(), height, flute, stickout).diagnostic(&Value::Null)
    };
    for height in [8., 9.] {
        let result = diagnostic(height, 8., 11., Some(Component::Shank));
        assert_eq!(result["stockComponent"], "shank");
        assert_eq!(result["stockOutcome"], "unresolved");
        assert_eq!(result["stockReason"], "work");
        assert_eq!(result["stockSpan"], 3);
        assert_eq!(result["stockItem"], 4);
        let detail = result["detail"].as_str().unwrap();
        assert!(detail.contains(&format!("{height:.3} mm with 8.000 mm flutes")));
    }
    for result in [
        diagnostic(7.9, 8., 11., None),
        diagnostic(8., 9., 8., None),
        diagnostic(8., 8., 11., Some(Component::Holder)),
        diagnostic(8., 8., 11., Some(Component::Cutter)),
    ] {
        assert_eq!(result["detail"], "Check stopped.");
    }
}

#[test]
fn only_coaxial_analytic_arcs_qualify_in_the_cutting_frame() {
    use chipwise_geom::glam::DQuat;
    let frame = Rigid::from_rotation_translation(
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
        Point3::new(30., 7., -12.),
    )
    .unwrap();
    // Setup centre (2,-1) with both senses of the model X axis. The two
    // faces use different reference planes along that axis.
    let faces = json!([
        {"id":0,"kind":"cylinder","origin":[30.,6.,-14.],"direction":[1.,0.,0.],"radius":4.125},
        {"id":1,"kind":"cylinder","origin":[24.,6.,-14.],"direction":[-1.,0.,0.],"radius":4.125}
    ]);
    let band: ResolvedBand = serde_json::from_value(json!({
        "profile":[[6.125,-1.,1.],[-2.125,-1.,1.]],"closed":true,"side":"inside",
        "top_z":0., "floor_z":-6., "faces":[0,1], "wall_mesh_reserve_mm":0.042
    }))
    .unwrap();
    let guide = Contour2::from_bulges(&band.profile, true, 1e-8).unwrap();
    let reserve = |g: &Contour2, f: &Value| band.reserve(band.cylinder(g, f, frame, None).as_ref());
    assert_eq!(reserve(&guide, &faces), 0.);
    assert_eq!(reserve(&guide.reversed(), &faces), 0.);
    // An open arc straddles the periodic seam.
    let open = |x, bulge| {
        Contour2::from_bulges(
            &[[2., -5.125, bulge], [x, -1., bulge], [2., 3.125, 0.]],
            false,
            1e-8,
        )
        .unwrap()
    };
    let quarter = std::f64::consts::SQRT_2 - 1.;
    assert_eq!(reserve(&open(6.125, quarter), &faces), 0.);
    assert_eq!(reserve(&open(6.12501, quarter), &faces), 0.042);
    assert_eq!(reserve(&open(6.125, 0.), &faces), 0.042);
    assert_eq!(reserve(&open(6.125, 0.4), &faces), 0.042);
    for (key, value) in [
        ("kind", json!("cone")),
        ("direction", json!([-1., 0.000001, 0.])),
        ("radius", json!(4.1251)),
        ("origin", json!([24., 6.0001, -14.])),
        ("id", json!(3)),
    ] {
        let mut changed = faces.clone();
        changed[1][key] = value;
        assert_eq!(reserve(&guide, &changed), 0.042, "{key}");
    }
    let unknown = reserve(&guide, &Value::Null);
    assert_eq!(unknown, 0.042);
    assert!(mesh_limit_note(2, unknown, 0.042).is_none());
    let note = mesh_limit_note(2, unknown, 0.03).unwrap();
    assert!(note.contains("band 2") && note.contains("0.0420 mm") && note.contains("0.0300 mm"));
}

const SAMPLES: [(&str, &[u8], usize, usize); 3] = [
    (
        "bracket",
        include_bytes!("../../../../../../cam/samples/bracket.step"),
        2,
        2,
    ),
    (
        "manifold",
        include_bytes!("../../../../../../cam/samples/manifold.step"),
        6,
        6,
    ),
    (
        "mold",
        include_bytes!("../../../../../../cam/samples/mold.step"),
        // With no combined surface pass, the shoulder belongs to Wall finish.
        1,
        1,
    ),
];

struct ParameterFixture {
    has_tool: bool,
}

impl NextPlanner for ParameterFixture {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let tool = json!({
            "id": "test-tool", "type": "end_mill", "diameter": 3.,
            "flute_length": 5., "stickout": 6.,
        });
        Planner.plan(
            NextPlanInput {
                tool: self.has_tool.then_some(&tool),
                ..input
            },
            chain,
        )
    }
}

#[test]
fn wall_finish_parameter_errors() {
    let geometry = json!({"wall_bands": [{
        "profile": [[0., 0., 0.], [5., 0., 0.]], "closed": false,
        "side": "inside", "top_z": 0., "floor_z": -2.,
    }]});
    let baseline = json!({
        "kind": crate::spec::OpKind::OutsideProfile,
        "params": {"feed_mm_min": {"value": 100.}},
        "calculated": {
            "feed_mm_min": 90., "plunge_mm_min": 50., "spindle_rpm": 1000.,
            "stepover_mm": 0.1, "stepdown_mm": 0.5, "bottom_allowance_mm": 0.05,
            "starting_stock_mm": 0.1, "spring_passes": 0., "cut_direction": "climb",
        },
    });
    assert_param_errors(
        &ParameterFixture { has_tool: true },
        &geometry,
        &baseline,
        &[
            (
                json!({"calculated": {"stickout_mm": "bad"}}),
                "test-op: Mounted stickout must be positive.",
            ),
            (
                json!({"calculated": {"stickout_mm": 0.}}),
                "test-op: Mounted stickout must be positive.",
            ),
            (
                json!({"overrides": {"floor_z_mm": "bad"}}),
                "test-op: Floor depth must be finite.",
            ),
            (
                json!({"overrides": {"floor_z_mm": 0.}}),
                "test-op: The wall depth limit leaves no wall band to finish.",
            ),
            (
                json!({"calculated": {"cut_direction": "unknown"}}),
                "test-op: Choose climb or conventional for cut direction",
            ),
            (
                json!({"overrides": {"start_point": "left"}}),
                "test-op: Profile start must be auto or a setup XY point",
            ),
            (
                json!({"overrides": {"lead_in_radius_mm": -1.}}),
                "test-op: Lead-in radius must be zero or more.",
            ),
            (
                json!({"overrides": {"lead_in_sweep_deg": 200.}}),
                "test-op: Lead-in sweep angle must be more than 0° and at most 180°.",
            ),
            (
                json!({"overrides": {"lead_in_radius_mm": 0.}}),
                "test-op: Wall finishing needs a lead-in and a lead-out arc or line, so the tool reaches depth off the wall.",
            ),
            (
                json!({"overrides": {"lead_out_different": true, "lead_out_radius_mm": 0.}}),
                "test-op: Wall finishing needs a lead-in and a lead-out arc or line, so the tool reaches depth off the wall.",
            ),
            (
                json!({"overrides": {"tabs": true}}),
                "test-op: For holding tabs or breakthrough, select a profile and set the cutter side explicitly.",
            ),
            (
                json!({"overrides": {"breakthrough_mm": 0.1}}),
                "test-op: For holding tabs or breakthrough, select a profile and set the cutter side explicitly.",
            ),
            (
                json!({"overrides": {"side": "outside"}}),
                "test-op: These faces define the cutting side. Select an edge chain to specify a different side.",
            ),
            (
                json!({"overrides": {"tangential_extension_mm": 1.0}}),
                "test-op: Extend an open profile with an explicit cutter side. The selected wall ends at the model boundary.",
            ),
            (
                json!({"overrides": {"roughing_stepdown_mm": 1.0}}),
                "test-op: roughing_stepdown_mm applies to blank removal. Select an outline with an explicit cutter side to use it.",
            ),
            (
                json!({"overrides": {"compensation": "wear", "lead_in_radius_mm": 0.5}}),
                "test-op: Wear compensation requires a straight segment on both leads.",
            ),
            (
                json!({"calculated": {"spring_passes": "bad"}}),
                "test-op: spring passes must be a finite number",
            ),
            (
                json!({"calculated": {"spring_passes": -1.}}),
                "test-op: spring passes must be a whole number between 0 and 256",
            ),
            (
                json!({"calculated": {"spring_passes": 0.5}}),
                "test-op: spring passes must be a whole number between 0 and 256",
            ),
            (
                json!({"calculated": {"spring_passes": 2.}}),
                "test-op: The contour strategy supports one spring pass",
            ),
            (
                json!({"calculated": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"calculated": {"stepover_mm": 0.}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"calculated": {"bottom_allowance_mm": "bad"}}),
                "test-op: bottom_allowance_mm must be finite and nonnegative.",
            ),
            (
                json!({"calculated": {"bottom_allowance_mm": -1.}}),
                "test-op: bottom_allowance_mm must be finite and nonnegative.",
            ),
            (
                json!({"overrides":{"multiple_depths":true}, "params":{"stepdown_mm":{"value":"bad"}}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"overrides": {"multiple_depths": true, "stepdown_mm": -1.}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"calculated": {"starting_stock_mm": "bad"}}),
                "test-op: starting_stock_mm must be finite and nonnegative.",
            ),
            (
                json!({"calculated": {"starting_stock_mm": -1.}}),
                "test-op: starting_stock_mm must be finite and nonnegative.",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op: Clearance Z must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0.}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": "bad"}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": -1.}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": 0.}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"overrides": {"feed_mm_min": null, "spindle_rpm": "bad"}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({
                    "overrides": {"feed_mm_min": 100., "spindle_rpm": "bad"},
                    "params": {"feed_mm_min": {"value": "bad"}},
                }),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {
                    "cut_direction": false, "spring_passes": null,
                    "bottom_allowance_mm": null, "starting_stock_mm": null,
                    "feed_mm_min": "bad",
                }}),
                "test-op: feed_mm_min must be positive.",
            ),
        ],
    );
    let mut single_depth = baseline.clone();
    single_depth["overrides"] = json!({"multiple_depths": false, "stepdown_mm": "bad"});
    let reached = std::cell::Cell::new(false);
    engine::next_floor::tests::plan_with_stub(
        &ParameterFixture { has_tool: true },
        &geometry,
        None,
        &single_depth,
        &|_, _| {
            reached.set(true);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    assert!(reached.get());
    assert_param_errors(
        &ParameterFixture { has_tool: false },
        &geometry,
        &baseline,
        &[
            (
                json!({"calculated": {"notes": [false], "stickout_mm": "bad"}}),
                "test-op: Select a flat end mill that reaches the wall band.",
            ),
            (
                json!({"calculated": {"notes": ["The wall needs a longer tool."], "stickout_mm": "bad"}}),
                "test-op: The wall needs a longer tool.",
            ),
        ],
    );
}

#[test]
fn wall_finish_default_sample_operations_on_precleared_stock() {
    const WALL_PLAN_BUDGET_MS: f64 = 5_000.0;
    let enforce_budget = std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|v| v == "1");
    let registry = engine::NextRegistry::production();
    let cancellation = chipwise_camcore::pipeline::CancellationToken::default();
    let mut checked_blank = false;
    let mut checked_floor_limit = false;
    for (sample, step, expected_walls, expected_generated) in SAMPLES {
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
        let reopened = crate::Planner::default()
            .outline(&part, job.clone(), &engine::NextRegistry::default())
            .unwrap();
        let stock_bounds = job.stock.bounds(part.bbox).unwrap();
        let library = effective_tool_library(job).unwrap();
        let machine = job
            .machine_overrides
            .resolve(job.machine_definition().unwrap())
            .unwrap();
        let chain_geometry = engine::ChainGeometry::default();
        let mut count = 0;
        let mut generated = 0;
        for setup in default_job.plan["setups"].as_array().unwrap() {
            for target in setup["operations"].as_array().unwrap() {
                if target["kind"] != crate::spec::OpKind::OutsideProfile
                    || target["wall_bands"].as_array().is_none_or(Vec::is_empty)
                    || target["enabled"] != true
                {
                    continue;
                }
                count += 1;
                let operation = job
                    .operations
                    .iter()
                    .find(|op| target["id"] == op.id)
                    .unwrap();
                if operation.name.starts_with("Finish shoulder wall") {
                    let matching: Vec<_> = reopened
                        .job
                        .operations
                        .iter()
                        .filter(|op| {
                            op.kind == crate::spec::OpKind::OutsideProfile
                                && op.setup == operation.setup
                                && op.name == operation.name
                        })
                        .map(|op| op.id.as_str())
                        .collect();
                    assert_eq!(matching, [operation.id.as_str()], "{sample}");
                }
                let floor = target["floor_z"].as_f64().unwrap();
                let stock = engine::next_floor::tests::precleared_stock(
                    stock_bounds,
                    setup,
                    floor,
                    job.finish_tolerance_mm,
                );
                let plan_target =
                    |operation: &Operation, stock: &engine::stock::JobStock, target: &Value| {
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
                let plan = |operation: &Operation, stock: &engine::stock::JobStock| {
                    plan_target(operation, stock, target)
                };
                let start = Instant::now();
                let result = plan(operation, &stock);
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                let planned =
                    result.unwrap_or_else(|error| panic!("{sample}: {}: {error}", operation.name));
                assert_tip_reaches_target(&planned);
                generated += 1;
                // Publishing a plan starts the spindle at this speed.
                assert!(planned.spindle_rpm.is_some_and(|rpm| rpm > 0.0));
                let path = planned.path.unwrap();
                assert!(path.cutting_length() > 0.0);
                assert!(path.spans.iter().any(|span| match span {
                    Span::ConstantAxis { moves, .. } =>
                        moves.iter().any(|motion| motion.kind == MoveKind::Lead
                            && matches!(motion.curve, chipwise_geom::Curve3::Arc { .. })),
                    _ => false,
                }));
                const WALL_FINISH: &str = "wallFinish";
                let readout = &planned.execution.unwrap().readouts[WALL_FINISH];
                assert!(
                    readout["bands"]
                        .as_array()
                        .is_some_and(|bands| !bands.is_empty())
                );
                let leftovers = readout["leftovers"].as_array().unwrap();
                assert!(readout.get("floorLimit").is_none(), "{readout}");
                if sample == "manifold" && !checked_floor_limit {
                    checked_floor_limit = true;
                    // A floor depth below the wall's floor stops at that
                    // floor and says so (#47). Checked on the first
                    // Manifold wall the default job plans.
                    let mut deeper = operation.clone();
                    deeper
                        .overrides
                        .insert(FLOOR_Z.key().into(), json!(floor - 1.5));
                    let planned = plan(&deeper, &stock).unwrap();
                    assert_tip_reaches_target(&planned);
                    let target = wall_target(&planned);
                    assert_eq!(target.requested_floor_z, Some(floor - 1.5));
                    assert_eq!(target.floor_clearance_mm, 0.);
                    assert!(
                        target.bands.iter().any(|band| (band.cut_z
                            - floor
                            - target.floor_clearance_mm)
                            .abs()
                            < 1e-6)
                    );
                    let execution = planned.execution.unwrap();
                    let limit = &execution.readouts[WALL_FINISH]["floorLimit"];
                    let wall_floor = limit["wallFloorZ"].as_f64().unwrap();
                    assert!((wall_floor - floor).abs() < 1e-6, "{limit}");
                    assert_eq!(limit["requestedZ"], json!(floor - 1.5));
                    let notes = execution.readouts[super::LIMIT_NOTES].as_array().unwrap();
                    assert_eq!(notes.len(), 1);
                    assert_eq!(execution.notes, [notes[0].as_str().unwrap()]);
                    eprintln!("{}: {}", operation.name, execution.notes[0]);
                }
                if (sample, operation.name.as_str()) == ("bracket", "Finish shoulder wall Z-11") {
                    // The 12 mm open pocket needs clearance for an entry and exit.
                    assert_eq!(path.tool.0, "em10");
                    let radius = 5.0;
                    assert_eq!(leftovers.len(), 2, "{readout}");
                    for (leftover, y) in leftovers.iter().zip([48.0, 36.0]) {
                        assert!(
                            leftover["name"].as_str().unwrap().contains("corner"),
                            "{leftover}"
                        );
                        assert_eq!(leftover["xyz"], json!([33.0, y, -11.0]));
                        assert_eq!(leftover["radiusMm"], radius);
                        let remaining = leftover["remainingMm"].as_f64().unwrap();
                        assert!((remaining - radius * (2.0_f64.sqrt() - 1.0)).abs() < 1e-8);
                    }
                    let mut legacy = job.clone();
                    legacy
                        .operations
                        .iter_mut()
                        .find(|op| op.id == operation.id)
                        .unwrap()
                        .overrides
                        .insert("tool".into(), json!("em12"));
                    let legacy = crate::Planner::default()
                        .plan_preview_with_registry(&part, legacy, &engine::NextRegistry::default())
                        .unwrap();
                    let legacy_wall = legacy
                        .job
                        .operations
                        .iter()
                        .find(|op| op.id == operation.id)
                        .unwrap();
                    let legacy_path = plan(legacy_wall, &stock).unwrap().path.unwrap();
                    assert_eq!(legacy_path.tool.0, "em12");
                    assert!(legacy_path.spans.iter().any(|span| match span {
                        Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| {
                            motion.kind == MoveKind::Lead
                                && matches!(motion.curve, chipwise_geom::Curve3::Line { .. })
                        }),
                        _ => false,
                    }));
                } else {
                    assert!(leftovers.is_empty(), "{readout}");
                }
                if !checked_blank && sample == "bracket" && operation.name.ends_with("Z-18") {
                    let blank = engine::stock::JobStock::new(stock_bounds, job.finish_tolerance_mm);
                    let error = plan(operation, &blank)
                        .err()
                        .expect("An untouched pocket must refuse wall finishing");
                    let diagnostic = error.diagnostic(setup);
                    assert_eq!(diagnostic["code"], "finish_stock", "{error}");
                    assert_eq!(diagnostic["at"]["frame"], "setup", "{diagnostic}");
                    let detail = diagnostic["detail"].as_str().unwrap();
                    assert!(
                        detail.starts_with("Incoming stock stands ")
                            && detail.contains(" mm")
                            && detail.contains("Rough this first"),
                        "{diagnostic}"
                    );
                    let mut retargeted_job = job.clone();
                    let upper = retargeted_job
                        .operations
                        .iter_mut()
                        .find(|op| {
                            op.setup == operation.setup && op.name == "Finish shoulder wall Z-11"
                        })
                        .unwrap();
                    upper.overrides.insert(
                        "heights".into(),
                        json!({
                            "bottom": {"from": "contour", "offset": 0.25},
                        }),
                    );
                    let upper_id = upper.id.clone();
                    let copies = [false, true].map(|automatic| {
                        let id = retargeted_job.duplicate_operation(&upper_id).unwrap();
                        let copy = retargeted_job
                            .operations
                            .iter_mut()
                            .find(|op| op.id == id)
                            .unwrap();
                        copy.set_targets(crate::OperationTargets {
                            faces: serde_json::from_value(target["target_faces"].clone()).unwrap(),
                            ..Default::default()
                        });
                        if automatic {
                            copy.overrides.remove("heights");
                        }
                        (id, if automatic { -18.0 } else { -17.75 })
                    });
                    let resolved = crate::Planner::default()
                        .plan_preview_with_registry(
                            &part,
                            retargeted_job,
                            &engine::NextRegistry::default(),
                        )
                        .unwrap();
                    for (id, bottom) in copies {
                        let copy = resolved
                            .job
                            .operations
                            .iter()
                            .find(|op| op.id == id)
                            .unwrap();
                        assert!(
                            copy.overrides
                                .get("heights")
                                .is_none_or(|heights| heights["top"].is_null())
                        );
                        assert!(!copy.overrides.contains_key(FLOOR_Z.key()));
                        let copy_target = resolved.plan["setups"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .flat_map(|setup| setup["operations"].as_array().unwrap())
                            .find(|target| target["id"] == id)
                            .unwrap();
                        assert_eq!(copy.readouts["heights"]["bottom"]["z"], json!(bottom));
                        assert_eq!(copy.readouts["heights"]["feed"]["z"], json!(-13.0));
                        let path = plan_target(copy, &stock, copy_target).unwrap();
                        assert_tip_reaches_target(&path);
                        assert!(wall_target(&path).bands.iter().all(|band| {
                            band.floor_clearance_mm == 0. && (band.cut_z - bottom).abs() < 1e-6
                        }));
                    }
                    checked_blank = true;
                }
                let report = json!({"status":"generated","cut_mm":path.cutting_length(),"tool":path.tool.0,"wallFinish":readout});
                eprintln!(
                    "{}",
                    json!({"sample":sample,"setup":operation.setup,"wall":operation.name,"plan_ms":elapsed_ms,"result":report})
                );
                if enforce_budget {
                    assert!(
                        elapsed_ms < WALL_PLAN_BUDGET_MS,
                        "{sample}: {} took {elapsed_ms:.1} ms",
                        operation.name
                    );
                }
            }
        }
        assert_eq!(
            (count, generated),
            (expected_walls, expected_generated),
            "{sample}"
        );
    }
    assert!(checked_blank, "No wall planned on pre-cleared stock");
    assert!(
        checked_floor_limit,
        "No Manifold wall checked a floor below its wall floor"
    );
}

#[test]
fn a_floor_below_the_wall_floor_says_where_finishing_stops() {
    let note = super::floor_limit_note(-24.5, -23.0, 0.05);
    assert_eq!(
        note,
        "2D Contour stops at the wall's floor at Z-23.000 and cuts down to Z-22.950, 0.050 mm above it to leave the floor clearance. The floor depth Z-24.500 is below that floor; finishing deeper would cut into it."
    );
    assert!(super::floor_limit_note(-24.5, -23.0, 0.0).contains("cuts down to Z-23.000."));
}

fn wall_target(planned: &PlannedOperation) -> &WallIntent {
    let Some(crate::intent::Target::Profile(profile)) =
        planned.intent().map(|intent| &intent.target)
    else {
        panic!("expected a resolved contour target");
    };
    profile.walls.as_ref().expect("resolved wall bands")
}

#[test]
fn wall_intent_keeps_open_ends_clear_sides_and_each_floor_through_spring_passes() {
    use chipwise_camcore::pattern::{Pass, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point2, tolerance::ToleranceBudget};
    use chipwise_toolpath::CompensationSide;

    // Two short picks on opposing walls. The depth limit shortens just
    // the first. The second reaches its own floor before that limit.
    let geometry = json!({"target_faces":[8,13,99], "wall_bands":[
        {"faces":[8], "profile":[[2.,1.,0.],[7.,1.,0.]], "closed":false,
         "side":"inside", "top_z":0., "floor_z":-4., "wall_mesh_reserve_mm":0.04},
        {"faces":[13], "profile":[[3.,8.,0.],[6.,8.,0.]], "closed":false,
         "side":"outside", "top_z":0., "floor_z":-2.}
    ]});
    let tool =
        json!({"id":"mill", "type":"end_mill", "diameter":2., "flute_length":5., "stickout":7.});
    let operation = json!({
        "overrides":{"floor_z_mm":-3., "bottom_allowance_mm":0.125,
          "starting_stock_mm":0.25, "radial_allowance_mm":0.05, "roughing_passes":true,
          "cut_direction":"conventional", "spring_passes":1., "stepover_mm":0.1, "stepdown_mm":5.},
        "calculated":{"feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.}
    });
    let mut rim_geometry = geometry.clone();
    rim_geometry["contour_z"] = json!(0.);
    let mut upper_rim = operation.clone();
    upper_rim["overrides"]
        .as_object_mut()
        .unwrap()
        .remove("floor_z_mm");
    let refusal = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &rim_geometry,
        Some(&tool),
        &upper_rim,
        &|_, _| panic!("an upper rim has no wall height at the selected level"),
    )
    .err()
    .unwrap();
    assert!(
        refusal
            .to_string()
            .contains("selected contour is at the wall top")
    );

    let mut relative = operation.clone();
    relative["overrides"]
        .as_object_mut()
        .unwrap()
        .remove("floor_z_mm");
    relative["overrides"]["heights"] = json!({
        "bottom": {"from": "contour", "offset": 0.5},
        "top": {"from": "origin", "offset": -0.75},
    });
    let planned_relative = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &geometry,
        Some(&tool),
        &relative,
        &|_, _| Ok(PlannedOperation::default()),
    )
    .unwrap();
    let relative_bands = &wall_target(&planned_relative).bands;
    assert_eq!(relative_bands.len(), 2);
    assert_eq!(relative_bands[0].top_z, -0.75);
    assert_eq!(relative_bands[1].top_z, -0.75);
    assert_eq!(relative_bands[0].cut_z, -3.375);
    assert_eq!(relative_bands[1].cut_z, -1.375);

    let mut grouped = operation.clone();
    grouped["groupOverrides"] =
        json!([{"selector":{"faces":[13]}, "params":{"leaveFloors":0.375}}]);
    let planned_grouped = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &geometry,
        Some(&tool),
        &grouped,
        &|op, _| {
            let ctx = PatternCtx {
                op: &op.op,
                chart: op.chart,
                region: None,
                stock: None,
                cutter: &Cutter::new(CutterShape::Flat { diameter: 2. }, 5.).unwrap(),
                tolerance: &ToleranceBudget::finishing(),
                depth: op.depth,
                cancellation: &Default::default(),
            };
            let passes = op.pattern.generate(&ctx)?;
            assert_eq!(passes.len(), 6);
            assert!(passes[..3].iter().all(|pass| pass.info().depth == -2.875));
            assert!(passes[3..].iter().all(|pass| pass.info().depth == -1.625));
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    let bands = &wall_target(&planned_grouped).bands;
    assert_eq!(bands[0].floor_clearance_mm, 0.125);
    assert_eq!(bands[1].floor_clearance_mm, 0.375);
    let mut nearby = geometry.clone();
    nearby["wall_bands"][1]["profile"] = json!([[3., 2., 0.], [6., 2., 0.]]);
    let result = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &nearby,
        Some(&tool),
        &grouped,
        &|_, _| panic!("a nearby wall's retained floor must be protected"),
    );
    let Err(NextPlanError::Pipeline { source, .. }) = result else {
        panic!("conflicting nearby clearances must refuse");
    };
    assert_eq!(source.kind, PlanErrorKind::InvalidInput);
    assert!(source.message.contains("nearby wall faces [13]"));

    let cuts = std::cell::RefCell::new(Vec::new());
    let mut worn = operation.clone();
    worn["overrides"]["compensation"] = json!("wear");
    worn["overrides"]["finish_passes"] = json!(1);
    worn["overrides"]["finish_stepover_mm"] = json!(0.1);
    let planned = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &geometry,
        Some(&tool),
        &worn,
        &|op, links| {
            assert!(!links.schedule.allow_reseam);
            assert!(!links.leads.cutting);
            for styles in [&links.leads.inbound, &links.leads.outbound] {
                assert!(matches!(
                    styles.as_slice(),
                    [LeadStyle::Shape(lead)] if lead.line_length > 0. && lead.radius == 0. && lead.vertical_radius == 0.
                ));
            }
            assert!(links.stock.finish_wall);
            assert_eq!(links.stock.finish.unwrap().max_width_mm, 0.1);
            let ctx = PatternCtx {
                op: &op.op,
                chart: op.chart,
                region: None,
                stock: None,
                cutter: &Cutter::new(CutterShape::Flat { diameter: 2. }, 5.).unwrap(),
                tolerance: &ToleranceBudget::finishing(),
                depth: op.depth,
                cancellation: &Default::default(),
            };
            assert!(op.pattern.authorized_removal(&ctx)?.is_empty());
            for pass in op.pattern.generate(&ctx)? {
                let Pass::Chart { info, path, .. } = pass else {
                    panic!("expected a planar wall pass");
                };
                cuts.borrow_mut().push((
                    info.depth,
                    path.segments[0].from(),
                    path.segments.last().unwrap().to(),
                    info.wear,
                ));
            }
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    let target = wall_target(&planned);
    assert_eq!(target.requested_floor_z, Some(-3.));
    assert_eq!(target.floor_clearance_mm, 0.125);
    assert_eq!(target.incoming_radial_stock_mm, 0.25);
    assert_eq!(target.final_offset_mm, 0.05);
    assert_eq!(target.direction, Direction::Conventional);
    assert!(target.spring_pass);
    assert_eq!(target.bands.len(), 2);
    assert_eq!(target.faces, [FaceId(8), FaceId(13)].into());
    let cuts = cuts.into_inner();
    assert_eq!(cuts.len(), 6);
    for (i, (id, side, floor, selected, tip, reserve, from, to, y, sign)) in [
        (8, Side::Inside, -4., -3., -2.875, 0.04, 7., 2., 1., 1.),
        (13, Side::Outside, -2., -2., -1.875, 0., 3., 6., 8., -1.),
    ]
    .into_iter()
    .enumerate()
    {
        let band = &target.bands[i];
        assert_eq!(band.faces, [FaceId(id)]);
        assert_eq!(band.boundary.side, side);
        assert!(!band.boundary.contour.is_closed());
        assert_eq!(band.nominal_floor_z, floor);
        assert_eq!(band.selected_floor_z, selected);
        assert_eq!(band.cut_z, tip);
        assert_eq!(band.mesh_reserve_mm, reserve);
        // A 1 mm radius on the selected side. The 0.25 mm starting stock
        // leaves 0.20 mm to remove before the 0.05 mm finished surface.
        // All three passes keep the picked endpoints.
        for (j, skin) in [0.15, 0.05, 0.05].into_iter().enumerate() {
            let (depth, start, end, wear) = cuts[3 * i + j];
            assert_eq!(depth, band.cut_z);
            assert_eq!(wear, (j > 0).then_some(CompensationSide::Right));
            let center = y + sign * (1. + reserve + skin);
            assert!(start.distance(Point2::new(from, center)) < 1e-8);
            assert!(end.distance(Point2::new(to, center)) < 1e-8);
        }
    }
    let mut empty = operation;
    empty["overrides"]["floor_z_mm"] = json!(-0.125);
    let Err(NextPlanError::Pipeline { source, .. }) = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &geometry,
        Some(&tool),
        &empty,
        &|_, _| panic!("no cut fits the clearance"),
    ) else {
        panic!("clearance consumes the entire band");
    };
    assert_eq!(source.kind, PlanErrorKind::InvalidInput);
}

/// Measure the retained path in the operation chart, independently of the
/// pattern report. Leads and transfers can be above the selected band.
fn assert_tip_reaches_target(planned: &PlannedOperation) {
    let target = wall_target(planned);
    let to_chart = target.frame.frame.inverse();
    let mut deepest = f64::INFINITY;
    for span in &planned.path.as_ref().unwrap().spans {
        if let Span::ConstantAxis { moves, .. } = span {
            for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                for point in [motion.curve.start(), motion.curve.end()] {
                    let z = to_chart.apply_point(PointIn::new(point)).into_inner().z;
                    deepest = deepest.min(z);
                }
            }
        }
    }
    let tip = target
        .bands
        .iter()
        .map(|band| band.cut_z)
        .reduce(f64::min)
        .unwrap();
    assert!(
        (deepest - tip).abs() < 1e-6,
        "deepest cut {deepest}, target {tip}"
    );
}

#[test]
fn wall_intent_retains_a_closed_island_when_only_two_runs_fit() {
    let planned = engine::next_floor::tests::plan_with_stub(
        &Planner,
        &json!({
            "target_faces":[7], "max_tool_diameter":1.,
            "island_pocket":[[0.,0.,0.],[10.,0.,0.],[10.,10.,0.],[0.,10.,0.]],
            "wall_bands":[{
                "faces":[7], "side":"outside", "closed":true, "top_z":0., "floor_z":-2.,
                "profile":[[1.,4.,0.],[9.,4.,0.],[9.,6.,0.],[1.,6.,0.]]
            }]
        }),
        Some(&json!({"id":"mill","type":"end_mill","diameter":2.,"flute_length":5.,"stickout":7.})),
        &json!({"calculated":{
            "feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.,
            "stepdown_mm":2., "stepover_mm":0.25, "starting_stock_mm":0.25
        }}),
        &|_, _| Ok(PlannedOperation::default()),
    )
    .unwrap();
    let target = wall_target(&planned);
    assert_eq!(target.bands.len(), 1);
    let guide = &target.bands[0].boundary.contour;
    assert!(guide.is_closed());
    assert_eq!(guide.length(), 20.);
    let restored: WallIntent = serde_json::from_value(json!(target)).unwrap();
    assert_eq!(&restored, target);

    // Each long edge is usable between x=2.25 and x=7.75. The short
    // edges have just 1 mm of room for a 2 mm cutter.
    let (runs, _) = reachable_bands(
        &restored,
        "island",
        2.,
        0.01,
        0.0,
        restored.incoming_radial_stock_mm,
    )
    .unwrap();
    assert_eq!(runs.len(), 2);
    for run in &runs {
        let contour = &run.boundary.contour;
        assert!(!contour.is_closed());
        assert!((contour.length() - 5.5).abs() < 1e-8);
        let mid = contour.point_at(2.75);
        assert!((mid.x - 5.).abs() < 1e-8);
        assert!(((mid.y - 5.).abs() - 1.).abs() < 1e-8);
    }
    assert_ne!(runs[0].boundary, runs[1].boundary);
}

#[test]
fn retry_keeps_useful_preparation_across_an_unrelated_stock_warning() {
    for overlap in [[1, 2], [2, 1]] {
        let mut steps = [0.4; 3];
        assert!(refine_steps(&mut steps, &[0], 0.4));
        assert!(refine_steps(&mut steps, &[1], 0.4));
        assert_eq!(steps, [0.2, 0.2, 0.4]);
        assert!(!refine_steps(&mut steps, &overlap, 0.4));
        assert_eq!(steps, [0.2, 0.4, 0.4]);
        assert!(!refine_steps(&mut steps, &[], 0.4));
        assert_eq!(steps, [0.2, 0.4, 0.4]);
    }
}
