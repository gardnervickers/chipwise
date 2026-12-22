#[path = "chamfer/coupons.rs"]
mod coupons;

use std::{path::PathBuf, time::Instant};

use chipwise_camcheck::{
    Case, CaseReport, Fixture, L4Options, NamedTransform, Operation, RunOptions,
    benchmark::report_plan_budget, posted::post_case, run_case_with_l4,
};
use chipwise_camcore::{
    axis::{Fixed, MachineAdmissible},
    chart::PlaneChart,
    link::{LinkOptions, StandardLinker},
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, Projection},
    select::{Avoid, AvoidGeometry, Selection, Target, ToolContainment},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Aabb3, Bvh, Curve3, Part, Point2, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3, glam::DQuat,
    plane2d::Region2, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, TcpMotion, profiles};
use chipwise_ops_prismatic::chamfer::{Chamfer, Edge, Settings, SkipReason};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{Move, MoveKind, OpId, Span, ToolId, Toolpath};

const TOL: f64 = 0.10;
const PITCH: f64 = 0.04;
const WIDTH: f64 = 0.32;
const DEPTH: f64 = WIDTH;
const TIP_OFFSET: f64 = 0.17;
const OP: &str = "chamfer";
const XYZ: L4Options<'_> = L4Options::new("xyz");

fn pattern(edges: Vec<Edge>, selection: Selection) -> Chamfer {
    Chamfer::new(
        edges,
        Settings {
            width: WIDTH,
            tip_offset: Some(TIP_OFFSET),
            max_pass_width: None,
            stock_to_leave: 0.0,
        },
        selection,
    )
}

fn blank(shape: StockShape) -> AnalyticStock {
    let shape = match shape {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    };
    AnalyticStock::new(shape, 0.01).unwrap()
}

fn plan(
    case: &Case,
    pattern: &Chamfer,
    chart_mount: Rigid<Part, Part>,
    stock: &dyn StockView,
) -> Result<Toolpath, PlanError> {
    plan_with_authorization(case, pattern, chart_mount, stock, false, false).map(|(path, _)| path)
}

fn plan_with_authorization(
    case: &Case,
    pattern: &Chamfer,
    chart_mount: Rigid<Part, Part>,
    stock: &dyn StockView,
    authorize: bool,
    local_stock: bool,
) -> Result<(Toolpath, chipwise_geom::removal::RemovalVolumes), PlanError> {
    plan_with_links(
        case,
        pattern,
        chart_mount,
        stock,
        authorize,
        local_stock,
        Chamfer::link_options(0.65),
    )
}

fn plan_with_links(
    case: &Case,
    pattern: &Chamfer,
    chart_mount: Rigid<Part, Part>,
    stock: &dyn StockView,
    authorize: bool,
    local_stock: bool,
    mut options: LinkOptions,
) -> Result<(Toolpath, chipwise_geom::removal::RemovalVolumes), PlanError> {
    let mut scene = ClearanceScene::new();
    scene
        .add_part("retained design", &case.part, 0.0, 0.0)
        .unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let assembly = case.tools[0].assembly().unwrap();
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup {
        work_from_part: chart_mount
            .inverse()
            .to_matrix()
            .transpose()
            .to_cols_array(),
        ..Setup::default()
    };
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let chart = PlaneChart::new(
        Rigid::from_axes(
            chart_mount
                .apply_point(PointIn::new(Point3::ZERO))
                .into_inner(),
            chart_mount.apply_unit(UnitIn::new(Unit3::X)).into_inner(),
            chart_mount.apply_unit(UnitIn::new(Unit3::Y)).into_inner(),
            1e-10,
        )
        .unwrap(),
    );
    let axis = chart_mount.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
    let admissible = MachineAdmissible {
        model: &machine,
        setup: &setup,
    };
    let part_bvh = Bvh::new(&case.part);
    macro_rules! environment {
        () => {
            PlanEnv {
                part: &case.part,
                part_bvh: &part_bvh,
                scene: &scene,
                pose_obstacles: None,
                assembly: &assembly,
                admissible: &admissible,
                tolerance,
                stock: Some(stock),
                cancellation: Default::default(),
                progress: None,
            }
        };
    }
    let job = OpInput {
        op: OpId(OP.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart: &chart,
        region: None,
        pattern,
        policy: &Fixed(axis),
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Trim,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 300.0,
            lead: 300.0,
            plunge: 75.0,
            ramp: 75.0,
            link: 300.0,
            retract: 300.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    options.stock.margin = 0.04;
    options.stock.local_clearance = local_stock;
    let linker = StandardLinker::new(options, Some(stock));
    let removal = if authorize {
        pipeline::authorized_removal(&job, &environment!())?
    } else {
        Default::default()
    };
    if !removal.is_empty() {
        scene.set_authorized_removal(removal.clone());
    }
    let path = pipeline::plan_with_options(
        &job,
        &mut environment!(),
        &linker,
        &pipeline::PlanOptions {
            local_stock_bounds: local_stock,
            ..Default::default()
        },
    )?;
    Ok((path.path, removal))
}

fn cut_moves(path: &Toolpath) -> impl Iterator<Item = &Move> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|movement| movement.kind == MoveKind::Cut)
}

fn assign(case: &mut Case, path: Toolpath) {
    case.operations = vec![Operation {
        path,
        allowance_mm: 0.0,
        target_faces: vec!["bevel".into()],
    }];
}

fn commit_prefix(case: &Case, prior: &Toolpath) -> DexelStock {
    let blank = blank(case.stock);
    let stock = DexelStock::from_analytic(
        &blank,
        DexelSettings {
            spacing: Some(0.08),
            finish_tolerance: TOL,
            ..DexelSettings::default()
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(prior.tool.clone(), case.tools[1].assembly().unwrap());
    let stock = stock
        .commit(prior, &tools, CommitOptions::default())
        .unwrap();
    assert!(stock.last_commit().unwrap().collisions.is_empty());
    stock.fresh_query_view()
}

fn prepend(case: &mut Case, prior: Toolpath) {
    case.operations.insert(
        0,
        Operation {
            path: prior,
            allowance_mm: 0.0,
            target_faces: Vec::new(),
        },
    );
}

fn evaluate(case: &Case, options: L4Options<'_>, plan_time_ms: Option<f64>) -> CaseReport {
    run_case_with_l4(
        case,
        &RunOptions {
            spacing_mm: Some(PITCH),
            include_timing: plan_time_ms.is_some(),
            plan_time_s: plan_time_ms.map(|ms| ms / 1000.0),
            run_mutations: false,
            ..Default::default()
        },
        options,
    )
    .unwrap()
}

fn assert_pass(report: &CaseReport) {
    assert_pass_with_raster_allowance(report, 0.0);
}

fn assert_pass_with_raster_allowance(report: &CaseReport, gouge_bound: f64) {
    assert!(
        report.passed,
        "{:#?}",
        report
            .gates
            .iter()
            .filter(|gate| !gate.pass)
            .collect::<Vec<_>>()
    );
    let metrics = report.metrics.as_ref().unwrap();
    assert!(
        metrics.gouge_max_mm <= gouge_bound,
        "{:#?}",
        metrics.gouge_location
    );
    assert!(metrics.collisions.is_empty());
}

fn cuts_posted(case: &Case, options: L4Options<'_>) -> usize {
    let program = post_case(case, options).unwrap();
    let lines: Vec<_> = program.program.text.lines().collect();
    program
        .lowered
        .moves()
        .zip(&program.program.move_lines)
        .filter(|(movement, _)| {
            movement.semantic == MoveKind::Cut && matches!(movement.motion, TcpMotion::Arc { .. })
        })
        .map(|(_, mapping)| {
            mapping.lines.map_or(0, |range| {
                lines[range.first - 1..range.last]
                    .iter()
                    .filter(|line| {
                        line.split_whitespace()
                            .any(|word| matches!(word, "G2" | "G3"))
                    })
                    .count()
            })
        })
        .sum()
}

fn baseline(report: &CaseReport, name: &str, arcs: usize) {
    let Some(dir) = std::env::var_os("CHIPWISE_CHAMFER_METRICS_DIR") else {
        return;
    };
    let directory = PathBuf::from(dir);
    std::fs::create_dir_all(&directory).unwrap();
    let mut measured: serde_json::Value =
        serde_json::from_slice(&report.baseline_json().unwrap()).unwrap();
    measured["posted_cut_arcs"] = serde_json::json!(arcs);
    std::fs::write(
        directory.join(format!("{name}.fast.baseline.json")),
        serde_json::to_vec_pretty(&measured).unwrap(),
    )
    .unwrap();
}

#[test]
fn upright_bosses_chamfer_to_width_in_posted_stock() {
    for round in [false, true] {
        let (mut case, edges) = coupons::boss(round);
        let for_threads = |threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    let pattern = pattern(edges.clone(), Selection::default());
                    let start = Instant::now();
                    let (path, _) = plan_with_authorization(
                        &case,
                        &pattern,
                        Rigid::identity(),
                        &blank(case.stock),
                        false,
                        true,
                    )
                    .unwrap();
                    let elapsed = start.elapsed();
                    assert!(pattern.notes().is_empty(), "{:?}", pattern.notes());
                    (path, elapsed.as_secs_f64() * 1000.0)
                })
        };
        let (path, plan_time) = for_threads(1);
        let (parallel, _) = for_threads(4);
        assert_eq!(
            serde_json::to_vec(&path).unwrap(),
            serde_json::to_vec(&parallel).unwrap()
        );
        if round {
            eprintln!("{} cold plan {plan_time:.3} ms", case.id);
        } else {
            report_plan_budget(&format!("{} cold plan", case.id), plan_time, 100.0);
        }
        assert!(path.spans.iter().any(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| {
                motion.kind == MoveKind::Lead && matches!(motion.curve, Curve3::Arc { .. })
            }),
            _ => false,
        }));
        assign(&mut case, path);
        let mut parallel_case = case.clone();
        assign(&mut parallel_case, parallel);
        assert_eq!(
            post_case(&case, XYZ).unwrap().program.text,
            post_case(&parallel_case, XYZ).unwrap().program.text
        );
        let report = evaluate(&case, XYZ, Some(plan_time));
        assert_pass(&report);
        let arcs = cuts_posted(&case, XYZ);
        assert!(arcs >= 2, "{arcs} arcs posted for {}", case.id);
        baseline(
            &report,
            if round { "round-boss" } else { "straight-boss" },
            arcs,
        );
        if round {
            for span in &mut case.operations[0].path.spans {
                let Span::ConstantAxis { moves, .. } = span else {
                    continue;
                };
                *moves = moves
                    .iter()
                    .flat_map(|motion| {
                        if motion.kind != MoveKind::Cut
                            || !matches!(motion.curve, Curve3::Arc { .. })
                        {
                            return vec![motion.clone()];
                        }
                        motion
                            .curve
                            .flatten(0.001)
                            .windows(2)
                            .map(|segment| {
                                let mut line = motion.clone();
                                line.curve = Curve3::line(segment[0], segment[1]).unwrap();
                                line
                            })
                            .collect()
                    })
                    .collect();
            }
            assert_eq!(
                cuts_posted(&case, XYZ),
                0,
                "flattened arcs must fail the posted arc gate"
            );
        }
    }
}

#[test]
fn round_boss_agrees_at_compound_tilt() {
    let (mut reference, edges) = coupons::boss(true);
    let mount = Rigid::from_rotation_translation(
        DQuat::from_rotation_z(40.0_f64.to_radians())
            * DQuat::from_rotation_x(25.0_f64.to_radians()),
        Vec3::new(2.0, -1.0, 0.5),
    )
    .unwrap();
    let mut tilted = reference.transformed(&mount).unwrap();
    let pattern = pattern(edges, Selection::default());
    let upright_path = plan(
        &reference,
        &pattern,
        Rigid::identity(),
        &blank(reference.stock),
    )
    .unwrap();
    let tilted_path = plan(&tilted, &pattern, mount, &blank(tilted.stock)).unwrap();
    let points = |path: &Toolpath, frame: Rigid<Part, Part>| {
        cut_moves(path)
            .flat_map(|movement| {
                [movement.curve.start(), movement.curve.end()]
                    .map(move |p| frame.apply_point(PointIn::new(p)).into_inner())
            })
            .collect::<Vec<_>>()
    };
    let upright = points(&upright_path, Rigid::identity());
    let transformed = points(&tilted_path, mount.inverse());
    assert_eq!(upright.len(), transformed.len());
    for (upright, transformed) in upright.into_iter().zip(transformed) {
        assert!(
            upright.distance(transformed) <= 1e-8,
            "{upright} != {transformed}"
        );
    }
    assert!(
        cut_moves(&tilted_path)
            .filter(|m| matches!(m.curve, Curve3::Arc { .. }))
            .count()
            >= 2
    );
    assign(&mut reference, upright_path);
    assign(&mut tilted, tilted_path);
    tilted.transforms = vec![NamedTransform {
        name: "compound".into(),
        rigid: mount.inverse(),
    }];
    let options = L4Options {
        setup: Some("compound"),
        ..XYZ
    };
    let report = evaluate(&tilted, options, None);
    // The oblique dexel grid introduces a sub-pitch classification fringe.
    // The inverse-mapped canonical cuts above still agree exactly.
    assert_pass_with_raster_allowance(&report, PITCH * 0.5);
    let arcs = cuts_posted(&tilted, options);
    // The inverse setup brings the tilted cut plane back to machine XY.
    // Posting should retain the same circular cuts as the upright setup.
    assert!(arcs > 0);
    assert_eq!(arcs, cuts_posted(&reference, XYZ));
    baseline(&report, "compound-tilt", arcs);
}

#[test]
fn unprepared_stock_has_a_part_frame_note() {
    let (case, edges) = coupons::boss(false);
    let pattern = pattern(edges, Selection::default());
    let stock = blank(StockShape::Box {
        min: [-3.0; 3],
        max: [3.0, 3.0, 0.0],
    });
    let error = plan(&case, &pattern, Rigid::identity(), &stock).unwrap_err();
    assert!(
        matches!(error.kind, pipeline::PlanErrorKind::RegionEmpty),
        "{error:?}"
    );
    let notes = pattern.notes();
    assert_eq!(notes.len(), 4, "{notes:?}");
    assert!(
        notes
            .iter()
            .all(|note| note.at.is_finite() && note.reason == SkipReason::UnpreparedStock)
    );
}

#[test]
fn selected_face_and_avoid_boundary_limit_cut_motion() {
    let (case, mut edges) = coupons::boss(false);
    edges[0].faces = vec![coupons::BEVEL];
    edges[1].faces = vec![coupons::BEVEL];
    let selection = Selection {
        target: Target::Faces(vec![coupons::BEVEL]),
        ..Selection::default()
    };
    let selected = plan(
        &case,
        &pattern(edges.clone(), selection.clone()),
        Rigid::identity(),
        &blank(case.stock),
    )
    .unwrap();
    let selected_tips: Vec<_> = cut_moves(&selected)
        .map(|m| m.curve.point_at(m.curve.length() / 2.0))
        .collect();
    assert!(selected_tips.iter().any(|tip| tip.y < -coupons::HALF_Y));
    assert!(selected_tips.iter().any(|tip| tip.x > coupons::HALF_X));
    assert!(
        selected_tips
            .iter()
            .all(|tip| tip.y <= -coupons::HALF_Y || tip.x >= coupons::HALF_X)
    );

    // Cover the middle of the right edge. The explicit tangent lead
    // would enter stock over the keep-out before reaching the upper stub.
    let avoid = Region2::rectangle(Point2::new(1.45, -0.45), Point2::new(2.4, 0.45)).unwrap();
    let selection = Selection {
        avoid: vec![Avoid {
            name: "right-edge keep-out".into(),
            geometry: AvoidGeometry::Boundary {
                contour: avoid.components()[0].outer.clone(),
                tool: ToolContainment::Center,
            },
            clearance: 0.0,
        }],
        ..selection
    };
    let bounded = pattern(edges.clone(), selection.clone());
    let error = plan(&case, &bounded, Rigid::identity(), &blank(case.stock)).unwrap_err();
    assert_eq!(error.kind, pipeline::PlanErrorKind::NoAdmissibleEntry);
    // Automatic chamfer leads can also arrive from the side.
    let (limited, _) = plan_with_links(
        &case,
        &bounded,
        Rigid::identity(),
        &blank(case.stock),
        false,
        false,
        Chamfer::default_link_options(WIDTH),
    )
    .unwrap();
    // The cleared side lead reaches the upper segment without crossing
    // the keep-out. Both ends are above its Y maximum, as is the line.
    assert!(limited.spans.iter().any(|span| {
        let Span::ConstantAxis { moves, .. } = span else {
            return false;
        };
        moves.iter().any(|movement| {
            movement.kind == MoveKind::Lead
                && matches!(movement.curve,
                    Curve3::Line { from, to } if from.x > to.x && to.x > coupons::HALF_X
                        && from.y > 0.45 && to.y > 0.45 && (to.y-from.y).abs() < 1e-9
                )
        })
    }));
    let path_length: f64 = cut_moves(&selected).map(|m| m.curve.length()).sum();
    let limited_length: f64 = cut_moves(&limited).map(|m| m.curve.length()).sum();
    assert!(
        limited_length < path_length - 0.4,
        "{limited_length} vs {path_length}"
    );
    assert!(cut_moves(&limited).all(|movement| {
        movement
            .curve
            .flatten(0.003)
            .into_iter()
            .all(|point| avoid.signed_clearance(point.truncate()) <= 0.01)
    }));

    // A physical avoid zone also protects entry, withdrawal, and transfers.
    let bounds = Aabb3 {
        min: Point3::new(1.45, -0.45, -0.6),
        max: Point3::new(2.4, 0.45, 1.2),
    };
    let mesh = Fixture::box_from_bounds("right-edge keep-out", bounds.min, bounds.max)
        .unwrap()
        .mesh;
    let selection = Selection {
        avoid: vec![Avoid {
            name: "right-edge keep-out".into(),
            geometry: AvoidGeometry::Volume(mesh),
            clearance: 0.0,
        }],
        ..selection
    };
    let protected = plan(
        &case,
        &pattern(edges, selection),
        Rigid::identity(),
        &blank(case.stock),
    )
    .unwrap();
    assert!(
        protected
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .all(|movement| movement
                .curve
                .flatten(0.003)
                .into_iter()
                .all(|point| !bounds.contains_point(point)))
    );
}

fn translated_path(path: &mut Toolpath, delta: Vec3) {
    let transform = Rigid::<Part, Part>::from_rotation_translation(DQuat::IDENTITY, delta).unwrap();
    for span in &mut path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for movement in moves {
            movement.curve = movement.curve.transformed(&transform);
        }
    }
}

fn failed(report: &CaseReport, name: &str) -> f64 {
    let gate = report.gates.iter().find(|gate| gate.name == name).unwrap();
    assert!(!gate.pass, "{gate:?}");
    let witness = gate
        .location
        .as_ref()
        .expect("failed gate must locate the defect");
    assert_eq!(witness.op_id.as_deref(), Some(OP), "{gate:?}");
    assert!(witness.point_mm.is_some(), "{gate:?}");
    eprintln!("mutation rejected by {gate:?}");
    gate.value.unwrap()
}

#[test]
fn tip_radius_and_wrong_side_fail_independent_replay() {
    let (mut case, mut edges) = coupons::boss(false);
    edges.truncate(1);
    case.expectations = vec![coupons::width_gate(vec![edges[0].curve])];
    let path = plan(
        &case,
        &pattern(edges, Selection::default()),
        Rigid::identity(),
        &blank(case.stock),
    )
    .unwrap();
    assign(&mut case, path.clone());
    case.operations[0].target_faces.clear();
    assert_pass(&evaluate(&case, XYZ, None));

    // The side under test travels along +X with retained material toward +Y.
    // Removing the conical contribution to radial offset translates the
    // whole path so the realized width is wider by 2 × the midpoint error.
    translated_path(&mut case.operations[0].path, Vec3::Y * TIP_OFFSET);
    failed(&evaluate(&case, XYZ, None), "chamfer-width");

    case.operations[0].path = path;
    let effective_wall_radius = 0.15 + TIP_OFFSET;
    translated_path(
        &mut case.operations[0].path,
        Vec3::Y * (2.0 * effective_wall_radius),
    );
    failed(&evaluate(&case, XYZ, None), "gouge");
}

#[test]
fn adjacent_wall_trims_cut_and_unchecked_motion_collides() {
    let (mut case, edges) = coupons::boss(false);
    let stock = &blank(case.stock);
    let unobstructed = plan(
        &case,
        &pattern(edges.clone(), Selection::default()),
        Rigid::identity(),
        stock,
    )
    .unwrap();
    let adjacent = Fixture::box_from_bounds(
        "adjacent-wall",
        Point3::new(-0.2, -2.8, -0.55),
        Point3::new(0.6, -2.4, 1.5),
    )
    .unwrap();
    case.fixtures.push(adjacent);
    let checked = plan(
        &case,
        &pattern(edges, Selection::default()),
        Rigid::identity(),
        stock,
    )
    .unwrap();
    let length = |path| {
        cut_moves(path)
            .map(|movement| movement.curve.length())
            .sum::<f64>()
    };
    assert!(length(&checked) < length(&unobstructed) - 0.3);
    assign(&mut case, checked);
    case.operations[0].target_faces.clear();
    case.expectations.clear();
    assert_pass(&evaluate(&case, XYZ, None));

    case.operations[0].path = unobstructed;
    failed(&evaluate(&case, XYZ, None), "collisions");
}

#[test]
fn through_hole_chamfers_against_committed_stock() {
    verify_internal(coupons::through_hole(), "through-hole");
}

#[test]
fn rounded_pocket_chamfers_against_committed_stock() {
    verify_internal(coupons::rounded_pocket(), "rounded-pocket");
}

fn verify_internal((mut case, edges, prior): (Case, Vec<Edge>, Toolpath), name: &str) {
    let pattern = pattern(edges, Selection::default());
    let stock = commit_prefix(&case, &prior);
    let start = Instant::now();
    let path = plan(&case, &pattern, Rigid::identity(), &stock)
        .unwrap_or_else(|error| panic!("{error:?}; notes {:?}", pattern.notes()));
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    assert!(pattern.notes().is_empty(), "{:?}", pattern.notes());
    eprintln!("{} cold against committed stock {elapsed:.3} ms", case.id);
    assign(&mut case, path);
    prepend(&mut case, prior);
    let report = evaluate(&case, XYZ, Some(elapsed));
    assert_pass(&report);
    let arcs = cuts_posted(&case, XYZ);
    assert!(arcs >= 2);
    baseline(&report, name, arcs);
}

fn prepare_boss_stock(case: &mut Case) -> (DexelStock, Toolpath) {
    let StockShape::Box { max, .. } = &mut case.stock else {
        unreachable!()
    };
    max[2] = 0.2;
    case.tools.push(coupons::prep_tool("face-prep", 1.0));
    let left = -2.25;
    let right = 2.25;
    let rows = [-1.24, -0.62, 0.0, 0.62, 1.24];
    let mut stations = vec![(Point3::new(left, rows[0], 0.0), MoveKind::Plunge)];
    for (index, y) in rows.into_iter().enumerate() {
        let (from, to) = if index % 2 == 0 {
            (left, right)
        } else {
            (right, left)
        };
        if index > 0 {
            stations.push((Point3::new(from, y, 0.0), MoveKind::Cut));
        }
        stations.push((Point3::new(to, y, 0.0), MoveKind::Cut));
    }
    stations.push((Point3::new(right, rows[4], 0.6), MoveKind::Retract));
    let prior = coupons::prep_path(
        "prepare-top",
        case.tools[1].id(),
        Point3::new(left, rows[0], 0.6),
        &stations,
    );
    let stock = commit_prefix(case, &prior);
    (stock, prior)
}

#[test]
fn faced_boss_replays_a_cold_committed_stock_plan() {
    let (mut case, edges) = coupons::boss(false);
    case.id = "chamfer/faced-boss".into();
    let (stock, prior) = prepare_boss_stock(&mut case);
    let pattern = pattern(edges, Selection::default());
    let start = Instant::now();
    let (path, _) =
        plan_with_authorization(&case, &pattern, Rigid::identity(), &stock, false, true).unwrap();
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    report_plan_budget(
        "faced boss cold plan against committed stock",
        elapsed,
        100.0,
    );
    assign(&mut case, path);
    prepend(&mut case, prior);
    let report = evaluate(&case, XYZ, Some(elapsed));
    assert_pass(&report);
    baseline(&report, "faced-boss", cuts_posted(&case, XYZ));
}

#[test]
fn spot_drill_uses_the_conical_flank_for_two_width_passes() {
    let (mut case, edges) = coupons::boss(false);
    case.tools[0].definition.kind = chipwise_tools::ToolKind::SpotDrill;
    let pattern = Chamfer::new(
        edges,
        Settings {
            width: WIDTH,
            tip_offset: Some(TIP_OFFSET),
            max_pass_width: Some(0.2),
            stock_to_leave: 0.0,
        },
        Selection::default(),
    );
    let path = plan(&case, &pattern, Rigid::identity(), &blank(case.stock)).unwrap();
    let mut depths: Vec<_> = cut_moves(&path)
        .map(|motion| motion.curve.start().z)
        .collect();
    depths.sort_by(f64::total_cmp);
    depths.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert_eq!(depths.len(), 2);
    assert!((depths[1] - depths[0] - WIDTH * 0.5).abs() < 1e-9);
    assign(&mut case, path);
    assert_pass(&evaluate(&case, XYZ, None));
}

#[test]
fn native_sharp_boss_cuts_only_the_authorized_bevel() {
    let (mut case, mut edges) = coupons::boss(false);
    let StockShape::Box { min, max } = case.stock else {
        unreachable!()
    };
    case.part = Fixture::box_from_bounds("sharp design", min.into(), max.into())
        .unwrap()
        .mesh;
    // Authorize one source edge, with adjoining walls still belonging to the
    // sharp design. The probe interval clears the terminal cutter footprint.
    edges.truncate(1);
    let source = edges[0].curve;
    let probe = chipwise_geom::Seg2::Line {
        from: source.point_at(0.23),
        to: source.point_at(0.77),
    };
    case.expectations = vec![coupons::width_gate(vec![probe])];
    let (stock, prior) = prepare_boss_stock(&mut case);
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let pattern = pattern(edges.clone(), Selection::default()).protect_sharp_caps();
                let start = Instant::now();
                let (path, removal) = plan_with_authorization(
                    &case,
                    &pattern,
                    Rigid::identity(),
                    &stock.fresh_query_view(),
                    true,
                    true,
                )
                .unwrap();
                (path, removal, start.elapsed().as_secs_f64() * 1000.0)
            })
    };
    let (path, removal, ms) = run(4);
    let (single_thread, single_volume, _) = run(1);
    assert_eq!(
        serde_json::to_vec(&(&path, &removal)).unwrap(),
        serde_json::to_vec(&(&single_thread, &single_volume)).unwrap()
    );
    report_plan_budget("sharp boss cold plan against committed stock", ms, 100.0);
    assert!(!removal.is_empty());
    assert!(cut_moves(&path).count() >= 1);
    assign(&mut case, path);
    case.operations[0].target_faces.clear();
    prepend(&mut case, prior);
    let program = post_case(&case, XYZ).unwrap();
    let authorization = std::sync::Arc::new(move |op, point| {
        op == 1 && removal.contains(Point3::from_array(point))
    });
    let posted = program
        .replay_with_removal(&case, PITCH, authorization)
        .unwrap();
    let metrics = posted.measure(&case, PITCH).unwrap();
    assert_eq!(metrics.gouge_max_mm, 0.0);
    assert!(metrics.collisions.is_empty());
    let gates = chipwise_camcheck::gate::standard_gates(&case, &metrics);
    assert!(gates.iter().all(|gate| gate.pass), "{gates:#?}");
    let unscoped = program.replay(&case, PITCH).unwrap();
    assert!(unscoped.measure(&case, PITCH).unwrap().gouge_max_mm > 0.0);
}

#[test]
fn chamfer_stays_within_an_open_selection_with_side_leads() {
    let (mut case, mut edges) = coupons::boss(false);
    let StockShape::Box { min, max } = case.stock else {
        unreachable!()
    };
    case.part = Fixture::box_from_bounds("sharp design", min.into(), max.into())
        .unwrap()
        .mesh;
    // Both ends are in the middle of a longer wall. A tangent arc
    // must extend well beyond the permitted strip before reaching air.
    edges.truncate(1);
    let side = edges[0].curve;
    edges[0].curve = chipwise_geom::Seg2::Line {
        from: side.point_at(0.2),
        to: side.point_at(0.8),
    };
    let stock = blank(case.stock);
    let run = |options| {
        let pattern = pattern(edges.clone(), Selection::default()).protect_sharp_caps();
        plan_with_links(
            &case,
            &pattern,
            Rigid::identity(),
            &stock,
            true,
            true,
            options,
        )
    };
    let (path, _) = run(Chamfer::default_link_options(WIDTH)).unwrap();
    let leads: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|m| m.kind == MoveKind::Lead)
        .collect();
    let [approach, departure] = leads.as_slice() else {
        panic!("{leads:?}")
    };
    let delta = |m: &Move| m.curve.end() - m.curve.start();
    assert!(delta(approach).y > WIDTH && delta(departure).y < -WIDTH);
    for movement in leads {
        assert!(delta(movement).x.abs() < 1e-9 && delta(movement).z.abs() < 1e-9);
    }
    // Explicit tangent settings and direct entry never opt into side leads.
    for radius in [0.0, WIDTH + 0.65] {
        let error = run(Chamfer::link_options(radius)).unwrap_err();
        assert!(
            matches!(error.kind, pipeline::PlanErrorKind::NoAdmissibleEntry),
            "{error:?}"
        );
    }
}

#[test]
fn short_selection_reports_the_footprint_once_across_width_passes() {
    let (case, mut edges) = coupons::boss(false);
    edges.truncate(1);
    let side = edges[0].curve;
    edges[0].curve = chipwise_geom::Seg2::Line {
        from: side.point_at(0.4),
        to: side.point_at(0.6),
    };
    let length = edges[0].curve.length();
    let pattern = Chamfer::new(
        edges,
        Settings {
            width: WIDTH,
            tip_offset: Some(TIP_OFFSET),
            max_pass_width: Some(WIDTH / 3.),
            stock_to_leave: 0.,
        },
        Selection::default(),
    )
    .protect_sharp_caps();
    let error = plan(&case, &pattern, Rigid::identity(), &blank(case.stock)).unwrap_err();
    assert!(
        matches!(error.kind, pipeline::PlanErrorKind::RegionEmpty),
        "{error:?}"
    );
    let notes = pattern.notes();
    assert_eq!(notes.len(), 1);
    let SkipReason::TooShort { path_mm, end_mm } = notes[0].reason else {
        panic!("{notes:?}")
    };
    assert!((path_mm - length).abs() < 1e-9 && path_mm < 2. * end_mm);
}

#[test]
fn tight_sharp_rims_keep_the_complete_directed_circle() {
    let tilted = Rigid::from_rotation_translation(
        DQuat::from_rotation_z(40.0_f64.to_radians())
            * DQuat::from_rotation_x(25.0_f64.to_radians()),
        Vec3::new(2.0, -1.0, 0.5),
    )
    .unwrap();
    for (bore, mount) in [
        (true, Rigid::identity()),
        (false, Rigid::identity()),
        (true, tilted),
        (false, tilted),
    ] {
        let (mut case, edges, prior) = if bore {
            let (case, edges, prior) = coupons::through_hole();
            (case, edges, Some(prior))
        } else {
            let (case, edges) = coupons::boss(true);
            (case, edges, None)
        };
        case.part = coupons::sharp_round(bore);
        assert!(case.part.is_closed());
        case.tolerance_mm = 0.025;
        // Transform the blank and the drill motion with the ring.
        // A cylindrical blank keeps its exact shape in both frames.
        if let Some(prior) = prior {
            case.stock = StockShape::Cylinder {
                start: [0., 0., coupons::BASE],
                end: [0.; 3],
                radius: 3.4,
            };
            prepend(&mut case, prior);
        }
        let case = case.transformed(&mount).unwrap();
        let axis = mount.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        let point = |p| mount.apply_point(PointIn::new(p)).into_inner();
        let stock: Box<dyn StockView> = match case.operations.first() {
            Some(prior) => Box::new(commit_prefix(&case, &prior.path)),
            None => Box::new(blank(case.stock)),
        };
        let pattern = pattern(edges, Selection::default()).protect_sharp_caps();
        let (path, removal) = plan_with_authorization(&case, &pattern, mount, &*stock, true, true)
            .unwrap_or_else(|e| panic!("bore {bore}, axis {axis:?}: {e:?} {:?}", pattern.notes()));
        let radius = if bore {
            coupons::BORE_RADIUS - TIP_OFFSET - 0.15
        } else {
            coupons::RADIUS + TIP_OFFSET + 0.15
        };
        let mut length = 0.;
        let mut previous = None;
        let start = cut_moves(&path).next().unwrap().curve.start();
        for m in cut_moves(&path) {
            if let Some(end) = previous {
                assert!(m.curve.start().distance(end) < 1e-8);
            }
            previous = Some(m.curve.end());
            let Curve3::Arc {
                normal,
                from,
                center,
                ..
            } = m.curve.transformed(&mount.inverse())
            else {
                panic!("lost circle {m:?}");
            };
            assert!((normal.get() - if bore { -Vec3::Z } else { Vec3::Z }).length() < 1e-8);
            assert!(center.truncate().length() < 1e-8);
            assert!((from.z + WIDTH + TIP_OFFSET).abs() < 1e-8);
            assert!((from.truncate().length() - radius).abs() < 1e-8);
            length += m.curve.length();
        }
        assert!(
            start.distance(previous.unwrap()) < 1e-8,
            "bore {bore}, axis {axis:?}, notes {:?}",
            pattern.notes()
        );
        assert!(
            (length - std::f64::consts::TAU * radius).abs() < 1e-8,
            "bore {bore}: {length}"
        );

        // At Z -0.39, the 90 degree cutter extends 0.25 mm from its
        // centre. A protected ledge 0.20 mm from the centre on the free
        // side of the bevel is struck even though the edge is machinable.
        use chipwise_contact::{LinearMove, SweepOptions, SweepStatus, ToolPose, swept_gouge};
        let tool = case.tools[0].assembly().unwrap();
        let pose = |y| ToolPose {
            tip: point(Point3::new(radius, y, -WIDTH - TIP_OFFSET)),
            axis,
        };
        let chord = LinearMove::new(pose(-0.01), pose(0.01), &tool).unwrap();
        let x = if bore { radius + 0.20 } else { radius - 0.20 };
        let witness = Point3::new(x, 0., -0.39);
        assert!(!removal.contains(point(witness)));
        let ledge = Fixture::box_from_bounds(
            "ledge",
            witness - Point3::splat(0.01),
            witness + Point3::splat(0.01),
        )
        .unwrap();
        let ledge = ledge.mesh.transformed(&mount).unwrap();
        let mut scene = ClearanceScene::new();
        scene.add_part("rim", &case.part, 0., 0.).unwrap();
        scene.set_authorized_removal(removal);
        let status = |scene: &ClearanceScene<'_>| {
            swept_gouge(scene, &tool, &chord, SweepOptions::default())
                .unwrap()
                .status
        };
        assert!(matches!(status(&scene), SweepStatus::Clear));
        scene.add_part("protected ledge", &ledge, 0., 0.).unwrap();
        assert!(!matches!(status(&scene), SweepStatus::Clear));
        // The fixed-curve certificate reports Unknown on failure. Check
        // the actual forbidden contact independently at the midpoint.
        assert!(
            chipwise_contact::gouge(&scene, &tool, pose(0.), 0.003)
                .unwrap()
                .gouging
        );
    }
}
