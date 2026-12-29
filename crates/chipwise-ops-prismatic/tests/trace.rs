#[path = "fixtures/trace.rs"]
mod fixture;

use std::{collections::BTreeMap, f64::consts::TAU, time::Instant};

use chipwise_camcheck::{
    Case, Error, L4Options, NamedTransform, Operation, RunOptions, Tier,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
    posted::post_case,
    run_case_with_l4,
};
use chipwise_camcore::{
    axis::{AxisPolicy, Fixed, MachineAdmissible, SolverAxes},
    chart::{Chart, PlaneChart},
    link::StandardLinker,
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind},
};
use chipwise_contact::ClearanceScene;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Bvh, Curve3, Part, Point2, Point3, PointIn, Rigid, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::trace::{Trace, link_options};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath};

use fixture::{
    BAR_END, BAR_FINAL_LEVEL, BAR_LEAD, BAR_RADIUS, BAR_START, CUT_FEED, DATUM, FINAL_LEVEL,
    LINE_END, STOCK_TOP, Shape,
};

const OP: &str = "trace";
const DEPTH_EPS: f64 = 1e-8;
const ARC_LENGTH_EPS: f64 = 0.01;
const BAR_LENGTH_EPS: f64 = 0.05;

fn plan_case(
    case: &Case,
    trace: &Trace,
    chart: &dyn Chart,
    machine: &str,
    setup: &Setup,
) -> Result<Toolpath, PlanError> {
    let axis;
    let policy: &dyn AxisPolicy = if chart.period().is_some() {
        &SolverAxes
    } else {
        axis = Fixed(chart.lift(Point2::ZERO, 0.0).unwrap().normal);
        &axis
    };
    let operation = OpInput {
        op: OpId(OP.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern: trace,
        policy,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: trace.final_level,
        feeds: MoveFeeds {
            cut: CUT_FEED,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 160.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    };
    let assembly = case.tools[0].assembly().unwrap();
    let machine = profiles::named(machine).unwrap();
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Cylinder { start, end, radius } = case.stock else {
        panic!("Trace coupons use cylindrical stock");
    };
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
        tolerance.total(),
    )
    .unwrap();
    let mut scene = ClearanceScene::new();
    scene.add_part("target", &case.part, 0.0, 0.0).unwrap();
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &Bvh::new(&case.part),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup,
        },
        tolerance,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    pipeline::plan(
        &operation,
        &mut env,
        &StandardLinker::new(link_options(), Some(&stock)),
    )
    .map(|linked| linked.path)
}

fn plan_deterministic(
    case: &Case,
    trace: &Trace,
    chart: &dyn Chart,
    l4: L4Options<'_>,
    setup: &Setup,
    target: &str,
) -> (Operation, f64) {
    let run = |threads| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let start = Instant::now();
        let path = pool
            .install(|| plan_case(case, trace, chart, l4.machine, setup))
            .unwrap_or_else(|error| panic!("{}: {error}", case.id));
        let plan_time = start.elapsed().as_secs_f64();
        let operation = Operation {
            path,
            allowance_mm: 0.0,
            target_faces: vec![target.into()],
        };
        let mut replay_case = case.clone();
        replay_case.operations = vec![operation.clone()];
        let posted = post_case(&replay_case, l4).unwrap();
        (operation, plan_time, posted.program.text)
    };
    let (operation, plan_time, posted) = run(1);
    let (repeat, _, repeated_nc) = run(4);
    assert_eq!(
        serde_json::to_vec(&operation.path).unwrap(),
        serde_json::to_vec(&repeat.path).unwrap()
    );
    assert_eq!(posted.as_bytes(), repeated_nc.as_bytes());
    eprintln!(
        "{} plan: {:.3} ms, post: {} bytes",
        case.id,
        plan_time * 1e3,
        posted.len()
    );
    (operation, plan_time)
}

fn cut_chords(path: &Toolpath) -> BTreeMap<u32, Vec<[Point3; 2]>> {
    let mut passes = BTreeMap::<_, Vec<_>>::new();
    let mut previous = None;
    let mut append = |pass: u32, from, to| {
        assert!(
            previous.is_none_or(|last| pass >= last),
            "Linker reordered depth levels"
        );
        previous = Some(pass);
        passes.entry(pass).or_default().push([from, to]);
    };
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                    append(
                        motion.tag.pass.unwrap(),
                        motion.curve.start(),
                        motion.curve.end(),
                    );
                }
            }
            Span::Simultaneous { samples, .. } => {
                for pair in samples
                    .windows(2)
                    .filter(|pair| pair[1].kind == MoveKind::Cut)
                {
                    append(pair[1].tag.pass.unwrap(), pair[0].tip, pair[1].tip);
                }
            }
            _ => {}
        }
    }
    passes
}

fn add_expectations(
    case: &mut Case,
    levels: [f64; 2],
    lengths: [f64; 2],
    length_eps: f64,
    chart_level: impl Fn(Point3) -> f64 + Send + Sync + Copy + 'static,
) {
    for (id, (level, length)) in levels.into_iter().zip(lengths).enumerate() {
        let pass = id as u32;
        case.expectations.push(Expected::custom(
            format!("trace_depth/pass-{id}"),
            None,
            0.0,
            Comparison::EqualsWithin(Threshold::with_spacing(DEPTH_EPS, 0.0)),
            move |case, _, _, transform| {
                let chords = cut_chords(&case.operations[0].path);
                let (point, value) = chords[&pass]
                    .iter()
                    .flatten()
                    .copied()
                    .map(|point| {
                        let native = transform
                            .inverse()
                            .apply_point(PointIn::new(point))
                            .into_inner();
                        (point, (chart_level(native) - level).abs())
                    })
                    .max_by(|(_, a), (_, b)| a.total_cmp(b))
                    .unwrap();
                Ok(Measurement {
                    value,
                    location: Some(Location::at(point).with_operation(OP)),
                })
            },
        ));
        case.expectations.push(Expected::custom(
            format!("trace_length/pass-{id}"),
            None,
            length,
            Comparison::EqualsWithin(Threshold::with_spacing(length_eps, 0.0)),
            move |case, _, _, _| {
                let chords = cut_chords(&case.operations[0].path);
                let value = chords[&pass]
                    .iter()
                    .map(|[from, to]| from.distance(*to))
                    .sum();
                Ok(Measurement {
                    value,
                    location: Some(Location::at(chords[&pass][0][0]).with_operation(OP)),
                })
            },
        ));
    }
}

fn reverse_depth_mutation() -> Mutation {
    Mutation::new(
        MutationKind::Other,
        "reverse-trace-depth-sign",
        vec![ExpectedFailure {
            gate: "trace_depth/pass-1".into(),
            window: LocationWindow {
                op_id: Some(OP.into()),
                min_mm: Some(Point3::new(-LINE_END - 0.01, -1e-5, 2.0 * DATUM - 1e-5)),
                max_mm: Some(Point3::new(LINE_END + 0.01, 1e-5, 2.0 * DATUM + 1e-5)),
                ..LocationWindow::default()
            },
        }],
        |case| {
            for span in &mut case.operations[0].path.spans {
                let Span::ConstantAxis { moves, .. } = span else {
                    return Err(Error::Invalid(
                        "Depth sign proof requires the upright planar trace".into(),
                    ));
                };
                for motion in moves {
                    let Curve3::Line { from, to } = &mut motion.curve else {
                        return Err(Error::Invalid(
                            "Depth sign proof requires a linear trace".into(),
                        ));
                    };
                    // Reflect both endpoints at each programmed cutting height,
                    // including where a link joins that cut.
                    for point in [from, to] {
                        if point.z.abs() < DEPTH_EPS
                            || (point.z - STOCK_TOP / 2.0).abs() < DEPTH_EPS
                        {
                            point.z = 2.0 * DATUM - point.z;
                        }
                    }
                }
            }
            Ok(())
        },
    )
}

fn verify(case: &mut Case, l4: L4Options<'_>, plan_time_s: f64, pitch: f64, tier: Tier) {
    let points = cut_chords(&case.operations[0].path)
        .values()
        .map(|chords| chords.len() + 1)
        .sum();
    case.expectations.push(Expected::custom(
        "gouge/tolerance",
        None,
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(case.tolerance_mm, 0.0)),
        |_, metrics, _, _| {
            Ok(Measurement {
                value: metrics.gouge_max_mm,
                location: metrics.gouge_location.clone(),
            })
        },
    ));
    case.expectations.push(Expected::custom(
        "stock_removed",
        None,
        pitch.powi(3) / 2.0,
        Comparison::AtLeast,
        |_, metrics, _, _| {
            Ok(Measurement {
                value: metrics.removed_volume_mm3,
                location: None,
            })
        },
    ));
    let report = run_case_with_l4(
        case,
        &RunOptions {
            tier,
            spacing_mm: Some(pitch),
            include_timing: true,
            plan_time_s: Some(plan_time_s),
            point_count: Some(points),
            ..RunOptions::default()
        },
        l4,
    )
    .unwrap();
    assert!(
        report.passed,
        "{}: gates = {:#?}; mutations = {:#?}",
        case.id,
        report
            .gates
            .iter()
            .filter(|gate| !gate.pass)
            .collect::<Vec<_>>(),
        report.mutations
    );
    if let Some(directory) = std::env::var_os("WP20_TRACE_METRICS_DIR") {
        let suffix = match tier {
            Tier::Fast => "fast",
            Tier::Full => "full",
        };
        let stem = case.id.strip_prefix("trace/").unwrap();
        let path = std::path::PathBuf::from(directory).join(format!("{stem}-{suffix}.json"));
        std::fs::write(path, report.baseline_json().unwrap()).unwrap();
    }
}

fn planar(tier: Tier, pitch: f64) {
    let tilt =
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians());
    for shape in [Shape::Line, Shape::Arc, Shape::Rectangle] {
        let trace = shape.trace();
        let mut upright: Option<Vec<Point3>> = None;
        for (suffix, rotation) in [("", DQuat::IDENTITY), ("-tilted", tilt)] {
            let rotation_rigid =
                Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
            let chart = PlaneChart::new(
                Rigid::from_rotation_translation(rotation, rotation * Vec3::Z * DATUM).unwrap(),
            );
            let mut case = shape.case(suffix).transformed(&rotation_rigid).unwrap();
            let work_from_part = rotation_rigid.inverse();
            case.transforms.push(NamedTransform {
                name: "mount".into(),
                rigid: work_from_part,
            });
            let setup = Setup {
                work_from_part: work_from_part.to_matrix().transpose().to_cols_array(),
                ..Setup::default()
            };
            let l4 = L4Options {
                setup: Some("mount"),
                ..L4Options::new("xyz")
            };
            let (operation, time) = plan_deterministic(&case, &trace, &chart, l4, &setup, "top");
            let chords = cut_chords(&operation.path);
            assert_eq!(chords.len(), 2);
            if matches!(shape, Shape::Rectangle) {
                assert!(chords.values().all(|edges| {
                    edges.first().unwrap()[0].distance(edges.last().unwrap()[1]) < DEPTH_EPS
                }));
            }
            let local_cuts: Vec<_> = chords
                .into_values()
                .flatten()
                .flatten()
                .map(|p| rotation.conjugate() * p)
                .collect();
            if let Some(reference) = upright.as_ref() {
                assert_eq!(local_cuts.len(), reference.len());
                assert!(
                    reference
                        .iter()
                        .zip(&local_cuts)
                        .all(|(a, b)| a.distance(*b) < DEPTH_EPS)
                );
            } else {
                upright = Some(local_cuts);
            }
            case.operations = vec![operation];
            if matches!(shape, Shape::Line) && suffix.is_empty() {
                case.mutations.push(reverse_depth_mutation());
            }
            let length_eps = if matches!(shape, Shape::Arc) {
                ARC_LENGTH_EPS
            } else {
                DEPTH_EPS
            };
            add_expectations(
                &mut case,
                [STOCK_TOP / 2.0 - DATUM, FINAL_LEVEL],
                [shape.length(); 2],
                length_eps,
                move |p| (rotation.conjugate() * p).z - DATUM,
            );
            verify(&mut case, l4, time, pitch, tier);
        }
    }
}

fn cylinder(tier: Tier, pitch: f64) {
    let (mut case, chart, trace) = fixture::helix();
    let l4 = L4Options::new("xyza-table-tcp");
    let (operation, time) =
        plan_deterministic(&case, &trace, &chart, l4, &Setup::default(), "groove");
    let chords = cut_chords(&operation.path);
    assert_eq!(chords.len(), 2);
    let axial = BAR_END - BAR_START;
    let angular = TAU * axial / BAR_LEAD;
    for edges in chords.values() {
        assert!((edges[0][0].x - BAR_START).abs() < DEPTH_EPS);
        assert!((edges.last().unwrap()[1].x - BAR_END).abs() < DEPTH_EPS);
        let turn: f64 = edges
            .iter()
            .map(|[a, b]| {
                let a = chipwise_geom::Point2::new(a.y, a.z);
                let b = chipwise_geom::Point2::new(b.y, b.z);
                a.perp_dot(b).atan2(a.dot(b))
            })
            .sum();
        assert!(
            (turn - angular).abs() < DEPTH_EPS,
            "Trace winding was {turn} rad"
        );
    }
    case.operations = vec![operation];
    let levels = [BAR_FINAL_LEVEL / 2.0, BAR_FINAL_LEVEL];
    add_expectations(
        &mut case,
        levels,
        levels.map(|level| axial.hypot((BAR_RADIUS + level) * angular)),
        BAR_LENGTH_EPS,
        |p| p.y.hypot(p.z) - BAR_RADIUS,
    );
    verify(&mut case, l4, time, pitch, tier);
}

#[test]
fn planar_trace_line_arc_and_rectangle_at_two_mounts() {
    planar(Tier::Fast, 0.06);
}

#[test]
fn cylinder_trace_preserves_depth_and_winding_across_seams() {
    cylinder(Tier::Fast, 0.18);
}

#[test]
#[ignore = "full trace stock-replay pitch"]
fn trace_full_oracle() {
    planar(Tier::Full, 0.03);
    cylinder(Tier::Full, 0.10);
}

#[test]
fn trace_rejects_ascending_levels_with_a_location() {
    let shape = Shape::Line;
    let trace = Trace {
        final_level: -FINAL_LEVEL,
        ..shape.trace()
    };
    let chart = PlaneChart::new(
        Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::Z * DATUM).unwrap(),
    );
    let error = plan_case(&shape.case(""), &trace, &chart, "xyz", &Setup::default()).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    assert_eq!(error.location, Some(Point3::new(-LINE_END, 0.0, DATUM)));
}

/// Only the requested guide and cutter set the permission. Challenge it
/// with separate swept motions, without ever generating a pass.
#[test]
fn projected_trace_does_not_authorize_a_shifted_or_deeper_chord() {
    use chipwise_camcore::pattern::{Pattern, PatternCtx};
    use chipwise_contact::{LinearMove, SweepOptions, SweepStatus, ToolPose, swept_gouge};
    use chipwise_geom::{Polyline2, Unit3};
    use chipwise_ops_prismatic::trace::{Engraving, TracePath};

    let case = Shape::Line.case("");
    let tool = case.tools[0].assembly().unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let guide = Polyline2::new(vec![
        Point2::new(-LINE_END, 0.75),
        Point2::new(LINE_END, 0.75),
    ])
    .unwrap();
    let request = Engraving(vec![Trace {
        path: TracePath::Projected {
            guide,
            rises: vec![0., 0.2],
        },
        start_level: 0.,
        final_level: -0.4,
        ..Shape::Line.trace()
    }]);
    let permission = |cutter: &chipwise_cutter::Cutter| {
        request
            .authorized_removal(&PatternCtx {
                op: &OpId(OP.into()),
                chart: &chart,
                region: None,
                cutter,
                tolerance: &ToleranceBudget::finishing(),
                stock: None,
                depth: -0.4,
                cancellation: &Default::default(),
            })
            .unwrap()
    };
    // A cylindrical maximum-radius permission would miss both of
    // these violations at the narrow end of a profiled cutter.
    use chipwise_cutter::{Cutter, CutterShape};
    for shape in [
        CutterShape::Chamfer {
            diameter: 2.5,
            tip_diameter: 0.2,
            half_angle: std::f64::consts::FRAC_PI_4,
        },
        CutterShape::Bull {
            diameter: 2.5,
            corner_radius: 0.8,
        },
    ] {
        let cutter = Cutter::new(shape, 2.).unwrap();
        let allowed = permission(&cutter);
        assert!(!allowed.contains(Point3::new(0., 1.8, -0.28)));
        for x in [-LINE_END, 0., LINE_END] {
            let tip = -0.3 + x * 0.1 / LINE_END;
            for z in [0., 0.02, 0.5, 1.2] {
                let radius = cutter.profile().radius_at(z).unwrap();
                for i in 0..36 {
                    let (sn, cs) = (i as f64 * TAU / 36.).sin_cos();
                    let p = Point3::new(x + radius * cs, 0.75 + radius * sn, tip + z);
                    assert!(allowed.contains(p), "{p:?}");
                }
            }
        }
    }
    let volumes = permission(tool.cutter());
    let mut scene = ClearanceScene::new();
    scene.add_part("plate", &case.part, 0., 0.).unwrap();
    scene.set_authorized_removal(volumes);
    let allowed = |y, dz| {
        let pose = |x, z| ToolPose {
            tip: Point3::new(x, y, z),
            axis: Unit3::Z,
        };
        let chord =
            LinearMove::new(pose(-LINE_END, -0.4 + dz), pose(LINE_END, -0.2 + dz), &tool).unwrap();
        matches!(
            swept_gouge(&scene, &tool, &chord, SweepOptions::default())
                .unwrap()
                .status,
            SweepStatus::Clear
        )
    };
    assert!(allowed(0.75, 0.));
    assert!(!allowed(0.75, -0.2));
    assert!(!allowed(0.30, 0.));
}
