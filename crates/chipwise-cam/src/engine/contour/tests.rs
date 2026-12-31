use crate::spec::OpKind;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Arc,
    time::Instant,
};

use chipwise_camcheck::{
    Case, Fixture, Operation, ToolDefinition, benchmark::enforce_plan_budget, gate,
    posted::PostedCase,
};
use chipwise_camcore::{
    chart::{Chart, ChartGeometry},
    link::LeadShape,
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, Point3, Rigid, Unit3, Vec3};
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::tcp;
use chipwise_report::{ReportInput, build_model, render_text};
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, EngagementDensity, ToolTable};
use chipwise_toolpath::{Feed, MAX_WEAR_RADIUS_MM, MoveKind, Span, ValidateOptions};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Lead, leads, profile_guides, profile_start, release_order};
use crate::{
    Job, OperationPlanningSource, Part, Planned, Planner, Setup, SetupProgram, analyse_step, chain,
    effective_tool_library,
    engine::{
        NextRegistry,
        environment::{
            ProgramGeometry, assembly, fixture_meshes, import_library, setup_mount, tool_definition,
        },
    },
};

fn boundaries(
    target: &Value,
    side: &Value,
    tolerance: f64,
) -> Result<Vec<super::Boundary>, String> {
    Ok(profile_guides(target, side, tolerance)?
        .into_iter()
        .map(|guide| guide.boundary)
        .collect())
}

const CASES: [(&str, &[u8]); 3] = [
    (
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
    ),
    (
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
    ),
];
const SPACING: f64 = 0.5;
const ENGAGEMENT_PITCH_MM: f64 = 0.25;
const ENGAGEMENT_DENSITY: EngagementDensity = EngagementDensity {
    angular_samples: 16,
    axial_step_mm: 0.25,
    path_step_mm: Some(1.25),
};
const WARM_PLAN_BUDGET_MS: f64 = 250.;

const WARM_PLAN_TRIALS: usize = 3;
const CUBE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn local_wall_levels_require_a_clear_upper_cutter_track() {
    use super::LocalWallLevels;
    use chipwise_camcore::{
        chart::PlaneChart,
        pattern::{Pattern, PatternCtx},
        pipeline::CancellationToken,
    };
    use chipwise_geom::{Aabb3, tolerance::ToleranceBudget};
    use chipwise_ops_prismatic::contour::{Compensation, Contour, Direction, Ordering};
    use chipwise_stockview::{AnalyticStock, StockBlank};
    use chipwise_toolpath::OpId;
    use chipwise_tools::{Geometry, Tool, ToolKind};
    use std::sync::Mutex;

    let assembly = ToolDefinition {
        definition: Tool {
            id: "endmill".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(4.),
                flute_length: Some(12.),
                shank_diameter: Some(4.),
                ..Default::default()
            },
            stickout: Some(15.),
            ..Default::default()
        },
        holder: None,
        tool_number: 1,
    }
    .assembly()
    .unwrap();
    let geometry = json!({"guide_profile":[[2.,1.,0.],[20.,1.,0.]],"guide_side":"inside"});
    let contour = Contour {
        boundaries: boundaries(&geometry, &Value::Null, 1e-6).unwrap(),
        top: 1.,
        floor: -12.,
        stepdown: 3.,
        radial_stock: 0.,
        direction: Direction::BothWays { climb_first: true },
        finishing: None,
        spring_pass: false,
        tabs: None,
        ordering: Ordering::ByDepth,
        compensation: Compensation::Computer,
        overlap: 0.,
    };
    let levels = LocalWallLevels {
        contour: &contour,
        wall_top: -6.,
        proven_top: Mutex::new(None),
    };
    for stock_top in [-6.2, -5.47, -2.9] {
        let blank = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-5., -5., -15.),
                max: Point3::new(25., 8., stock_top),
            }),
            0.01,
        )
        .unwrap();
        let stock = DexelStock::from_analytic(
            &blank,
            DexelSettings {
                spacing: Some(0.2),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let ctx = PatternCtx {
            chart: &PlaneChart::new(
                Rigid::from_rotation_translation(chipwise_geom::glam::DQuat::IDENTITY, Vec3::ZERO)
                    .unwrap(),
            ),
            op: &OpId("wall".into()),
            region: None,
            stock: Some(&stock),
            cutter: assembly.cutter(),
            tolerance: &ToleranceBudget::finishing(),
            depth: -12.,
            cancellation: &CancellationToken::default(),
        };
        let depths = levels
            .generate(&ctx)
            .unwrap()
            .iter()
            .map(|p| p.info().depth)
            .collect::<Vec<_>>();
        let top = *levels.proven_top.lock().unwrap();
        assert_eq!(depths.last(), Some(&-12.));
        if stock_top < -6.0 {
            assert_eq!(top, Some(-6.0));
            assert_eq!(depths, [-9., -12.]);
        } else if stock_top < -3.0 {
            let top = top.unwrap();
            assert!(
                top >= stock_top && top - stock_top <= 0.02,
                "top={top}, stock={stock_top}"
            );
            assert_eq!(depths.len(), 3);
            assert!(top - depths[0] <= contour.stepdown);
        } else {
            assert_eq!(top, None);
            assert_eq!(depths.len(), 5);
        }
    }
}

#[test]
fn side_and_travel_apply_independently_to_the_generated_open_contour_pass() {
    use chipwise_camcore::{
        chart::PlaneChart,
        pattern::{Pass, PatternCtx},
        pipeline::CancellationToken,
    };
    use chipwise_geom::{glam::DQuat, tolerance::ToleranceBudget};
    use chipwise_ops_prismatic::contour::{Compensation, Contour, Direction, Ordering};
    use chipwise_toolpath::OpId;
    use chipwise_tools::{Geometry, Tool, ToolKind};

    let assembly = ToolDefinition {
        definition: Tool {
            id: "shoulder-cutter".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(6.),
                flute_length: Some(10.),
                shank_diameter: Some(6.),
                ..Geometry::default()
            },
            stickout: Some(15.),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
    .assembly()
    .unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    for (flip, direction, starts, y) in [
        (false, Direction::Climb, [-2.; 3], 3.),
        (false, Direction::Conventional, [45.; 3], 3.),
        (true, Direction::Climb, [45.; 3], -3.),
        (true, Direction::Conventional, [-2.; 3], -3.),
        (
            false,
            Direction::BothWays { climb_first: true },
            [-2., 45., -2.],
            3.,
        ),
        (
            true,
            Direction::BothWays { climb_first: true },
            [45., -2., 45.],
            -3.,
        ),
        (
            false,
            Direction::BothWays { climb_first: false },
            [45., -2., 45.],
            3.,
        ),
    ] {
        let geometry = json!({"guide_profile":[[0.,0.,0.],[40.,0.,0.]], "guide_side":"inside",
            "closed":false,"flip_side":flip,"floor_z":-3.});
        let boundary = boundaries(&geometry, &Value::Null, 1e-6)
            .unwrap()
            .remove(0)
            .extended(2., 5., 1e-6)
            .unwrap();
        let pattern = Contour {
            boundaries: vec![boundary],
            top: 0.,
            floor: -3.,
            stepdown: 1.,
            radial_stock: 0.,
            direction,
            finishing: None,
            spring_pass: false,
            tabs: None,
            ordering: Ordering::ByLoop,
            compensation: Compensation::Computer,
            overlap: 0.,
        };
        let ctx = PatternCtx {
            chart: &chart,
            op: &OpId("shoulder".into()),
            region: None,
            stock: None,
            cutter: assembly.cutter(),
            tolerance: &ToleranceBudget::finishing(),
            depth: -3.,
            cancellation: &CancellationToken::default(),
        };
        let passes = pattern.prepare(&ctx).unwrap().passes;
        assert_eq!(passes.len(), starts.len());
        for (pass, (depth, from)) in passes.iter().zip([-1., -2., -3.].into_iter().zip(starts)) {
            let Pass::Chart { path, info, .. } = pass else {
                panic!("expected a chart pass");
            };
            let start = path.segments.first().unwrap().from();
            let end = path.segments.last().unwrap().to();
            let to = if from == -2. { 45. } else { -2. };
            for (actual, expected) in [
                (start.x, from),
                (end.x, to),
                (start.y, y),
                (end.y, y),
                (info.depth, depth),
            ] {
                assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
            }
        }
        if matches!(direction, Direction::BothWays { .. }) {
            let wear = Contour {
                compensation: Compensation::Wear,
                ..pattern
            };
            assert!(
                wear.prepare(&ctx)
                    .err()
                    .unwrap()
                    .message
                    .contains("computer compensation")
            );
        }
    }
}

#[test]
fn removing_an_anchor_edge_preserves_the_pick_and_requires_repair() {
    let pick = json!({"edge":"edge-0", "at":0.75});
    let guide = json!({"guide_edges":["edge-0", "edge-1"]});
    super::validate_guide_anchor(&pick, &guide).unwrap();
    let shortened = json!({"guide_edges":["edge-1"]});
    assert!(
        super::validate_guide_anchor(&pick, &shortened)
            .unwrap_err()
            .contains("Pick it again")
    );
    let ambiguous = json!({"regions":[guide, {"guide_edges":["edge-0","edge-2"]}]});
    assert!(super::validate_guide_anchor(&pick, &ambiguous).is_err());
}

#[test]
fn bulges_and_explicit_start_are_in_the_setup_chart() {
    let geometry = json!({
        "outer":[[0.,0.,0.],[8.,0.,1.],[8.,5.,0.],[0.,5.,1.]]
    });
    let boundary = boundaries(&geometry, &Value::Null, 0.01).unwrap().remove(0);
    let entry = json!({"start_xy_mm":[4.,0.]});
    let point = profile_start(&Value::Null, &entry, &edge_part(), |point| point)
        .unwrap()
        .unwrap();
    let boundary = boundary.with_start_near(point, 0.01).unwrap();
    assert_eq!(boundary.contour.segments()[0].from(), point);
    assert!(boundary.contour.to_bulges().iter().any(|v| v[2] != 0.));
}

#[test]
fn an_open_chain_extends_by_one_distance_or_by_one_for_each_end() {
    use super::tangential_extensions as read;
    assert_eq!(read(&json!({})).unwrap(), (0.0, 0.0));
    assert_eq!(
        read(&json!({"tangential_extension_mm": 3.0})).unwrap(),
        (3.0, 3.0)
    );
    // The end's own distance counts only once it is asked for.
    let both = json!({"tangential_extension_mm": 3.0, "tangential_end_extension_mm": 1.0});
    assert_eq!(read(&both).unwrap(), (3.0, 3.0));
    let mut separate = both.clone();
    separate["tangential_end_different"] = json!(true);
    assert_eq!(read(&separate).unwrap(), (3.0, 1.0));
    assert_eq!(
        read(&json!({"tangential_extension_mm": 3.0, "tangential_end_different": true})).unwrap(),
        (3.0, 0.0)
    );
    assert!(read(&json!({"tangential_extension_mm": -1.0})).is_err());

    // The extension reaches the open guide and leaves a loop alone.
    let geometry = json!({"regions":[
        {"guide_profile":[[0.,0.,0.],[8.,0.,0.]], "closed":false, "guide_side":"outside"},
        {"outer":[[0.,10.,0.],[8.,10.,0.],[8.,15.,0.],[0.,15.,0.]]},
    ]});
    let [open, closed] = boundaries(&geometry, &Value::Null, 0.01)
        .unwrap()
        .try_into()
        .unwrap();
    let extended = open.extended(3.0, 1.0, 1e-4).unwrap();
    let ends = extended.contour.segments();
    assert_eq!(ends[0].from().x, -3.0);
    assert_eq!(ends[ends.len() - 1].to().x, 9.0);
    assert_eq!(closed.clone().extended(3.0, 1.0, 1e-4).unwrap(), closed);
}

#[test]
fn a_composed_lead_is_offered_again_with_a_vertical_arc() {
    use chipwise_camcore::link::LeadStyle;
    let shape = LeadShape {
        radius: 2.0,
        sweep: std::f64::consts::FRAC_PI_2,
        line_length: 3.0,
        perpendicular: false,
        vertical_radius: 0.0,
    };
    let mut styles = vec![LeadStyle::Shape(shape), LeadStyle::None];
    assert!(super::with_vertical_arc(&mut styles));
    // The lead as set comes first; the lifted one is as high as it is long.
    assert_eq!(styles[0], LeadStyle::Shape(shape));
    assert_eq!(
        styles[1],
        LeadStyle::Shape(LeadShape {
            vertical_radius: 3.0,
            ..shape
        })
    );
    assert_eq!(styles[2], LeadStyle::None);
    // A lead that already has its vertical arc, or none at all, is left.
    let mut lifted = vec![styles[1]];
    assert!(!super::with_vertical_arc(&mut lifted));
    assert_eq!(lifted.len(), 1);
    let mut none = vec![LeadStyle::None];
    assert!(!super::with_vertical_arc(&mut none));
}

/// A part with one L-shaped edge, 8 mm along X then 4 mm along Y.
fn edge_part() -> Part {
    Part {
        model: None,
        sha256: String::new(),
        bbox: crate::Bounds {
            min: [0.; 3],
            max: [8., 4., 0.],
        },
        analysis: json!({}),
        mesh: json!({"edges":[[0.,0.,0., 8.,0.,0., 8.,4.,0.]]}),
    }
}

// A start picked on an edge is read off the part each time, in the setup
// chart, so it follows the model. An edge the part no longer has is said.
#[test]
fn a_start_picked_on_an_edge_follows_the_part() {
    use chipwise_geom::Point2;

    let start = |pick: Value, part: &Part, shift: f64| {
        profile_start(&json!({"start_point": pick}), &Value::Null, part, |point| {
            point + Vec3::new(shift, 0.0, 0.0)
        })
    };
    let part = edge_part();
    // Half-way along 12 mm of edge is 6 mm along its first, 8 mm leg.
    let half = start(json!({"edge": 0, "at": 0.5}), &part, 0.0);
    assert_eq!(half.unwrap(), Some(Point2::new(6.0, 0.0)));
    // The workbench's edge name, three quarters along, in a shifted setup.
    let late = start(json!({"edge": "edge-0", "at": 0.75}), &part, 10.0);
    assert_eq!(late.unwrap(), Some(Point2::new(18.0, 1.0)));
    // The same pick on a changed part moves with its edge.
    let mut longer = edge_part();
    longer.mesh = json!({"edges":[[0.,0.,0., 16.,0.,0., 16.,8.,0.]]});
    let moved = start(json!({"edge": 0, "at": 0.5}), &longer, 0.0);
    assert_eq!(moved.unwrap(), Some(Point2::new(12.0, 0.0)));
    // An absent edge, by index or by workbench name, is refused without its
    // native number.
    for edge in [json!(3), json!("edge-41")] {
        assert_eq!(
            start(json!({"edge": edge, "at": 0.5}), &part, 0.0).unwrap_err(),
            "The start point's edge is no longer in the part. Pick it again."
        );
    }
    assert_eq!(
        start(json!({"edge": 0, "at": 1.5}), &part, 0.0).unwrap_err(),
        "The picked start point must be between the ends of its edge"
    );
}

#[test]
fn profile_leads_default_to_a_cutter_sized_arc_and_a_straight_lead_under_wear() {
    let arc = |radius| {
        Lead::Shape(LeadShape {
            radius,
            sweep: std::f64::consts::FRAC_PI_2,
            line_length: 0.0,
            perpendicular: false,
            vertical_radius: 0.0,
        })
    };
    // A 6 mm cutter leads in on a 1.5 mm arc, a 12 mm cutter on the 2 mm cap.
    assert_eq!(
        leads(&json!({}), Some(6.0), false).unwrap(),
        (arc(1.5), arc(1.5), 0.0)
    );
    assert_eq!(leads(&json!({}), Some(12.0), false).unwrap().0, arc(2.0));
    assert_eq!(
        leads(&json!({"lead_in_radius_mm": 0.}), Some(6.0), false).unwrap(),
        (Lead::None, Lead::None, 0.0)
    );
    assert_eq!(
        leads(&json!({}), None, true).unwrap(),
        (Lead::Line(2.0), Lead::Line(2.0), 0.0)
    );
    // An overlap alone leaves the wear default in place.
    assert_eq!(
        leads(&json!({"lead_overlap_mm": 1.0}), None, true).unwrap(),
        (Lead::Line(2.0), Lead::Line(2.0), 1.0)
    );
    // A lead the user set is kept under wear, where the linker judges it.
    assert_eq!(
        leads(&json!({"lead_in_radius_mm": 3.}), Some(6.0), true)
            .unwrap()
            .0,
        arc(3.0)
    );
}

#[test]
fn bottom_setup_profiles_along_its_mounted_axis() {
    let part = analyse_step(CUBE).unwrap();
    let job = Job {
        setups: vec![Setup {
            id: "bottom".into(),
            axes: crate::SetupAxes::facing("bottom").unwrap(),
            fixture_program: true,
            ..Setup::default()
        }],
        ..Job::default()
    };
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let [program] = planned.programs.as_slice() else {
        panic!("expected a single bottom setup");
    };
    let profile = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.kind == OpKind::OutsideProfile)
        .expect("bottom profile operation");
    let Some(path) = program
        .toolpaths
        .iter()
        .find(|path| path.op.0 == profile.id)
    else {
        panic!("missing bottom profile: {:?}", planned.operation_outcomes);
    };
    let mut axes = path.spans.iter().filter_map(|span| match span {
        Span::ConstantAxis { axis, moves } if moves.iter().any(|m| m.kind == MoveKind::Cut) => {
            Some(axis)
        }
        _ => None,
    });
    assert_eq!(axes.next(), Some(&Unit3::NEG_Z));
    assert!(axes.all(|axis| *axis == Unit3::NEG_Z));

    // Full approaches and withdrawals use the higher of automatic clearance
    // and the requested level. A clearance edit must neither shrink the
    // automatic margin nor add the requested offset to it.
    let origin = planned.plan["setups"][0]["origin_model"][2]
        .as_f64()
        .unwrap();
    let stock_top = planned.plan["setups"][0]["stock"]["max"][2]
        .as_f64()
        .unwrap();
    let automatic = origin - path.bounds().min.z;
    assert!(automatic > stock_top + 1.);
    for offset in [1., automatic - stock_top, automatic - stock_top + 6.] {
        let mut edited = planned.job.clone();
        let op = edited
            .operations
            .iter_mut()
            .find(|op| op.id == profile.id)
            .unwrap();
        op.overrides.insert(
            "heights".into(),
            json!({"clearance": {"from": "stockTop", "offset": offset}}),
        );
        let result = Planner::default().plan_preview(&part, edited).unwrap();
        let path = result.programs[0]
            .toolpaths
            .iter()
            .find(|path| path.op.0 == profile.id)
            .unwrap_or_else(|| panic!("{:?}", result.operation_outcomes));
        for tip in [path.start_pose().unwrap().tip, path.end_pose().unwrap().tip] {
            let z = origin - tip.z;
            assert!(
                (z - automatic.max(stock_top + offset)).abs() < 1e-6,
                "{offset}: {z}"
            );
        }
    }
}

#[test]
fn indexed_contour_refuses_wear_before_planning_motion() {
    let part = analyse_step(CUBE).unwrap();
    let job = serde_json::from_value(json!({
        "machine":"xyza-table",
        "workholding":"none",
        "setups":[{"id":"top"}],
        "operations":[{
            "id":"5398e9d8-8381-4ff9-9f6e-8cbf390cfa96",
            "setup":"top",
            "kind":"outside_profile",
            "orientation":{"kind":"rotary","a":37.},
            "overrides":{"compensation":"wear"},
            "geometry":{"floor_z":0.}
        }]
    }))
    .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.id == "5398e9d8-8381-4ff9-9f6e-8cbf390cfa96")
        .unwrap();
    assert_eq!(operation.status.as_deref(), Some("refused"));
    assert!(
        operation
            .reason
            .as_deref()
            .unwrap()
            .contains("requires a rotated work plane")
    );
    assert!(
        planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .all(|path| path.op.0 != operation.id)
    );
}

fn outline_and_preparation_ids(plan: &Value) -> BTreeSet<&str> {
    plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .filter(|target| {
            target["kind"] == OpKind::OutsideProfile
                && matches!(
                    target["target_key"].as_str(),
                    Some("outside" | "prepare-outside-wall")
                )
                && target.get("wall_bands").is_none()
        })
        .map(|target| target["id"].as_str().unwrap())
        .collect()
}

#[test]
#[ignore = "STEP sample import and full posted contour replay"]
fn samples_profile_through_the_app() {
    let directory = std::env::var_os("CHIPWISE_CONTOUR_SAMPLE_OUT");
    let mut evidence = Vec::new();
    let mut budget_failures = Vec::new();
    for (name, step) in CASES {
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        let job = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        let empty = NextRegistry::default();
        let mut baseline = planner
            .plan_preview_with_registry(&part, job, &empty)
            .unwrap();
        baseline.job.step.filename = format!("{name}.step");
        let scopes = outline_and_preparation_ids(&baseline.plan);
        let mut total = 0;
        for operation in &mut baseline.job.operations {
            operation.enabled = scopes.contains(operation.id.as_str());
            total += usize::from(operation.enabled);
        }
        assert!(total > 0, "{name} has no resolved exterior profile");
        let recognized = planner
            .plan_preview_with_registry(&part, baseline.job.clone(), &empty)
            .unwrap()
            .setup_geometry;

        let cold_job = baseline.job.clone();
        eprintln!("{name}: cold plan");
        let started = Instant::now();
        let cold = Planner::default().plan_preview(&part, cold_job).unwrap();
        let cold_ms = elapsed_ms(started);
        assert_regenerated(&cold, total);
        let canonical = serde_json::to_vec(&cold.programs).unwrap();

        // Keep recognition warm and require the full contour strategy on
        // every trial. The fastest trial filters out scheduling noise from a busy host.
        let mut warm_trials = [0.; WARM_PLAN_TRIALS];
        let mut planned = None;
        for (trial, elapsed) in warm_trials.iter_mut().enumerate() {
            planner.operations = Default::default();
            let job = baseline.job.clone();
            eprintln!("{name}: warm plan {}", trial + 1);
            let started = Instant::now();
            let warm = planner.plan_preview(&part, job).unwrap();
            *elapsed = elapsed_ms(started);
            assert_regenerated(&warm, total);
            assert!(
                Arc::ptr_eq(&recognized, &warm.setup_geometry),
                "{name}: warm plan reran target recognition"
            );
            assert_eq!(
                serde_json::to_vec(&warm.programs).unwrap(),
                canonical,
                "{name}: cold and warm programs differ"
            );
            planned = Some(warm);
        }
        let planned = planned.unwrap();
        let warm_ms = warm_trials.into_iter().fold(f64::INFINITY, f64::min);
        eprintln!("{name}: {cold_ms:.3} ms cold, {warm_ms:.3} ms warm ({warm_trials:?})");
        if warm_ms > WARM_PLAN_BUDGET_MS {
            budget_failures.push(format!("{name}: {warm_ms:.3} ms"));
        }
        assert!(
            planned.export.eligible,
            "{name}: {:?}",
            planned.export.blocking_reasons
        );
        assert_eq!(
            planned
                .programs
                .iter()
                .map(|p| p.toolpaths.len())
                .sum::<usize>(),
            total,
            "{name}: {:?}",
            planned.operation_outcomes
        );
        for program in planned.programs.iter().filter(|p| !p.toolpaths.is_empty()) {
            evidence.push(replay_program(
                name,
                &part,
                &planned,
                program,
                cold_ms,
                warm_ms,
                warm_trials,
            ));
        }
        if let Some(directory) = &directory {
            save_workbench_job(Path::new(directory), name, &part, &planned);
        }
    }
    if let Some(directory) = directory {
        fs::write(
            Path::new(&directory).join("workbench-samples.json"),
            serde_json::to_vec_pretty(&json!({"schema_version":3,"samples":evidence})).unwrap(),
        )
        .unwrap();
    }
    if !budget_failures.is_empty() {
        eprintln!("warm contour plans exceeded {WARM_PLAN_BUDGET_MS} ms: {budget_failures:?}");
        assert!(!enforce_plan_budget(), "{budget_failures:?}");
    }
}

#[test]
fn bracket_wear_profiles_through_the_app() {
    let (name, step) = CASES[0];
    let part = analyse_step(step).unwrap();
    let mut planner = Planner::default();
    let job = Job {
        setups: vec![Setup {
            fixture_program: true,
            ..Default::default()
        }],
        ..Job::default()
    };
    let registry = NextRegistry::default();
    let baseline = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let scopes = outline_and_preparation_ids(&baseline.plan);
    let mut job = baseline.job;
    let mut profiles = Vec::new();
    for operation in &mut job.operations {
        operation.enabled = scopes.contains(operation.id.as_str());
        if operation.enabled {
            operation
                .overrides
                .insert("compensation".into(), json!("wear"));
            profiles.push(operation.id.clone());
        }
    }
    assert!(!profiles.is_empty());
    let recognized = planner
        .plan_preview_with_registry(&part, job.clone(), &registry)
        .unwrap()
        .setup_geometry;
    let started = Instant::now();
    let cold = Planner::default().plan_preview(&part, job.clone()).unwrap();
    let cold_ms = elapsed_ms(started);
    assert!(cold.export.eligible, "{:?}", cold.export.blocking_reasons);
    let mut warm_trials = [0.; WARM_PLAN_TRIALS];
    let mut planned = cold;
    for elapsed in &mut warm_trials {
        planner.operations = Default::default();
        let started = Instant::now();
        planned = planner.plan_preview(&part, job.clone()).unwrap();
        *elapsed = elapsed_ms(started);
        assert!(
            planned.export.eligible,
            "{:?}",
            planned.export.blocking_reasons
        );
        assert_regenerated(&planned, profiles.len());
        assert!(Arc::ptr_eq(&recognized, &planned.setup_geometry));
    }
    let warm_ms = warm_trials.into_iter().fold(f64::INFINITY, f64::min);
    eprintln!("bracket wear: {cold_ms:.3} ms cold, {warm_ms:.3} ms warm ({warm_trials:?})");
    if warm_ms >= WARM_PLAN_BUDGET_MS {
        eprintln!("bracket wear: warm plan exceeded {WARM_PLAN_BUDGET_MS} ms");
        assert!(!enforce_plan_budget(), "warm plan {warm_ms:.3} ms");
    }
    for id in &profiles {
        assert!(
            planned.readiness["notes"]
                .as_array()
                .unwrap()
                .contains(&json!(format!(
                    "{id}: Uses controller wear compensation (G41/G42)."
                )))
        );
    }
    for program in planned.programs.iter().filter(|p| !p.toolpaths.is_empty()) {
        assert!(
            program
                .toolpaths
                .iter()
                .all(|path| path.uses_wear_compensation())
        );
        let report = replay_program(
            name,
            &part,
            &planned,
            program,
            cold_ms,
            warm_ms,
            warm_trials,
        );
        eprintln!("bracket wear replay: {report}");
    }
}

fn assert_regenerated(plan: &Planned, total: usize) {
    let sources: Vec<_> = plan
        .operation_outcomes
        .iter()
        .filter_map(|outcome| outcome.planning.map(|planning| planning.source))
        .collect();
    assert_eq!(sources, vec![OperationPlanningSource::Planned; total]);
}

fn elapsed_ms(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1_000_000.).round() / 1000.
}

fn replay_program(
    name: &str,
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    cold_ms: f64,
    warm_ms: f64,
    warm_trials: [f64; WARM_PLAN_TRIALS],
) -> Value {
    let resolved = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == program.setup)
        .unwrap();
    let env = ProgramGeometry::new(part, &planned.job).unwrap();
    let library = import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let mut setup = setup_mount(resolved).unwrap();
    let mut tools = BTreeMap::new();
    let mut assignments = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut expected_arcs = 0;
    let mut cut_move_count = 0;
    let mut point_count = 0;
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("contour/{name}/{}", program.setup),
        name,
        env.part.clone(),
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    let ids: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    let fixtures = fixture_meshes(resolved, &ids).unwrap();
    case.fixtures = fixtures
        .iter()
        .map(|fixture| Fixture {
            name: fixture.name.clone(),
            mesh: fixture.mesh.clone(),
        })
        .collect();
    let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
    let scene = chain::clearance_scene(&env.part, &fixtures, 0.).unwrap();
    let mut resolved_targets = Vec::new();
    for path in &program.toolpaths {
        let operation = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let target = resolved["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["id"] == operation.id)
            .unwrap();
        let floor = operation.params["floor_z_mm"]["value"].as_f64().unwrap();
        let chart = chart_for_setup(resolved);
        let cuts = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|movement| movement.kind == MoveKind::Cut)
            .collect::<Vec<_>>();
        let floor_reached = cuts
            .iter()
            .flat_map(|m| [m.curve.start(), m.curve.end()])
            .map(|p| {
                let m = setup.work_from_part;
                Vec3::new(m[8], m[9], m[10]).dot(p) + m[11]
            })
            .min_by(f64::total_cmp)
            .unwrap();
        assert!(
            (floor_reached - floor).abs() <= 1e-8,
            "{name} {operation:?}"
        );
        let readouts = operation.readouts["contourPasses"].as_object().unwrap();
        let mut reported_feeds = readouts
            .values()
            .map(|class| {
                assert!(class["stepdownMm"].as_f64().unwrap() > 0.0);
                class["feedMmMin"].as_f64().unwrap()
            })
            .collect::<Vec<_>>();
        let mut cutting_feeds = cuts
            .iter()
            .map(|m| match m.feed {
                Feed::PerMinute(feed) => feed,
                other => panic!("{name}: unexpected cutting feed {other:?}"),
            })
            .collect::<Vec<_>>();
        for rates in [&mut reported_feeds, &mut cutting_feeds] {
            rates.sort_by(f64::total_cmp);
            rates.dedup();
        }
        assert_eq!(reported_feeds, cutting_feeds, "{name}: inspector feeds");
        let target_has_arcs = boundaries(target, &Value::Null, env.tolerance.total())
            .unwrap()
            .iter()
            .flat_map(|b| b.contour.to_bulges())
            .any(|v| v[2] != 0.);
        let canonical_arcs = cuts
            .iter()
            .filter(|m| matches!(m.curve, Curve3::Arc { .. }))
            .count();
        assert!(
            !target_has_arcs || canonical_arcs > 0,
            "{name} lost boundary arcs"
        );
        expected_arcs += canonical_arcs;
        cut_move_count += cuts.len();
        point_count += path
            .spans
            .iter()
            .map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.len() + 1,
                Span::Simultaneous { samples, .. } => samples.len(),
                Span::Cycle { holes, .. } => holes.len(),
                Span::Spline { .. } | Span::Reposition { .. } => 2,
                Span::Event(_) => 0,
            })
            .sum::<usize>();
        let tool = tool_definition(&library, operation, &path.tool.0).unwrap();
        let assembly = assembly(&library, &tool).unwrap();
        path.validate(&ValidateOptions {
            budget: env.tolerance,
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        })
        .unwrap();
        let number = tool.number.unwrap();
        if let Some(gauge) = tool.assembly_gauge_length(library.holder_for(&tool)) {
            setup.gauge_lengths.insert(tool.id.clone(), gauge);
        }
        assignments.insert(
            tool.id.clone(),
            tcp::ToolAssignment {
                number,
                length_register: number,
                comment: Some(tool.name.clone()),
            },
        );
        if !tools.contains_key(&tool.id) {
            case.tools.push(ToolDefinition {
                holder: library.holder_for(&tool).cloned(),
                definition: tool.clone(),
                tool_number: number,
            });
        }
        tools.insert(tool.id.clone(), assembly);
        names.insert(operation.id.clone(), operation.name.clone());
        case.operations.push(Operation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![],
        });
        resolved_targets.push((target, chart, floor));
    }
    let lower_tools = tools
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                chain::LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect();
    let lowering = chain::lower(
        chain::LowerInput {
            paths: &program.toolpaths,
            machine: &env.machine,
            setup: &setup,
            tolerance: env.tolerance,
            scene: &scene,
            stock: &env.stock,
            remember: None,
            tools: &lower_tools,
        },
        &LowerControl {
            cancel: None,
            progress: None,
        },
    )
    .unwrap();
    let posted = chain::post(
        &lowering,
        chain::PostInput {
            dialect: tcp::lookup("linuxcnc-tcp").unwrap().as_ref(),
            options: &tcp::Options::default(),
            assignments: &assignments,
            operation_names: &names,
            work_offset: serde_json::from_value(json!(program.work_offset)).unwrap(),
            header_comments: &[],
        },
    )
    .unwrap();
    assert!(
        posted.checks.arcs >= expected_arcs,
        "{name} lost posted arcs"
    );
    assert_eq!(
        posted
            .text
            .lines()
            .filter(|line| {
                line.split_whitespace()
                    .any(|word| matches!(word, "G2" | "G3"))
            })
            .count(),
        posted.checks.arcs,
    );
    assert!(posted.text.contains("M3"));
    if program
        .toolpaths
        .iter()
        .any(|path| path.uses_wear_compensation())
    {
        assert!(!posted.wear_registers.is_empty());
        for register in &posted.wear_registers {
            assert!(
                posted.text.contains(&format!("G41 D{register}"))
                    || posted.text.contains(&format!("G42 D{register}"))
            );
        }
        assert!(posted.text.contains("G40"));
    }
    assert_setup_sheet(name, program, &posted, &names);

    let (engagement_mm, full_width_depth_mm, engagement_by_operation) =
        replay_engagement(name, planned, program, &env, &tools);
    let post = PostedCase::from_program(
        lowering.machine,
        setup,
        lowering.lowered,
        posted,
        tools
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach()))
            .collect(),
    )
    .unwrap();
    let replay = post.replay(&case, SPACING).unwrap();
    let metrics = replay.measure(&case, SPACING).unwrap();
    let gates = gate::standard_gates(&case, &metrics);
    for gate in &gates {
        assert!(gate.pass, "{name}: {gate:?}");
    }
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
    assert!(metrics.removed_volume_mm3 > 0.);
    let deviation_limit = case.tolerance_mm + 2. * SPACING;
    let mut wall_max = 0_f64;
    let mut floor_max = 0_f64;
    let mut probes = 0;
    for (target, chart, floor) in resolved_targets {
        let wall_depth = floor + 2. * SPACING;
        let axis = chart
            .nominal_axis(chipwise_geom::Point2::ZERO, wall_depth)
            .unwrap();
        for boundary in boundaries(target, &Value::Null, env.tolerance.total()).unwrap() {
            for segment in boundary.contour.segments() {
                let point = segment.point_at(0.5);
                let tangent = segment.tangent_at(0.5).unwrap();
                let wall = chart.lift(point, wall_depth).unwrap().point;
                let travel = chart
                    .lift_tangent(point, wall_depth, tangent)
                    .unwrap()
                    .get();
                let left = axis.get().cross(travel);
                let outward = Unit3::new(if boundary.contour.is_ccw() {
                    -left
                } else {
                    left
                })
                .unwrap();
                if segment.length() <= 2. * SPACING {
                    continue;
                }
                let floor_probe =
                    chart.lift(point, floor).unwrap().point + outward.get() * (2. * SPACING);
                let bounds_contain =
                    |p: Point3| (0..3).all(|i| stock.min[i] <= p[i] && p[i] <= stock.max[i]);
                if !bounds_contain(floor_probe) {
                    continue;
                }
                let wall_error = gate::signed_thickness(&replay.sweep.simulation, wall, outward)
                    .unwrap()
                    .unwrap_or(f64::INFINITY)
                    .abs();
                let floor_error =
                    gate::signed_thickness(&replay.sweep.simulation, floor_probe, axis)
                        .unwrap()
                        .unwrap_or(f64::INFINITY)
                        .abs();
                wall_max = wall_max.max(wall_error);
                floor_max = floor_max.max(floor_error);
                probes += 1;
            }
        }
    }
    eprintln!(
        "{name}/{}: {cut_move_count} cut moves, {} arcs, {} bytes, gouge {:.5} mm, wall {wall_max:.5} mm, floor {floor_max:.5} mm ({probes} probes, limit {deviation_limit:.3} mm), {} collisions",
        program.setup,
        post.program.checks.arcs,
        post.program.text.len(),
        metrics.gouge_max_mm,
        metrics.collisions.len(),
    );
    assert!(probes > 0, "{name}: no target wall or floor probes");
    assert!(wall_max <= deviation_limit, "{name}: wall error {wall_max}");
    assert!(
        floor_max <= deviation_limit,
        "{name}: floor error {floor_max}"
    );
    json!({
        "case_id":case.id,
        "setup":program.setup,
        "cold_plan_ms":cold_ms,
        "warm_plan_ms":warm_ms,
        "warm_trials_ms":warm_trials,
        "warm_budget_ms":WARM_PLAN_BUDGET_MS,
        "spacing_mm":SPACING,
        "tolerance_mm":case.tolerance_mm,
        "deviation_limit_mm":deviation_limit,
        "point_count":point_count,
        "canonical_sha256":format!("{:x}", Sha256::digest(serde_json::to_vec(&program.toolpaths[..]).unwrap())),
        "cut_move_count":cut_move_count,
        "sweep_move_count":metrics.sweep_move_count,
        "posted_arcs":post.program.checks.arcs,
        "posted_bytes":post.program.text.len(),
        "posted_sha256":format!("{:x}", Sha256::digest(post.program.text.as_bytes())),
        "cycle_time_s":post.lowered.total_time_s,
        "engagement_pitch_mm":ENGAGEMENT_PITCH_MM,
        "engagement_angular_samples":ENGAGEMENT_DENSITY.angular_samples,
        "engagement_axial_step_mm":ENGAGEMENT_DENSITY.axial_step_mm,
        "engagement_path_step_mm":ENGAGEMENT_DENSITY.path_step_mm,
        "max_radial_engagement_mm":engagement_mm,
        "max_full_width_depth_mm":full_width_depth_mm,
        "engagement_by_operation":engagement_by_operation,
        "gouge_max_mm":metrics.gouge_max_mm,
        "gouge_volume_mm3":metrics.gouge_volume_mm3,
        "removed_volume_mm3":metrics.removed_volume_mm3,
        "collision_count":metrics.collisions.len(),
        "wall_max_abs_mm":wall_max,
        "floor_max_abs_mm":floor_max,
        "wall_and_floor_probes":probes,
        "gates":gates,
    })
}

fn replay_engagement(
    name: &str,
    planned: &Planned,
    program: &SetupProgram,
    env: &ProgramGeometry,
    assemblies: &BTreeMap<String, chipwise_cutter::Assembly>,
) -> (f64, f64, Vec<Value>) {
    let mut stock = DexelStock::from_analytic(
        &env.stock,
        DexelSettings {
            spacing: Some(ENGAGEMENT_PITCH_MM),
            finish_tolerance: env.tolerance.total(),
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    let mut max_radial = 0.0_f64;
    let mut max_full_width_depth = 0.0_f64;
    let mut reports = Vec::new();
    for path in &program.toolpaths {
        let operation = planned
            .job
            .operations
            .iter()
            .find(|operation| operation.id == path.op.0)
            .unwrap();
        let cutting = operation.calculated.as_ref().unwrap();
        let slotting_stepdown = cutting["slotting_stepdown_mm"].as_f64().unwrap();
        let limit = slotting_stepdown + ENGAGEMENT_DENSITY.axial_step_mm / 2.0;
        let assembly = &assemblies[&path.tool.0];
        let diameter = assembly.cutter().profile().max_radius() * 2.0;
        let full_width = diameter - env.tolerance.total();
        tools.insert(path.tool.clone(), assembly.clone());
        let (next, samples) = stock
            .commit_with_engagement(
                path,
                &tools,
                CommitOptions {
                    budget: env.tolerance,
                    ..CommitOptions::default()
                },
                ENGAGEMENT_DENSITY,
            )
            .unwrap();
        stock = next;
        let mut radial = 0.0_f64;
        let mut depth = 0.0_f64;
        for sample in &samples {
            if sample.engagement.ae_mm.is_none() {
                continue;
            }
            for band in &sample.engagement.bands {
                if band.axial_mm[0] == band.axial_mm[1] {
                    continue;
                }
                let angle = band
                    .angles
                    .iter()
                    .map(|interval| interval.end_rad - interval.start_rad)
                    .sum::<f64>()
                    .min(std::f64::consts::PI);
                let ae = band.radius_mm * (1.0 - angle.cos());
                radial = radial.max(ae);
                if ae >= full_width {
                    depth = depth.max(band.axial_mm[1]);
                    assert!(
                        band.axial_mm[1] <= limit,
                        "{name}: full-width engagement {ae:.3} mm at {} extends to {:.3} mm (slotting limit {slotting_stepdown:.3} mm)",
                        sample.pose.tip,
                        band.axial_mm[1]
                    );
                }
            }
        }
        eprintln!(
            "{name}/{}: maximum radial engagement {radial:.3} mm, maximum full-width depth {depth:.3} mm (slotting limit {slotting_stepdown:.3} mm)",
            operation.id,
        );
        max_radial = max_radial.max(radial);
        max_full_width_depth = max_full_width_depth.max(depth);
        reports.push(json!({
            "operation": operation.id,
            "sample_count": samples.len(),
            "radial_mm": radial,
            "full_width_depth_mm": depth,
            "slotting_stepdown_mm": slotting_stepdown,
            "pass_readouts": operation.readouts["contourPasses"],
        }));
    }
    (max_radial, max_full_width_depth, reports)
}

fn chart_for_setup(resolved: &Value) -> chipwise_camcore::chart::PlaneChart {
    let mount = setup_mount(resolved).unwrap();
    let origin: [f64; 3] = serde_json::from_value(resolved["origin_model"].clone()).unwrap();
    let [x, y] = [0, 4].map(|i| {
        let rows = &mount.work_from_part;
        Unit3::new(Vec3::new(rows[i], rows[i + 1], rows[i + 2])).unwrap()
    });
    chipwise_camcore::chart::PlaneChart::new(
        Rigid::from_axes(Point3::from_array(origin), x, y, 1e-9).unwrap(),
    )
}

fn assert_setup_sheet(
    name: &str,
    program: &SetupProgram,
    posted: &tcp::Posted,
    names: &BTreeMap<String, String>,
) {
    let file = format!("{name}-{}.ngc", program.setup);
    let mut ops = Vec::new();
    let mut sections = Vec::new();
    for (i, path) in program.toolpaths.iter().enumerate() {
        let name = &names[&path.op.0];
        ops.push(json!({"id":path.op.0,"name":name,"kind":"contour","n":i+1,"status":"planned"}));
        let mut lines = posted
            .move_lines
            .iter()
            .filter(|m| m.operation == i)
            .filter_map(|m| m.lines);
        let first = lines.next().unwrap();
        let last = lines.next_back().unwrap_or(first);
        sections.push(json!({
            "op":path.op.0,"setup":program.setup,"file":file,
            "startLine":first.first,"endLine":last.last,
        }));
    }
    let input: ReportInput = serde_json::from_value(json!({
        "job":{"rev":1,"file":{"name":format!("{name}.step")},"setups":[{"id":program.setup,"wcs":program.work_offset,"ops":ops}]},
        "post":{"rev":1,"files":[{"name":file,"setup":program.setup}],"sections":sections,
            "cutterWear":{"registers":posted.wear_registers,"maxDiameterMm":2.0 * MAX_WEAR_RADIUS_MM}},
        "programs":{file:posted.text},
    })).unwrap();
    let sheet = build_model(&input);
    assert_eq!(sheet.total_ops, program.toolpaths.len());
    let text = render_text(&sheet);
    for name in names.values() {
        assert!(text.contains(name), "{text}");
    }
    for register in &posted.wear_registers {
        assert!(text.contains(&format!("D{register} wear")), "{text}");
        assert!(
            text.contains("twice the signed radial correction"),
            "{text}"
        );
        assert!(text.contains("Enter 0 for the nominal path"), "{text}");
    }
}

fn save_workbench_job(directory: &Path, name: &str, part: &Part, plan: &Planned) {
    fs::create_dir_all(directory).unwrap();
    let job = &plan.job;
    let setup = &plan.plan["setups"][0];
    let stock = job.stock.bounds(part.bbox).unwrap();
    let draft = json!({
        "format":"chipwise-workbench", "version":1, "sample":name,
        "file":{"name":job.step.filename,"sha256":part.sha256},
        "job":{
            "engine":job,
            "settings":{
                "material":job.material,"machine":{"profileId":job.machine},
                "post":job.postprocessor,"coolant":job.coolant,"wcs":setup["work_offset"],
                "origin":{"custom":setup["origin_model"]},
                "stock":{"kind":"bounds","min":stock.min,"max":stock.max},
                "workholding":job.effective_workholding(job.setups.first()),
                "prefs":job.prefs,"tools":job.tools,
                "simulation":{"tolerance":job.finish_tolerance_mm},
            },
            "fixtures":{"items":[]},
        },
    });
    fs::write(
        directory.join(format!("{name}-contour.chipwise.json")),
        serde_json::to_vec_pretty(&draft).unwrap(),
    )
    .unwrap();
}

#[test]
fn contour_parameter_errors() {
    super::super::trace::params_tests::assert_param_errors(
        &super::Planner,
        &json!({"outer": [[0., 0., 0.], [8., 0., 0.], [8., 5., 0.], [0., 5., 0.]]}),
        &json!({
            "params": {"floor_z_mm": {"value": 0.}},
            "calculated": {
                "stepdown_mm": 1., "stepover_mm": 1., "feed_mm_min": 100.,
                "plunge_mm_min": 50., "spindle_rpm": 1000.,
                "roughing_spindle_rpm": 1000., "slotting_spindle_rpm": 1000.,
                "roughing_feed_mm_min": 100., "roughing_stepover_mm": 1.,
                "roughing_stepdown_mm": 1., "slotting_stepdown_mm": 1.,
                "slotting_feed_mm_min": 100.
            }
        }),
        &[
            (
                json!({"params": {"floor_z_mm": {"value": "bad"}}, "overrides": {"floor_z_mm": 0.}}),
                "test-op (Contour setup): Depth limit Z must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"params": {"floor_z_mm": {"value": -1.}}}),
                "test-op (Contour setup): The contour floor is below the allowed stock breakthrough at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"breakthrough_mm": "bad"}}),
                "test-op (Contour setup): breakthrough must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"breakthrough_mm": -1.}}),
                "test-op (Contour setup): breakthrough must be nonnegative at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"breakthrough_mm": 1., "floor_z_mm": 0.}}),
                "test-op (Contour setup): Choose either Breakthrough or an explicit bottom height at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"bottom_allowance_mm": "bad"}}),
                "test-op (Contour setup): floor stock to leave must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"bottom_allowance_mm": -1.}}),
                "test-op (Contour setup): floor stock to leave must be nonnegative at [0, 0, 0] mm",
            ),
            (
                json!({
                    "overrides": {"cut_direction": "bad"},
                    "params": {"cut_direction": {"value": "climb"}}
                }),
                "test-op (Contour setup): Choose climb or conventional for cut direction at [0, 0, 0] mm",
            ),
            (
                json!({"params": {"cut_direction": {"value": "bad"}}}),
                "test-op (Contour setup): Choose climb or conventional for cut direction at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"compensation": "bad"}}),
                "test-op (Contour setup): Choose computer or wear compensation at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"containment": false}}),
                "test-op (Contour setup): Contour containment requires the shared Selection API at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"start_point": "bad"}}),
                "test-op (Contour setup): Profile start must be auto or a setup XY point at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"profile_entry": {"start_xy_mm": "bad"}}}),
                "test-op (Contour setup): Profile start must be auto or a setup XY point at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad", "leave": 0.}}),
                "test-op (Contour setup): radial stock to leave must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"leave": -1.}}),
                "test-op (Contour setup): radial stock to leave must be nonnegative at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finish_passes": "bad"}}),
                "test-op (Contour setup): finish passes must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finishPasses": -1.}}),
                "test-op (Contour setup): finish passes must be a whole number between 0 and 256 at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finish_passes": 1, "finish_stepdown_mode": "value"}}),
                "test-op (Contour setup): Radial finishing uses full depth; remove the separate finish stepdown at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finish_passes": 1, "finishStepdownMode": "value"}}),
                "test-op (Contour setup): Radial finishing uses full depth; remove the separate finish stepdown at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finish_passes": 1, "finish_stepover_mm": "bad", "finish_stepdown_mode": "bad"}}),
                "test-op (Contour setup): finish stepover must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"finish_passes": 1, "stepover_mm": "bad"}}),
                "test-op (Contour setup): finish stepover must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"spring_passes": "bad"}}),
                "test-op (Contour setup): spring passes must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"springPasses": 2}}),
                "test-op (Contour setup): The contour strategy supports one spring pass at [0, 0, 0] mm",
            ),
            (
                json!({"params": {"spring_passes": {"value": -1.}}}),
                "test-op (Contour setup): spring passes must be a whole number between 0 and 256 at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"side": "bad"}}),
                "test-op (Contour setup): Choose outside, inside, or on for contour side at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"tabs": "bad"}}),
                "test-op (Holding tabs): tab width must be a finite number",
            ),
            (
                json!({"overrides": {"tabs": {"placement": "bad"}}}),
                "test-op (Holding tabs): Choose automatic spacing or setup XY positions for tabs",
            ),
            (
                json!({"overrides": {"tabs": {"placement": "positions", "positions": "bad"}}}),
                "test-op (Holding tabs): Tab positions must be setup XY coordinates: invalid type: string \"bad\", expected a sequence",
            ),
            (
                json!({"overrides": {"tabs": {"spacing_mm": "bad"}}}),
                "test-op (Holding tabs): tab spacing must be a finite number",
            ),
            (
                json!({"overrides": {"tabs": {"count": -1.}}}),
                "test-op (Holding tabs): tab count must be a whole number between 0 and 256",
            ),
            (
                json!({"overrides": {"tabs": {"width_mm": "bad"}}}),
                "test-op (Holding tabs): tab width must be a finite number",
            ),
            (
                json!({"overrides": {"tabs": {"width": 1., "height_mm": "bad"}}}),
                "test-op (Holding tabs): tab height must be a finite number",
            ),
            (
                json!({"overrides": {"tabs": {"width": 1., "height": 1., "shape": "bad"}}}),
                "test-op (Holding tabs): Choose rectangular, triangular or ramped tabs",
            ),
            (
                json!({"overrides": {"tabs": {"width": 1., "height": 1., "shape": "trapezoid", "rise_per_mm": "bad"}}}),
                "test-op (Holding tabs): tab ramp rise must be a finite number",
            ),
            (
                json!({"overrides": {"tabs": {"width": 1., "height": 1., "shape": "trapezoid", "rise_per_mm": -1.}}}),
                "test-op (Holding tabs): tab ramp rise must be nonnegative",
            ),
            (
                json!({"overrides": {"tabs": {"width": 1., "height": 1., "corner_clearance_mm": -1.}}}),
                "test-op (Holding tabs): tab corner clearance must be nonnegative",
            ),
            (
                json!({
                    "overrides": {"multiple_depths": true, "tabs": {"width": 1., "height": 1., "on_finishing": "bad"}},
                    "calculated": {"stepdown_mm": "bad"}
                }),
                "test-op (Contour setup): Stepdown must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"multiple_depths": true, "stepdown_mm": "bad"}}),
                "test-op (Contour setup): Stepdown must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({
                    "overrides": {"multiple_depths": false, "stepdown_mm": "bad", "feed_mm_min": "bad"}
                }),
                "test-op (Contour setup): Feed must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"lead_in_radius_mm": "bad"}}),
                "test-op (Contour setup): Lead-in radius must be zero or more at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"lead_in_sweep_deg": 0.}}),
                "test-op (Contour setup): Lead-in sweep angle must be more than 0° and at most 180° at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"lead_out_different": true, "lead_out_line_mm": -1.}}),
                "test-op (Contour setup): Lead-out line length must be zero or more at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op (Contour setup): clearance height must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"clearance_z_mm": 0.}}),
                "test-op (Contour setup): Clearance height must be at or above the incoming stock at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op (Contour setup): Feed must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"plunge_mm_min": "bad"}}),
                "test-op (Contour setup): Plunge / ramp must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"spindle_rpm": "bad"}}),
                "test-op (Contour setup): Spindle must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0.}}),
                "test-op (Contour setup): Spindle speed must be positive at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_passes": true}, "calculated": {"roughing_spindle_rpm": "bad"}}),
                "test-op (Contour setup): Roughing spindle speed must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_passes": true}, "calculated": {"slotting_spindle_rpm": "bad"}}),
                "test-op (Contour setup): Slotting spindle speed must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_feed_mm_min": "bad"}}),
                "test-op (Contour setup): Roughing feed must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_passes": true}, "calculated": {"stepover_mm": "bad"}}),
                "test-op (Contour setup): Stepover must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_stepover_mm": "bad"}}),
                "test-op (Contour setup): Roughing stepover limit must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({
                    "overrides": {"multiple_depths": true, "roughing_stepdown_mm": "bad"}
                }),
                "test-op (Contour setup): Roughing stepdown limit must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({
                    "overrides": {"roughing_passes": true, "multiple_depths": true},
                    "calculated": {"slotting_stepdown_mm": "bad"}
                }),
                "test-op (Contour setup): Slotting stepdown must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"roughing_passes": true}, "calculated": {"slotting_feed_mm_min": "bad"}}),
                "test-op (Contour setup): Slotting feed must be a finite number at [0, 0, 0] mm",
            ),
        ],
    );
}

#[test]
fn nested_loops_cut_before_the_loops_around_them() {
    // A plate with a cut-out that holds a boss with its own hole, plus a
    // second cut-out beside it. Each region lists its exterior first.
    let plate: Value = serde_json::from_str(
        r#"{"boundaries": "all",
            "outer": [[-50, -50, 0], [50, -50, 0], [50, 50, 0], [-50, 50, 0]],
            "holes": [[[-40, -20, 0], [0, -20, 0], [0, 20, 0], [-40, 20, 0]],
                      [[20, -5, 0], [30, -5, 0], [30, 5, 0], [20, 5, 0]]]}"#,
    )
    .unwrap();
    let boss: Value = serde_json::from_str(
        r#"{"boundaries": "all",
            "outer": [[-28, -8, 0], [-12, -8, 0], [-12, 8, 0], [-28, 8, 0]],
            "holes": [[[-22, -2, 0], [-18, -2, 0], [-18, 2, 0], [-22, 2, 0]]]}"#,
    )
    .unwrap();
    let mut loops = profile_guides(&plate, &Value::Null, 1e-6).unwrap();
    loops.extend(profile_guides(&boss, &Value::Null, 1e-6).unwrap());
    let width = |boundary: &chipwise_ops_prismatic::contour::Boundary| {
        let bounds = boundary.contour.bounds();
        bounds.max.x - bounds.min.x
    };
    let order: Vec<_> = release_order(&loops)
        .into_iter()
        .map(|guide| width(&guide.boundary))
        .collect();
    // Deepest first: the boss's hole, the boss, both cut-outs, then the
    // exterior release. Equal nesting keeps the authored order.
    assert_eq!(order, [4.0, 16.0, 40.0, 10.0, 100.0]);
}

/// The cube's top loop, picked as one chain with its own side and offset,
/// reaches the contour as that loop moved by the offset. A square of side
/// L grown by d has area L² + 4Ld + πd²; shrunk by d it is (L - 2d)².
#[test]
fn a_chain_side_and_offset_reach_the_contour_boundary() {
    use crate::{ChainSide, GeometryChain, OperationTargets, operation_targets};
    use chipwise_ops_prismatic::contour::Side;
    let part = analyse_step(CUBE).unwrap();
    let plan = crate::plan::plan(
        &part.analysis,
        Some(&part.mesh),
        &crate::plan::Options {
            setups: vec![Setup::default()],
            ..Default::default()
        },
    )
    .unwrap();
    let setup = &plan["setups"][0];
    let templates = setup["operations"].as_array().unwrap();
    let top = part.bbox.max[2];
    let faces = part.mesh["faces"].as_array().unwrap().len();
    let rim = (0..faces)
        .filter_map(|face| part.face_chains(face).ok())
        .map(|mut wires| wires.remove(0))
        .find(|wire| {
            let points = part.resolve_chain(wire).unwrap();
            points.iter().all(|p| (p[2] - top).abs() < 1e-9)
        })
        .expect("the cube's top loop");
    let length = part.bbox.max[0] - part.bbox.min[0];
    let surface = operation_targets::SurfaceTargets::new(&part, setup);
    let resolve = |kind: OpKind, chain: GeometryChain, operation_side: Value| {
        let mut operation = crate::Operation {
            targets: Some(OperationTargets {
                chains: vec![chain],
                ..Default::default()
            }),
            ..crate::Operation::new(kind)
        };
        if !operation_side.is_null() {
            let key = super::params::SIDE.key();
            operation
                .overrides
                .insert(key.into(), operation_side.clone());
        }
        let target = operation_targets::geometry(&operation, templates, &surface)?;
        let [boundary] = boundaries(&target, &operation_side, 1e-6)?
            .try_into()
            .map_err(|_| "one boundary".to_owned())?;
        Ok::<_, String>((target, boundary))
    };
    let placed = |side, offset, reversed| GeometryChain {
        side: Some(side),
        offset,
        reversed,
        ..rim.clone()
    };
    let grown = |d: f64| length * length + 4. * length * d + std::f64::consts::PI * d * d;
    let shrunk = |d: f64| (length - 2. * d).powi(2);
    // Without its own side, the chain takes the operation's, unmoved.
    let plain = resolve(OpKind::OutsideProfile, rim.clone(), json!("on"))
        .unwrap()
        .1;
    assert_eq!(plain.side, Side::On);
    assert!((plain.contour.signed_area().abs() - shrunk(0.)).abs() < 1e-9);
    let mut flipped = placed(ChainSide::Outside, 1.5, rim.reversed);
    flipped.flip_side = true;
    let (target, boundary) = resolve(OpKind::OutsideProfile, flipped, json!("outside")).unwrap();
    assert_eq!(boundary.side, Side::Inside);
    assert!((boundary.contour.signed_area().abs() - shrunk(1.5)).abs() < 1e-6);
    assert_eq!(boundary.contour.is_ccw(), plain.contour.is_ccw());
    assert_eq!(target["resolved_chains"][0]["flipSide"], true);
    for (side, offset, reversed, operation_side, area) in [
        (ChainSide::Outside, 1.5, false, "inside", grown(1.5)),
        (ChainSide::Inside, 2., false, "outside", shrunk(2.)),
        (ChainSide::On, -3., true, "outside", shrunk(3.)),
        (ChainSide::On, 0.5, true, "inside", grown(0.5)),
    ] {
        let chain = placed(side, offset, reversed);
        let (target, boundary) =
            resolve(OpKind::OutsideProfile, chain.clone(), json!(operation_side)).unwrap();
        // The chain's side wins over the operation's, and the area is the
        // offset area whatever the loop's direction.
        let expected = match side {
            ChainSide::Inside => Side::Inside,
            ChainSide::Outside => Side::Outside,
            ChainSide::On => Side::On,
        };
        assert_eq!(boundary.side, expected);
        let contour = &boundary.contour;
        assert!(
            (contour.signed_area().abs() - area).abs() < 1e-4,
            "{chain:?}"
        );
        // The loop keeps the direction it was picked in.
        let same = chain.reversed == rim.reversed;
        assert_eq!(contour.is_ccw() == plain.contour.is_ccw(), same);
        // Editing reads the chain back with its side and offset.
        assert_eq!(target["resolved_chains"][0]["side"], json!(chain.side));
        assert_eq!(target["resolved_chains"][0]["offset"], json!(chain.offset));
    }
    // Refuse collapsed geometry, a missing side and unsupported methods.
    for (kind, chain, reason) in [
        (
            OpKind::OutsideProfile,
            placed(ChainSide::Inside, length / 2. + 0.1, false),
            "closes",
        ),
        (
            OpKind::OutsideProfile,
            GeometryChain {
                offset: 1.,
                ..rim.clone()
            },
            "cutter side",
        ),
        (
            OpKind::Trace,
            placed(ChainSide::On, 0., false),
            "no cutter side",
        ),
        (
            OpKind::Roughing,
            placed(ChainSide::Inside, 0.5, false),
            "no cutter side",
        ),
    ] {
        let refused = resolve(kind, chain, Value::Null).unwrap_err();
        assert!(refused.contains(reason), "{refused}");
    }
    let indexed = crate::Operation {
        orientation: Some(crate::Orientation::ToolAxis {
            axis: [0., 0., 1.],
            from: None,
        }),
        targets: Some(OperationTargets {
            chains: vec![placed(ChainSide::On, 1., false)],
            ..Default::default()
        }),
        ..crate::Operation::new(OpKind::OutsideProfile)
    };
    // An explicit axis along setup Z has exactly the same guide as setup Z.
    let target = operation_targets::geometry(&indexed, templates, &surface).unwrap();
    let picked = boundaries(&target, &Value::Null, 1e-6).unwrap().remove(0);
    assert_eq!(picked.side, Side::On);
    assert!((picked.contour.signed_area().abs() - grown(1.)).abs() < 1e-6);
    // The same pick seen edge-on still fails the actual plane check.
    let mut turned = setup.clone();
    turned["rotation"] = json!([[1, 0, 0], [0, 0, -1], [0, 1, 0]]);
    let sideways = operation_targets::SurfaceTargets::new(&part, &turned);
    let refused = operation_targets::geometry(&indexed, templates, &sideways).unwrap_err();
    assert!(refused.contains("one height"), "{refused}");
    // A stock contour bounds the blank and takes no side.
    let stock = crate::Operation {
        targets: Some(OperationTargets {
            stock_chains: vec![placed(ChainSide::Outside, 0., false)],
            ..Default::default()
        }),
        ..crate::Operation::new(OpKind::Roughing)
    };
    let refused = operation_targets::geometry(&stock, templates, &surface).unwrap_err();
    assert!(refused.contains("stock contour"), "{refused}");
}

/// Pair checks for the profile's holding tabs and wear compensation (#79):
/// switching either on changes the decoded motion of the same profile.
#[test]
fn tabs_and_wear_change_the_profile_motion() {
    // Mold cuts its outline through, so its profile can hold the part on tabs.
    let part = analyse_step(CASES[2].1).unwrap();
    let registry = NextRegistry::default();
    let mut planner = Planner::default();
    // On a plate the profile can cut through and leave the part on its tabs.
    let job = Job {
        setups: vec![Setup {
            fixture_program: true,
            ..Default::default()
        }],
        workholding: Some(crate::Workholding::Plate),
        ..Job::default()
    };
    let baseline = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let scopes = outline_and_preparation_ids(&baseline.plan);
    assert_eq!(scopes.len(), 1);
    let profile = scopes.into_iter().next().unwrap().to_owned();
    let mut job = baseline.job;
    for operation in &mut job.operations {
        operation.enabled = operation.id == profile;
    }
    let mut plan = |key: Option<&str>, value: Value| {
        let mut job = job.clone();
        let operation = job
            .operations
            .iter_mut()
            .find(|op| op.id == profile)
            .unwrap();
        if let Some(key) = key {
            operation.overrides.insert(key.into(), value);
        }
        let planned = planner.plan_preview(&part, job).unwrap();
        let outcome = format!(
            "{:?}",
            planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == profile.as_str())
        );
        planned
            .programs
            .into_iter()
            .flat_map(|program| program.toolpaths.to_vec())
            .find(|path| path.op.0 == profile)
            .unwrap_or_else(|| panic!("{outcome}"))
    };
    let cuts = |path: &chipwise_toolpath::Toolpath| -> Vec<Curve3> {
        path.spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|motion| motion.kind == MoveKind::Cut)
            .map(|motion| motion.curve.clone())
            .collect()
    };
    // Cutting length along the deepest level, where the tabs stand.
    let floor_length = |path: &chipwise_toolpath::Toolpath| {
        let cuts = cuts(path);
        let floor = cuts
            .iter()
            .flat_map(|curve| [curve.start().z, curve.end().z])
            .fold(f64::INFINITY, f64::min);
        cuts.iter()
            .filter(|curve| {
                (curve.start().z - floor).abs() < 1e-6 && (curve.end().z - floor).abs() < 1e-6
            })
            .map(Curve3::length)
            .sum::<f64>()
    };

    let plain = plan(None, Value::Null);
    assert!(!plain.uses_wear_compensation());
    let (count, width) = (4.0, 3.0);
    let tabbed = plan(
        Some("tabs"),
        json!({"count": count, "width": width, "height": 1.0}),
    );
    let (plain_floor, tabbed_floor) = (floor_length(&plain), floor_length(&tabbed));
    assert!(
        tabbed_floor < plain_floor - count * width,
        "tabs left {tabbed_floor} of {plain_floor} mm at the floor"
    );
    // Wear compensation keeps the centre path and turns on G41/G42 for the
    // controller's wear offset.
    let worn = plan(Some("compensation"), json!("wear"));
    assert!(worn.uses_wear_compensation());
    assert!(worn != plain);
}

#[test]
fn tabs_by_distance_and_ramped_shape_reach_the_profile() {
    let tabs = super::bridges::tabs(&json!({
        "placement": "spacing", "spacing_mm": 40., "width": 3., "height": 1., "shape": "trapezoid"
    }))
    .unwrap()
    .unwrap();
    assert!(matches!(tabs.placement, chipwise_geom::plane2d::TabPlacement::Spacing(s) if s == 40.));
    assert!(
        matches!(tabs.shape, chipwise_geom::plane2d::TabShape::Trapezoid { rise_per_mm } if rise_per_mm == 1.)
    );
    assert!(
        super::bridges::tabs(&json!({"placement": "spacing", "width": 3., "height": 1.})).is_err()
    );
}

#[test]
fn triangular_tab_shape_reaches_the_contour_pattern() {
    let tabs = super::bridges::tabs(&json!({
        "placement": "spacing", "spacing_mm": 40., "width": 6., "height": 2., "shape": "triangle"
    }))
    .unwrap()
    .unwrap();
    assert_eq!(tabs.shape, chipwise_geom::plane2d::TabShape::Triangle);
    assert_eq!(tabs.width, 6.0);
    assert_eq!(tabs.height, 2.0);
}

/// A loop at Z -2 split over two adjacent spans closes. At Z -5 the same
/// square is broken by a 5 µm gap and a pass change, so it is level but never
/// a loop, and a ramp to Z -6 is only the deepest cutting motion.
#[test]
fn profile_depth_rejects_interrupted_loops() {
    let p = |[x, y, z]: [f64; 3]| Point3::new(x, y, z);
    let cut = |kind, pass, a, b| chipwise_toolpath::Move {
        curve: Curve3::line(p(a), p(b)).unwrap(),
        kind,
        feed: Feed::PerMinute(500.0),
        tag: chipwise_toolpath::MoveTag {
            pass: Some(pass),
            ..Default::default()
        },
    };
    let span = |moves| Span::ConstantAxis {
        axis: Unit3::Z,
        moves,
    };
    let path = chipwise_toolpath::Toolpath {
        op: chipwise_toolpath::OpId("profile".into()),
        tool: chipwise_toolpath::ToolId("t1".into()),
        spans: vec![
            span(vec![
                cut(MoveKind::Cut, 0, [0., 0., -2.], [10., 0., -2.]),
                cut(MoveKind::Cut, 0, [10., 0., -2.], [10., 10., -2.]),
            ]),
            span(vec![
                cut(MoveKind::Cut, 0, [10., 10., -2.], [0., 10., -2.]),
                cut(MoveKind::Cut, 0, [0., 10., -2.], [0., 0., -2.]),
                cut(MoveKind::Cut, 1, [0., 0., -5.], [10., 0., -5.]),
                cut(MoveKind::Cut, 1, [10., 0.005, -5.], [10., 10., -5.]),
                cut(MoveKind::Cut, 2, [10., 10., -5.], [0., 10., -5.]),
                cut(MoveKind::Cut, 2, [0., 10., -5.], [0., 0., -5.]),
                cut(MoveKind::Ramp, 2, [0., 0., -5.], [5., 0., -6.]),
            ]),
        ],
        tolerance: Default::default(),
    };
    let reach = super::Reach::of(&path, |point| point);
    assert_eq!(reach.closed, Some(-2.0));
    assert_eq!(reach.level, Some(-5.0));
    assert_eq!(reach.cutting, Some(-6.0));
}

#[test]
fn profile_intent_keeps_the_picked_guide_before_side_compensation_and_extensions() {
    use chipwise_camcore::pattern::{Pass, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point2, tolerance::ToleranceBudget};
    use chipwise_ops_prismatic::contour::Side;

    // Same nominal span in both cases. Inside runs forward at +Y with
    // climb cutting. Outside runs backward at -Y. A 2 mm tool leaves
    // an additional 0.25 mm on the work side of the offset.
    for (side, expected, start, end, y, exit, multiple_depths) in [
        ("inside", Side::Inside, 1., 8.5, 5.25, 0., false),
        ("inside", Side::Inside, 1., 8.5, 5.25, 0., true),
        ("outside", Side::Outside, 8.5, 1., 2.75, 0., false),
        ("inside", Side::Inside, -4., 14., 5.25, 4., false),
        ("outside", Side::Outside, 12., -2., 2.75, 2., false),
    ] {
        let cuts = std::cell::RefCell::new(Vec::new());
        let geometry = json!({"guide_profile":[[2.,4.,0.],[8.,4.,0.]], "closed":false, "chain_side":side,
             "resolved_chains":[{"edges":["edge-42"],"closed":false,"side":side}]});
        let tool = json!({"id":"mill","diameter":2.});
        let operation = json!({
            "targets":{"chains":[{"edges":["edge-42"], "closed":false, "side":side}]},
            "params":{"floor_z_mm":{"value":-3.}},
            "overrides":{"tangential_extension_mm":1., "tangential_end_different":true,
                "tangential_end_extension_mm":0.5, "cut_direction":"climb", "stock_exit_mm":exit,
                "radial_allowance_mm":0.25, "bottom_allowance_mm":0.125,
                "multiple_depths":multiple_depths, "stepdown_mm":1.},
            "calculated":{"stepdown_mm":5., "feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.}
        });
        let planned = crate::engine::next_floor::tests::plan_with_stub(
            &super::Planner,
            &geometry,
            Some(&tool),
            &operation,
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
                for pass in op.pattern.generate(&ctx)? {
                    let Pass::Chart { info, path, .. } = pass else {
                        panic!("expected chart pass")
                    };
                    cuts.borrow_mut().push((
                        info.depth,
                        path.segments[0].from(),
                        path.segments.last().unwrap().to(),
                    ));
                }
                Ok(Default::default())
            },
        )
        .unwrap();
        let intent = planned.intent().unwrap();
        let crate::intent::Target::Profile(target) = &intent.target else {
            panic!("expected profile")
        };
        assert_eq!(target.sources.guides.resolved_chains[0].edges, ["edge-42"]);
        let guide = &target.guides[0].boundary;
        assert_eq!(guide.side, expected);
        assert!(!guide.contour.is_closed());
        assert_eq!(guide.contour.point_at(0.), Point2::new(2., 4.));
        assert_eq!(guide.contour.length(), 6.);
        assert_eq!(
            (
                target.guides[0].extensions.start,
                target.guides[0].extensions.end
            ),
            (1., 0.5)
        );
        assert_eq!(target.stock_exit_mm, exit);
        assert_eq!(target.wall_allowance_mm, 0.25);
        assert_eq!(target.nominal_floor_z, -3.);
        assert_eq!(target.cut_z, -2.875);
        let cuts = cuts.into_inner();
        assert_eq!(cuts.len(), if multiple_depths { 3 } else { 1 });
        let mut previous = target.stock_top_z;
        for (depth, from, to) in cuts {
            assert!(depth < previous);
            if multiple_depths {
                assert!(previous - depth <= 1.);
            }
            previous = depth;
            assert!(from.distance(Point2::new(start, y)) < 1e-8);
            assert!(to.distance(Point2::new(end, y)) < 1e-8);
        }
        assert_eq!(previous, target.cut_z);
        let bytes = serde_json::to_vec(intent).unwrap();
        assert_eq!(
            &serde_json::from_slice::<crate::intent::MachiningIntent>(&bytes).unwrap(),
            intent
        );
    }
}

#[test]
fn profile_intent_holds_tab_size_at_the_blank_bottom_across_breakthroughs() {
    use chipwise_camcore::pattern::{Pass, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::tolerance::ToleranceBudget;

    let geometry = json!({"outer":[[1.,1.,0.],[9.,1.,0.],[9.,9.,0.],[1.,9.,0.]]});
    let tool = json!({"id":"mill","diameter":1.});
    for through in [0., 0.25] {
        let operation = json!({
            "params":{"floor_z_mm":{"value":-10.}},
            "overrides":{"side":"inside", "lead_in_radius_mm":0., "breakthrough_mm":through,
                "tabs":{"count":1, "shape":"triangle", "width":1., "height":0.5}},
            "calculated":{"stepdown_mm":12., "feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.}
        });
        let depths = std::cell::RefCell::new(Vec::new());
        let planned = crate::engine::next_floor::tests::plan_with_stub(
            &super::Planner,
            &geometry,
            Some(&tool),
            &operation,
            &|op, _| {
                let ctx = PatternCtx {
                    op: &op.op,
                    chart: op.chart,
                    region: None,
                    stock: None,
                    cutter: &Cutter::new(CutterShape::Flat { diameter: 1. }, 12.).unwrap(),
                    tolerance: &ToleranceBudget::finishing(),
                    depth: op.depth,
                    cancellation: &Default::default(),
                };
                for pass in op.pattern.generate(&ctx)? {
                    let Pass::Chart { path, .. } = pass else {
                        panic!("expected chart pass")
                    };
                    depths.borrow_mut().extend(path.depths.unwrap());
                }
                Ok(Default::default())
            },
        )
        .unwrap();
        let crate::intent::Target::Profile(target) = &planned.intent().unwrap().target else {
            panic!("expected profile")
        };
        assert_eq!(target.stock_bottom_z, -10.);
        assert_eq!(target.breakthrough_mm, through);
        assert_eq!(target.cut_z, -10. - through);
        let tab = &target.tabs.as_ref().unwrap().requested;
        assert_eq!((tab.width, tab.height), (1., 0.5));
        let depths = depths.into_inner();
        assert_eq!(depths.iter().copied().reduce(f64::min), Some(target.cut_z));
        assert_eq!(
            depths.iter().copied().reduce(f64::max),
            Some(target.stock_bottom_z + tab.height)
        );
    }
}

#[test]
fn duplicated_contour_follows_a_new_step_rim() {
    use crate::{ChainSide, GeometryChain, OperationTargets, Stock};
    let part = analyse_step(CUBE).unwrap();
    let rim = |level: f64| {
        (0..part.mesh["faces"].as_array().unwrap().len())
            .filter_map(|face| part.face_chains(face).ok())
            .flatten()
            .find(|wire| {
                part.resolve_chain(wire)
                    .unwrap()
                    .iter()
                    .all(|p| (p[2] - level).abs() < 1e-9)
            })
            .expect("cube rim")
    };
    let picks = |z| OperationTargets {
        chains: vec![GeometryChain {
            side: Some(ChainSide::Outside),
            ..rim(z)
        }],
        ..Default::default()
    };
    let mut operation = crate::Operation::new(OpKind::OutsideProfile);
    let original_id = "5398e9d8-8381-4ff9-9f6e-8cbf390cfa96";
    operation.id = original_id.into();
    operation.setup = "top".into();
    operation.set_targets(picks(part.bbox.max[2]));
    operation.overrides.insert("tool".into(), json!("em10"));
    operation.overrides.insert(
        "heights".into(),
        json!({"bottom":{"from":"contour", "offset":0.25}}),
    );
    let mut blank_top = part.bbox.max;
    blank_top[2] += 2.;
    let mut planner = Planner::default();
    let authored = Job {
        setups: vec![Setup {
            id: "top".into(),
            ..Default::default()
        }],
        workholding: Some(crate::Workholding::None),
        stock: Stock::Bounds {
            min: part.bbox.min,
            max: blank_top,
        },
        operations: vec![operation],
        ..Default::default()
    };
    let first = planner.plan_preview(&part, authored).unwrap();
    let original = first
        .job
        .operations
        .iter()
        .find(|op| op.id == original_id)
        .unwrap();
    assert!(!original.overrides.contains_key("floor_z_mm"));
    let mut copied_job: Job = serde_json::from_value(json!(first.job)).unwrap();
    let copy_id = copied_job.duplicate_operation(original_id).unwrap();
    for op in &mut copied_job.operations {
        op.enabled = op.id == copy_id;
        if op.enabled {
            op.set_targets(picks(part.bbox.min[2]));
        }
    }
    let second = planner.plan_preview(&part, copied_job).unwrap();

    for (result, id, rim_model_z) in [
        (&first, original_id, part.bbox.max[2]),
        (&second, copy_id.as_str(), part.bbox.min[2]),
    ] {
        let op = result.job.operations.iter().find(|op| op.id == id).unwrap();
        let path = result
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .find(|path| path.op.0 == id)
            .unwrap_or_else(|| panic!("{id}: {:?}", result.operation_outcomes));
        let min_cut = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|mv| mv.kind == MoveKind::Cut)
            .flat_map(|mv| [mv.curve.start().z, mv.curve.end().z])
            .reduce(f64::min)
            .unwrap();
        assert!(
            (min_cut - rim_model_z - 0.25).abs() < 1e-6,
            "{id}: {min_cut}"
        );
        let origin = result.plan["setups"][0]["origin_model"][2]
            .as_f64()
            .unwrap();
        assert!(
            (op.readouts["heights"]["feed"]["z"].as_f64().unwrap() - (rim_model_z - origin + 5.0))
                .abs()
                < 1e-4
        );
        assert!(!op.overrides.contains_key("floor_z_mm"));
    }
}
