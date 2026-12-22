use std::collections::BTreeMap;

use chipwise_camcore::{
    axis::{
        Admissible, AdmissibleAxes, AxisCtx, AxisPolicy, AxisRequest, AxisStack, ChartNormal,
        Fixed, MachineAdmissible, PassPoint,
    },
    chart::{Chart, ChartGeometry, ChartPoint, CylinderChart, LiftedPolyline, PlaneChart},
    link::{LinkOptions, StandardLinker},
    pattern::{ContourPath, LineDirection, ParallelLines, Pattern, Tab, TraceCurve},
    pipeline::{
        CollisionResponse, DirectRetractLinker, Fingerprint, FingerprintHasher, MoveFeeds, OpInput,
        PlanEnv, PlanOptions, Projection, SmoothingOptions, op_fingerprint,
        op_fingerprint_with_options, plan_fingerprint,
    },
    select::{
        Avoid, AvoidGeometry, Boundary, BoundaryGeometry, Selection, Target, ToolContainment,
    },
};
use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactError, DistanceSource, MeshSource,
    ObstacleKind,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Aabb3, Bvh, FaceId, FaceInfo, Point2, Point3, Polyline2, Rigid, SurfaceHint, TriMesh,
    Unit3, glam::DQuat, plane2d::Region2, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{MachineModel, Setup, profiles};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{OpId, ToolId};

fn mesh(height: f64, face: FaceId) -> TriMesh {
    TriMesh::new(
        vec![Point3::Z * height, Point3::X, Point3::Y],
        vec![[0, 1, 2]],
        vec![face],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

fn tool(diameter: f64, stickout: f64) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter }, 2.0).unwrap(),
        AssemblyGeometry {
            stickout,
            shank_diameter: diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn stock() -> AnalyticStock {
    AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([Point3::ZERO, Point3::ONE])),
        0.01,
    )
    .unwrap()
}

fn chart(origin: Point3) -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, origin).unwrap())
}

fn pattern(stepover: f64) -> ParallelLines {
    ParallelLines {
        angle: 0.0,
        stepover,
        direction: LineDirection::OneWay,
        extend: 0.0,
    }
}

fn with_case<T>(run: impl FnOnce(OpInput<'_>, PlanEnv<'_>) -> T) -> T {
    let part = mesh(0.0, FaceId(1));
    let bvh = Bvh::new(&part);
    let assembly = tool(0.5, 3.0);
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &part, 0.0, 0.0).unwrap();
    let job = OpInput {
        op: OpId("operation".into()),
        tool: ToolId("cutter".into()),
        chart: &chart(Point3::ZERO),
        pattern: &pattern(0.25),
        policy: &Fixed(Unit3::Z),
        region: None,
        projection: Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        clearance_margin: 2.0,
        parameters: BTreeMap::default(),
        feeds: MoveFeeds {
            cut: 100.0,
            lead: 80.0,
            plunge: 60.0,
            ramp: 80.0,
            link: 100.0,
            retract: 120.0,
            rapid: None,
        },
    };
    let env = PlanEnv {
        part: &part,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &Admissible::Single(Unit3::Z),
        tolerance: ToleranceBudget::finishing(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    run(job, env)
}

fn key(job: &OpInput<'_>, env: &PlanEnv<'_>) -> Fingerprint {
    op_fingerprint(job, env, None).unwrap()
}

#[test]
fn fingerprint_is_stable_for_fresh_geometry_across_worker_counts_and_round_trips_as_hex() {
    let one = with_case(|job, env| key(&job, &env));
    for count in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(count)
            .build()
            .unwrap();
        assert_eq!(one, pool.install(|| with_case(|job, env| key(&job, &env))));
    }
    let json = serde_json::to_value(one).unwrap();
    let hex = json.as_str().unwrap();
    assert_eq!(hex.len(), 64);
    assert!(
        hex.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_eq!(one, serde_json::from_value::<Fingerprint>(json).unwrap());
    assert!(serde_json::from_str::<Fingerprint>("\"not-a-digest\"").is_err());
}

fn value_key(value: &impl serde::Serialize) -> Fingerprint {
    let mut h = FingerprintHasher::default();
    h.write_value(value);
    h.finish().unwrap()
}

#[test]
fn map_order_is_canonical_and_keys_keep_their_values() {
    use serde::ser::SerializeMap;

    struct Map([(&'static str, u64); 2]);
    impl serde::Serialize for Map {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(self.0.len()))?;
            for (key, value) in self.0 {
                map.serialize_entry(key, &value)?;
            }
            map.end()
        }
    }

    let left = Map([("b", 2), ("a", 1)]);
    let reordered = Map([("a", 1), ("b", 2)]);
    let reassigned = Map([("a", 2), ("b", 1)]);
    assert_eq!(value_key(&left), value_key(&reordered));
    assert_ne!(value_key(&left), value_key(&reassigned));
}

#[test]
fn serialized_floats_keep_the_last_bit_at_both_widths_and_normalize_signed_zero() {
    #[derive(serde::Serialize)]
    struct Parameters {
        double: f64,
        single: f32,
    }

    let key = |double, single| value_key(&Parameters { double, single });
    assert_eq!(key(-0.0, 0.0), key(0.0, -0.0));
    assert_eq!(key(-0.0, -0.0), key(0.0, 0.0));
    assert_ne!(key(1.0, 1.0), key(1.0f64.next_up(), 1.0));
    assert_ne!(key(1.0, 1.0), key(1.0, 1.0f32.next_up()));
}

#[test]
fn serde_nan_is_uncacheable_and_direct_floats_keep_payload_bits() {
    let value = f64::NAN;
    let next = f64::from_bits(value.to_bits() + 1);
    let mut h = FingerprintHasher::default();
    h.write_value(&value);
    assert!(h.finish().is_none());
    let write = |value| {
        let mut h = FingerprintHasher::default();
        h.write_f64(value);
        h.finish().unwrap()
    };
    assert_ne!(write(value), write(next));
}

#[test]
fn chart_geometry_and_domain_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        let domain = Aabb2::from_points([Point2::ZERO, Point2::ONE]);
        for chart in [
            chart(Point3::Z),
            chart(Point3::ZERO).with_domain(domain).unwrap(),
        ] {
            assert_ne!(
                base,
                key(
                    &OpInput {
                        chart: &chart,
                        ..job.clone()
                    },
                    &env
                )
            );
        }
        let cylinders = [
            CylinderChart::with_seam(Point3::ZERO, Unit3::Z, 2.0, Unit3::X).unwrap(),
            CylinderChart::with_seam(Point3::ZERO, Unit3::Z, 2.1, Unit3::X).unwrap(),
            CylinderChart::with_seam(Point3::ZERO, Unit3::Z, 2.0, Unit3::Y).unwrap(),
        ];
        let keys = cylinders.each_ref().map(|chart| {
            key(
                &OpInput {
                    chart,
                    ..job.clone()
                },
                &env,
            )
        });
        assert!(keys.iter().all(|value| *value != base));
        assert_eq!(
            keys.into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            keys.len()
        );
    });
}

#[test]
fn region_geometry_changes_the_key() {
    with_case(|job, env| {
        let a = Region2::circle(Point2::ZERO, 1.0).unwrap();
        let b = Region2::circle(Point2::ZERO, 2.0).unwrap();
        let a = key(
            &OpInput {
                region: Some(&a),
                ..job.clone()
            },
            &env,
        );
        let b = key(
            &OpInput {
                region: Some(&b),
                ..job.clone()
            },
            &env,
        );
        assert_ne!(a, b);
        assert_ne!(a, key(&job, &env));
    });
}

#[test]
fn selection_targets_containment_avoids_and_limits_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        let contour = Region2::circle(Point2::ZERO, 1.0).unwrap().components()[0]
            .outer
            .clone();
        assert_eq!(
            base,
            key(&job.with_selection(&Selection::default()).as_input(), &env)
        );
        for selection in [
            Selection {
                target: Target::Faces(vec![FaceId(1)]),
                ..Default::default()
            },
            Selection {
                containment: vec![Boundary {
                    geometry: BoundaryGeometry::Chart(contour),
                    tool: ToolContainment::Inside,
                    offset: 0.0,
                }],
                ..Default::default()
            },
            Selection {
                avoid: vec![Avoid {
                    name: "hold out".into(),
                    geometry: AvoidGeometry::Volume(mesh(0.0, FaceId(2))),
                    clearance: 0.2,
                }],
                ..Default::default()
            },
            Selection {
                slope: Some((0.0, 0.5)),
                ..Default::default()
            },
            Selection {
                height: Some((0.0, 1.0)),
                ..Default::default()
            },
        ] {
            let selected = job.with_selection(&selection);
            let input = selected.as_input();
            assert_ne!(base, key(&input, &env));
            let replacement = pattern(0.375);
            let swapped = input.with_pattern(&replacement);
            let expected = OpInput {
                pattern: &replacement,
                ..job.clone()
            };
            assert_eq!(
                key(&swapped.as_input(), &env),
                key(&expected.with_selection(&selection).as_input(), &env)
            );
        }
    });
}

#[test]
fn changing_frames_preserves_physical_picks_and_refuses_stale_chart_bounds() {
    with_case(|job, env| {
        let region = Region2::circle(Point2::ZERO, 1.0).unwrap();
        let selection = Selection {
            target: Target::Faces(vec![FaceId(1)]),
            avoid: vec![Avoid {
                name: "clamp".into(),
                geometry: AvoidGeometry::Volume(mesh(0.0, FaceId(2))),
                clearance: 0.2,
            }],
            ..Default::default()
        };
        let selected = job.with_selection(&selection);
        let input = selected.as_input();
        let changed = input
            .with_frame(job.chart, job.policy, Some(&region))
            .unwrap();
        assert_eq!(changed.selection(), &selection);
        assert!(changed.with_frame(job.chart, job.policy, None).is_err());
        assert_ne!(key(&changed, &env), key(&job, &env));

        let bounded = Selection {
            containment: vec![Boundary {
                geometry: BoundaryGeometry::Chart(region.components()[0].outer.clone()),
                tool: ToolContainment::Inside,
                offset: 0.0,
            }],
            ..selection
        };
        let selected = job.with_selection(&bounded);
        let input = selected.as_input();
        let err = input
            .with_frame(job.chart, job.policy, Some(&region))
            .err()
            .unwrap();
        assert!(matches!(
            err.stage,
            chipwise_camcore::pipeline::Stage::Chart
        ));
        assert_eq!(err.op, job.op);
    });
}

#[test]
fn pattern_identity_parameters_and_tabs_change_the_key() {
    with_case(|job, env| {
        let path = Polyline2::new(vec![Point2::ZERO, Point2::X]).unwrap();
        let trace = TraceCurve::new(path.clone(), 0.0);
        let wrap = TraceCurve::shortest_wrap(path, 0.0);
        let contour = Region2::circle(Point2::ZERO, 1.0).unwrap().components()[0]
            .outer
            .clone();
        let plain = ContourPath {
            contour,
            depth: 0.0,
            tabs: Vec::new(),
        };
        let tabbed = ContourPath {
            tabs: vec![Tab {
                at: 0.5,
                length: 0.1,
                height: 0.2,
                ramp: 0.1,
            }],
            ..plain.clone()
        };
        let stepover = pattern(0.3);
        let base = key(&job, &env);
        let keys = [&stepover as &dyn Pattern, &trace, &wrap, &plain, &tabbed].map(|pattern| {
            key(
                &OpInput {
                    pattern,
                    ..job.clone()
                },
                &env,
            )
        });
        assert!(keys.iter().all(|&value| value != base));
        assert_eq!(
            keys.into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            keys.len()
        );
    });
}

#[test]
fn policy_identity_direction_and_stack_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        let other = key(
            &OpInput {
                policy: &Fixed(Unit3::X),
                ..job.clone()
            },
            &env,
        );
        let normal = key(
            &OpInput {
                policy: &ChartNormal,
                ..job.clone()
            },
            &env,
        );
        let stack = AxisStack::new(job.policy)
            .max_tilt_from(Unit3::Z, 0.3)
            .unwrap();
        let stacked = key(
            &OpInput {
                policy: &stack,
                ..job.clone()
            },
            &env,
        );
        assert_eq!(
            [base, other, normal, stacked]
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            4
        );
    });
}

#[test]
fn collision_response_parameters_and_priority_change_the_key() {
    with_case(|job, env| {
        let a = [
            CollisionResponse::Lift { max: 0.1 },
            CollisionResponse::Trim,
        ];
        let b = [
            CollisionResponse::Lift { max: 0.2 },
            CollisionResponse::Trim,
        ];
        let c = [a[1], a[0]];
        let compute = |responses| {
            key(
                &OpInput {
                    collision_response: CollisionResponse::Sequence(responses),
                    ..job.clone()
                },
                &env,
            )
        };
        assert_ne!(compute(&a), compute(&b));
        assert_ne!(compute(&a), compute(&c));
        assert_ne!(compute(&a), key(&job, &env));
    });
}

#[test]
fn allowance_depth_clearance_margin_and_strategy_parameters_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        for changed in [
            OpInput {
                allowance: 0.1,
                ..job.clone()
            },
            OpInput {
                depth: 0.1,
                ..job.clone()
            },
            OpInput {
                clearance_margin: 1.0,
                ..job.clone()
            },
            OpInput {
                parameters: BTreeMap::from([("step".into(), 0.25)]),
                ..job.clone()
            },
        ] {
            assert_ne!(base, key(&changed, &env));
        }
    });
}

#[test]
fn operation_tool_ids_and_feeds_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        for changed in [
            OpInput {
                op: OpId("another".into()),
                ..job.clone()
            },
            OpInput {
                tool: ToolId("another".into()),
                ..job.clone()
            },
            OpInput {
                feeds: MoveFeeds {
                    rapid: Some(500.0),
                    ..job.feeds
                },
                ..job.clone()
            },
            OpInput {
                feeds: MoveFeeds {
                    cut: 120.0,
                    ..job.feeds
                },
                ..job.clone()
            },
        ] {
            assert_ne!(base, key(&changed, &env));
        }
    });
}

#[test]
fn projection_fit_smoothing_and_link_options_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        assert_ne!(
            base,
            key(
                &OpInput {
                    projection: Projection::ChartNormal,
                    ..job.clone()
                },
                &env
            )
        );
        assert_ne!(
            base,
            key(
                &OpInput {
                    fit_located_arcs: true,
                    ..job.clone()
                },
                &env
            )
        );
        let smoothed = PlanOptions {
            smoothing: Some(SmoothingOptions {
                max_turn_per_mm: 0.3,
            }),
            ..PlanOptions::default()
        };
        assert_ne!(
            base,
            op_fingerprint_with_options(&job, &env, None, &smoothed).unwrap()
        );
        let cutter_normals = PlanOptions {
            contact_normal_crease_rad: None,
            ..PlanOptions::default()
        };
        assert_ne!(
            base,
            op_fingerprint_with_options(&job, &env, None, &cutter_normals).unwrap()
        );
        assert_ne!(
            base,
            op_fingerprint_with_options(&job, &env, None, &PlanOptions::for_setup()).unwrap()
        );
        let options = PlanOptions::default();
        let default_linker = StandardLinker::new(LinkOptions::default(), None);
        let changed_linker = StandardLinker::new(
            LinkOptions {
                clearance: chipwise_camcore::link::ClearanceOptions {
                    safe_distance: 20.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
        );
        let compute = |linker| plan_fingerprint(&job, &env, None, &options, linker, None).unwrap();
        let direct = compute(&DirectRetractLinker);
        let standard = compute(&default_linker);
        assert_ne!(direct, base);
        assert_ne!(direct, standard);
        assert_ne!(standard, compute(&changed_linker));
        let low = mesh(3., FaceId(0));
        let high = mesh(6., FaceId(0));
        let below = default_linker.clone().with_retract_support([&low]);
        let above = default_linker.clone().with_retract_support([&high]);
        assert_ne!(standard, compute(&below));
        assert_ne!(compute(&below), compute(&above));
        assert_ne!(
            compute(&below.with_local_stock()),
            compute(&above.with_local_stock())
        );
    });
}

#[test]
fn cutter_and_assembly_geometry_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        for assembly in [tool(0.6, 3.0), tool(0.5, 4.0)] {
            assert_ne!(
                base,
                key(
                    &job,
                    &PlanEnv {
                        assembly: &assembly,
                        cancellation: env.cancellation.clone(),
                        ..env
                    }
                )
            );
        }
    });
}

#[test]
fn admissible_geometry_machine_and_tolerance_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        let model = profiles::named("xyz").unwrap();
        let setup = Setup::default();
        let changed_setup = Setup {
            start_joints: Some([1.0; 6]),
            ..Setup::default()
        };
        let machine = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let mounted = MachineAdmissible {
            setup: &changed_setup,
            ..machine
        };
        let compute = |admissible| {
            key(
                &job,
                &PlanEnv {
                    admissible,
                    cancellation: env.cancellation.clone(),
                    ..env
                },
            )
        };
        assert_ne!(base, compute(&Admissible::Single(Unit3::X)));
        assert_ne!(base, compute(&machine));
        assert_ne!(compute(&machine), compute(&mounted));
        assert_ne!(
            base,
            key(
                &job,
                &PlanEnv {
                    tolerance: ToleranceBudget::roughing(),
                    ..env
                }
            )
        );
    });
}

#[test]
fn machine_rotary_rate_and_acceleration_change_the_key() {
    with_case(|job, env| {
        let original = profiles::named("xyza-table").unwrap();
        let setup = Setup::default();
        let compute = |model: &MachineModel| {
            let admissible = MachineAdmissible {
                model,
                setup: &setup,
            };
            key(
                &job,
                &PlanEnv {
                    admissible: &admissible,
                    cancellation: env.cancellation.clone(),
                    ..env
                },
            )
        };
        for acc in [false, true] {
            let mut source = original.machine().clone();
            let axis = source
                .rotaries
                .first_mut()
                .or(source.rotary.as_mut())
                .unwrap();
            if acc {
                axis.max_acceleration = Some(axis.max_acceleration.unwrap_or(100.0) * 0.5);
            } else {
                axis.max_velocity = Some(axis.max_velocity.unwrap_or(40.0) * 0.5);
            }
            let changed = MachineModel::from_machine(&source).unwrap();
            assert_ne!(compute(&original), compute(&changed));
        }
    });
}
#[test]
fn part_mesh_geometry_and_face_attribution_change_the_key() {
    with_case(|job, env| {
        let base = key(&job, &env);
        for part in [mesh(0.1, FaceId(1)), mesh(0.0, FaceId(2))] {
            let part_bvh = Bvh::new(&part);
            assert_ne!(
                base,
                key(
                    &job,
                    &PlanEnv {
                        part: &part,
                        part_bvh: &part_bvh,
                        cancellation: env.cancellation.clone(),
                        ..env
                    }
                )
            );
        }
    });
}

#[test]
fn clearance_obstacle_geometry_metadata_and_insertion_order_change_the_key() {
    with_case(|job, env| {
        let a = mesh(5.0, FaceId(8));
        let b = mesh(6.0, FaceId(8));
        let compute = |mesh, name, kind, clearance, allowance, reversed| {
            let mut scene = ClearanceScene::new();
            let mut add = |mesh, name, kind, clearance, allowance| {
                scene
                    .add_source(name, kind, MeshSource::new(mesh), clearance, allowance)
                    .unwrap();
            };
            if reversed {
                add(&b, "other", ObstacleKind::Fixture, 0.1, 0.0);
            }
            add(mesh, name, kind, clearance, allowance);
            if !reversed {
                add(&b, "other", ObstacleKind::Fixture, 0.1, 0.0);
            }
            key(
                &job,
                &PlanEnv {
                    scene: &scene,
                    cancellation: env.cancellation.clone(),
                    ..env
                },
            )
        };
        let base = compute(&a, "face", ObstacleKind::Part, 0.0, 0.0, false);
        for changed in [
            compute(&b, "face", ObstacleKind::Part, 0.0, 0.0, false),
            compute(&a, "renamed", ObstacleKind::Part, 0.0, 0.0, false),
            compute(&a, "face", ObstacleKind::Machine, 0.0, 0.0, false),
            compute(&a, "face", ObstacleKind::Part, 0.1, 0.0, false),
            compute(&a, "face", ObstacleKind::Part, 0.0, 0.1, false),
            compute(&a, "face", ObstacleKind::Part, 0.0, 0.0, true),
        ] {
            assert_ne!(base, changed);
        }
    });
}

#[test]
fn stock_identity_changes_the_key_and_unknown_stock_makes_it_uncacheable() {
    with_case(|job, env| {
        let stock = stock();
        let missing = op_fingerprint(&job, &env, Some(Fingerprint::from_bytes([1; 32])));
        assert!(missing.is_none());
        let env = PlanEnv {
            stock: Some(&stock),
            ..env
        };
        let a = Some(Fingerprint::from_bytes([1; 32]));
        let b = Some(Fingerprint::from_bytes([2; 32]));
        assert!(op_fingerprint(&job, &env, None).is_none());
        let first = op_fingerprint(&job, &env, a).unwrap();
        assert_ne!(first, op_fingerprint(&job, &env, b).unwrap());
        let linker = StandardLinker::new(LinkOptions::default(), Some(&stock));
        let options = PlanOptions::default();
        let plan_key =
            |linker_stock| plan_fingerprint(&job, &env, a, &options, &linker, linker_stock);
        assert!(plan_key(None).is_none());
        assert_ne!(plan_key(a).unwrap(), plan_key(b).unwrap());
    });
}

#[test]
fn third_party_planning_components_default_to_uncacheable() {
    struct CustomPattern;
    impl Pattern for CustomPattern {
        fn generate(
            &self,
            _: &chipwise_camcore::pattern::PatternCtx<'_>,
        ) -> Result<Vec<chipwise_camcore::pattern::Pass>, chipwise_camcore::pipeline::PlanError>
        {
            Ok(Vec::new())
        }
    }
    struct CustomPolicy;
    impl AxisPolicy for CustomPolicy {
        fn axis(&self, point: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
            Fixed(Unit3::Z).axis(point, ctx)
        }
    }
    struct CustomAdmissible;
    impl AdmissibleAxes for CustomAdmissible {
        fn project(&self, desired: Unit3) -> chipwise_camcore::axis::Projection {
            Admissible::Single(Unit3::Z).project(desired)
        }
    }
    struct CustomChart(PlaneChart);
    impl ChartGeometry for CustomChart {
        fn to_chart(&self, point: Point3) -> Result<Point2, chipwise_geom::GeomError> {
            self.0.to_chart(point)
        }

        fn lift(&self, point: Point2, depth: f64) -> Result<ChartPoint, chipwise_geom::GeomError> {
            self.0.lift(point, depth)
        }
    }
    impl Chart for CustomChart {
        fn lift_polyline(
            &self,
            path: &Polyline2,
            depth: f64,
            tolerance: f64,
        ) -> Result<LiftedPolyline, chipwise_geom::GeomError> {
            self.0.lift_polyline(path, depth, tolerance)
        }
    }
    with_case(|job, env| {
        assert!(op_fingerprint(&job, &env, None).is_some());
        let custom_chart = CustomChart(chart(Point3::ZERO));
        for (name, custom) in [
            (
                "Pattern",
                OpInput {
                    pattern: &CustomPattern,
                    ..job.clone()
                },
            ),
            (
                "AxisPolicy",
                OpInput {
                    policy: &CustomPolicy,
                    ..job.clone()
                },
            ),
            (
                "Chart",
                OpInput {
                    chart: &custom_chart,
                    ..job.clone()
                },
            ),
        ] {
            assert!(op_fingerprint(&custom, &env, None).is_none(), "{name}");
        }
        let custom = PlanEnv {
            admissible: &CustomAdmissible,
            cancellation: env.cancellation.clone(),
            ..env
        };
        assert!(
            op_fingerprint(&job, &custom, None).is_none(),
            "AdmissibleAxes"
        );
    });
}

#[test]
fn third_party_distance_source_defaults_to_uncacheable() {
    struct EmptySource;
    impl DistanceSource for EmptySource {
        fn bounds(&self) -> Option<Aabb3> {
            None
        }

        fn nearest_boundary(&self, _: Point3) -> Option<BoundaryPoint> {
            None
        }

        fn boundary_candidates(
            &self,
            _: &Aabb3,
            _: &mut dyn FnMut(BoundaryTriangle),
        ) -> Result<(), ContactError> {
            Ok(())
        }

        fn contains(&self, _: Point3) -> bool {
            false
        }
    }

    with_case(|job, env| {
        assert!(op_fingerprint(&job, &env, None).is_some());
        assert!(EmptySource.fingerprint_mesh().is_none());
        let mut scene = ClearanceScene::new();
        scene
            .add_source("empty", ObstacleKind::Fixture, EmptySource, 0.0, 0.0)
            .unwrap();
        let custom = PlanEnv {
            scene: &scene,
            cancellation: env.cancellation.clone(),
            ..env
        };
        assert!(op_fingerprint(&job, &custom, None).is_none());
    });
}

#[test]
fn non_mesh_stock_obstacle_is_uncacheable() {
    with_case(|job, env| {
        let stock = stock();
        let mut scene = ClearanceScene::new();
        scene
            .add_source(
                "stock",
                ObstacleKind::Stock,
                stock.distance_source().unwrap(),
                0.0,
                0.0,
            )
            .unwrap();
        let env = PlanEnv {
            scene: &scene,
            ..env
        };
        assert!(op_fingerprint(&job, &env, None).is_none());
    });
}

#[test]
fn replacement_pattern_receives_removal_request() {
    use chipwise_camcore::{
        pattern::{Pass, PatternCtx},
        pipeline::{PlanError, authorized_removal},
    };
    use chipwise_geom::removal::RemovalVolumes;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Replacement(AtomicBool);
    impl Pattern for Replacement {
        fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            unreachable!()
        }

        fn authorized_removal(&self, _: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
            self.0.store(true, Ordering::Relaxed);
            Ok(RemovalVolumes::default())
        }
    }

    with_case(|job, env| {
        let replacement = Replacement(AtomicBool::new(false));
        let swapped = job.with_pattern(&replacement);
        authorized_removal(&swapped.as_input(), &env).unwrap();
        assert!(replacement.0.load(Ordering::Relaxed));
    });
}

#[test]
fn link_policy_wire_contract() {
    use chipwise_camcore::pipeline::FingerprintHasher;
    // Recorded before grouping the policies. These encode the ordered settings,
    // including defaulted values and fields omitted when inactive.
    let expected = [
        "69e5d29f4c4ca02bfc7d457a2acb16fae5f6c678ad341d4ff8fba554821fcaab",
        "05eea72a993a6f00a09847509210db804c28879ef073f06b13aee8b36effa6c4",
    ];
    for (input, digest) in [
        serde_json::json!({}),
        serde_json::json!({
            "stock_linking":"incoming", "finish_wall_stock":true, "local_stock_clearance":true,
            "finish_stock":{"max_depth_mm":2.5,"skin_mm":0.05,"max_width_mm":0.2},
            "entry":["plunge"], "ordering":"by_region", "allow_reverse":true,
            "lead_side":"right","lead_in":[{"tangent_arc":{"radius":0.8,"vertical":false}}],
            "lead_out":[], "prefer_local_link":true, "cutting_leads":true, "between":"stay_low",
            "min_lift_height":0.2,"lift_profile":"arc","max_stay_down_distance":5.0,
            "stock_margin":0.7,"safe_distance":6.0,"retract_distance":4.5,"rapid_air_links":true,
            "air_feed_mm_min":1500.0, "exact_link_corners":true,"skip_unlinkable":true
        }),
    ]
    .into_iter()
    .zip(expected)
    {
        let policy: LinkOptions = serde_json::from_value(input.clone()).unwrap();
        let wire = serde_json::to_value(&policy).unwrap();
        for (name, value) in input.as_object().unwrap() {
            assert_eq!(&wire[name], value, "{name}");
        }
        assert_eq!(serde_json::from_value::<LinkOptions>(wire).unwrap(), policy);
        assert_eq!(
            FingerprintHasher::exact_value(&policy).unwrap().to_string(),
            digest
        );
    }
    assert!(serde_json::from_str::<LinkOptions>(r#"{"safe_distnce":1.0}"#).is_err());
}

/// Deliberately exhaustive. A new setting must be classified as persisted
/// policy or execution state, and changing a policy must reach the cache key.
#[test]
fn link_policy_round_trips_all_groups_but_excludes_runtime_state() {
    use chipwise_camcore::{
        link::*,
        pipeline::{FingerprintHasher, MoveFeeds},
    };
    use chipwise_geom::{Point3, Unit3};
    let mut policy = LinkOptions {
        stock: StockOptions {
            linking: StockLinking::Incoming,
            finish: Some(FinishStockLimits {
                max_depth_mm: 2.,
                skin_mm: 0.125,
                max_width_mm: 0.5,
            }),
            finish_wall: true,
            local_clearance: true,
            margin: 0.75,
            allow_rapids_inside_stock_bound: true,
        },
        schedule: ScheduleOptions {
            ordering: OrderingMode::InsideOut,
            preferred_start: Some(Point3::X),
            preferred_end: Some(Point3::Y),
            allow_reverse: true,
            allow_reseam: true,
            winding_balance: Some(WindingBalance { axis: Unit3::Z }),
            allow_partial_coverage: true,
            skip_unlinkable: true,
        },
        entry: EntryOptions {
            styles: vec![EntryStyle::Plunge],
            local_ramp_starts: true,
            disable_fixture_ramps: true,
        },
        leads: LeadOptions {
            inbound: vec![LeadStyle::TangentArc {
                radius: 0.75,
                vertical: false,
            }],
            outbound: vec![LeadStyle::Ramp {
                length: 1.,
                angle: 0.25,
            }],
            side: LeadSide::Left,
            require_lateral: true,
            cutting: true,
            at_run_ends: true,
        },
        transfers: TransferOptions {
            prefer_local_link: true,
            max_stay_down_distance: Some(3.),
            between: Between::StayLow,
            min_lift_height: 0.5,
            lift_back_angle: Some(0.1),
            min_lift_stock_gap: 0.25,
            spline_stay_down: true,
            lift_profile: LiftProfile::Arc,
            exterior_row_links: true,
            direct_link_max_length: 1.25,
            drop_beside_stock_rim: 0.75,
            drop_approach_angle: Some(0.05),
            cutting_step_max_length: 2.5,
            row_turn_extension: Some(1.5),
            full_retract_between_pieces: true,
            rapid_air_links: true,
            air_feed_mm_min: Some(2500.),
            exact_link_corners: true,
            chip_clearance: true,
            join_contact_transitions: true,
        },
        clearance: ClearanceOptions {
            surface: ClearanceChoice::Auto,
            minimum_transfer_plane_point: Some(Point3::Z),
            retract_floor_point: Some(2. * Point3::Z),
            cycle_transfer_floor_point: Some(3. * Point3::Z),
            safe_distance: 3.5,
            retract_distance: 4.25,
            reposition_axis_change: 0.25,
        },
        runtime: LinkRuntime {
            route_rank: 0,
            route_receipt: None,
            entry_probe: Some(EntryProbe::default()),
            lead_log: Some(LeadLog::default()),
            timing_log: Some(TimingLog::new(MoveFeeds {
                cut: 100.,
                lead: 90.,
                plunge: 50.,
                ramp: 80.,
                link: 300.,
                retract: 200.,
                rapid: None,
            })),
        },
    };
    let key = |p: &LinkOptions| FingerprintHasher::exact_value(p).unwrap();
    let observed = key(&policy);
    let wire = serde_json::to_value(&policy).unwrap();
    policy.runtime = LinkRuntime::default();
    assert_eq!(key(&policy), observed);
    assert_eq!(
        serde_json::from_value::<LinkOptions>(wire.clone()).unwrap(),
        policy
    );
    for name in wire.as_object().unwrap().keys() {
        let mut changed = wire.clone();
        changed.as_object_mut().unwrap().remove(name);
        let without = serde_json::from_value::<LinkOptions>(changed).unwrap();
        if without == policy {
            assert_eq!(name, "clearance");
            let mut explicit = policy.clone();
            explicit.clearance = ClearanceOptions {
                surface: ClearanceChoice::Explicit(chipwise_toolpath::Clearance::Plane {
                    point: Point3::ZERO,
                    normal: Unit3::Z,
                }),
                ..Default::default()
            };
            assert_ne!(
                key(&explicit),
                key(&LinkOptions {
                    clearance: ClearanceOptions::default(),
                    ..explicit.clone()
                })
            );
        } else {
            assert_ne!(key(&without), observed, "{name}");
        }
    }
    assert!(serde_json::from_str::<LinkOptions>(r#"{"entry":[],"entry":[]}"#).is_err());
    assert!(serde_json::from_str::<LinkOptions>(r#"{"entry_probe":true}"#).is_err());
}

#[test]
fn guide_footprint_is_part_of_the_pattern_contract() {
    use chipwise_camcore::pattern::{GuideFootprint, Pass, PatternCtx};
    use chipwise_camcore::pipeline::PlanError;

    // Same parameters and pattern identity. Only the guide domain
    // differs, so it cannot reuse the other pattern's projected rows.
    struct Guides(ParallelLines, GuideFootprint);
    impl Pattern for Guides {
        fn guide_footprint(&self) -> GuideFootprint {
            self.1
        }

        fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            self.0.generate(ctx)
        }
        fn fingerprint(&self, h: &mut FingerprintHasher) {
            self.0.fingerprint(h)
        }
    }
    with_case(|job, env| {
        let hybrid = Guides(pattern(0.25), GuideFootprint::Mixed);
        let direct = Guides(pattern(0.25), GuideFootprint::Tip);
        let mixed = key(&job.with_pattern(&hybrid).as_input(), &env);
        let tip = key(&job.with_pattern(&direct).as_input(), &env);
        assert_ne!(key(&job, &env), mixed);
        assert_ne!(key(&job, &env), tip);
        assert_ne!(mixed, tip);
    });
}

#[test]
fn drive_surface_follows_selection_and_pattern_replacements_and_keys_resolution() {
    with_case(|job, env| {
        let shape = |height, face| {
            let patch = mesh(height, face);
            let drive = Bvh::new(&patch);
            let selection = Selection::default();
            let selected = job.with_selection(&selection).with_drive_surface(&drive);
            let input = selected.as_input();
            let direct = key(&input, &env);
            assert_eq!(
                key(&input.with_pattern(job.pattern).as_input(), &env),
                direct
            );
            assert_eq!(
                key(&input.with_selection(&selection).as_input(), &env),
                direct
            );
            direct
        };
        let base = shape(0., FaceId(0));
        assert_ne!(base, key(&job, &env));
        assert_ne!(base, shape(0.1, FaceId(0)));
        assert_ne!(base, shape(0., FaceId(1)));
    });
}
