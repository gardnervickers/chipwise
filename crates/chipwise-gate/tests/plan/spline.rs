use std::collections::BTreeMap;

use chipwise_camcheck::{Case, Fixture, Operation, posted::PostedCase, sweep::MoveOrigin};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::StockLinking,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_chain::{self as chain, FixtureMesh, LowerInput, LowerTool, PlanInput};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Aabb3, Point3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{LowerOptions, Setup, profiles};
use chipwise_post::{WorkOffset, tcp};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Feed, MoveKind, PoseSample, Span};
use chipwise_tools::ToolKind;

use super::{operation, stock_entry, tool};

struct OrthogonalPasses;

impl Pattern for OrthogonalPasses {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok([
            ([[-3.0, 0.0], [7.0, 0.0]], 1),
            ([[12.0, 5.0], [12.0, 8.0]], 2),
        ]
        .into_iter()
        .map(|(ends, pass)| Pass::Poses {
            info: PassInfo::cut(pass, 1.0),
            samples: ends
                .map(|[x, y]| PoseSample {
                    tip: Point3::new(x, y, 1.0),
                    axis: Unit3::Z,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(240.0),
                    contact: None,
                    tag: Default::default(),
                })
                .to_vec(),
        })
        .collect())
    }
}

#[test]
fn spline_link_posts_and_replays_with_lower_jerk_time_than_its_chords() {
    let [min, max] = [Point3::new(0.0, -0.6, -2.0), Point3::new(4.0, 0.6, 1.4)];
    let part = Fixture::box_from_bounds("strip", min, Point3::new(max.x, max.y, 0.0)).unwrap();
    let mut case = Case::from_mesh(
        "gate/spline-link",
        "Tangent spline linking a strip cut to an orthogonal pass in air",
        part.mesh,
        StockShape::Box {
            min: min.to_array(),
            max: max.to_array(),
        },
    );
    case.tools.push(tool(ToolKind::FlatEndmill, 2.0, 3.0));
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap());
    let mut job = operation(
        &case,
        "strip-and-air",
        &chart,
        &OrthogonalPasses,
        &Fixed(Unit3::Z),
    );
    job.feeds.link = job.feeds.cut;

    let tool = &case.tools[0];
    let assembly = tool.assembly().unwrap();
    let lever = assembly.reach();
    let machine = profiles::named("xyz").unwrap();
    let mut setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: BTreeMap::from([(job.tool.0.clone(), lever)]),
        ..Setup::default()
    };
    let tolerance = ToleranceBudget::finishing();
    let stock = AnalyticStock::new(StockBlank::Box(Aabb3 { min, max }), tolerance.total()).unwrap();
    let obstruction = Fixture::box_from_bounds(
        "clip",
        Point3::new(10.2, 1.45, -0.2),
        Point3::new(10.55, 1.8, 1.15),
    )
    .unwrap();
    let fixtures = [FixtureMesh {
        name: "clip",
        mesh: &obstruction.mesh,
        clearance_mm: 0.0,
        retract_over: false,
    }];
    let plan = |spline_stay_down, blocked| {
        chain::draft_and_link(
            &job,
            PlanInput {
                part: &case.part,
                fixtures: if blocked { &fixtures } else { &[] },
                assembly: &assembly,
                machine: &machine,
                setup: &setup,
                tolerance,
                stock: &stock,
                link_options: {
                    let mut policy = stock_entry();
                    policy.transfers.spline_stay_down = spline_stay_down;
                    policy.stock.linking = StockLinking::Incoming;
                    policy
                },
                cancellation: Default::default(),
            },
        )
        .unwrap()
    };
    let has_spline = |path: &chipwise_toolpath::Toolpath| {
        path.spans
            .iter()
            .any(|span| matches!(span, Span::Spline { .. }))
    };
    assert!(!has_spline(&plan(false, false).path));
    let planned = plan(true, false);
    let (span, curve) = planned
        .path
        .spans
        .iter()
        .enumerate()
        .find_map(|(span, motion)| match motion {
            Span::Spline {
                curve,
                tag,
                kind: MoveKind::Link,
                ..
            } => {
                assert_eq!(tag.pass, Some(2));
                Some((span, *curve))
            }
            _ => None,
        })
        .expect("clear fixed-axis connector should be a cubic");
    assert!(curve.derivative(0.0).normalize().distance(Point3::X) < 1e-12);
    assert!(curve.derivative(1.0).normalize().distance(Point3::Y) < 1e-12);

    assert!(!has_spline(&plan(true, true).path));

    let start = planned.path.start_pose().unwrap().tip;
    setup.start_joints = Some([start.x, start.y, start.z, 0.0, 0.0, 0.0]);
    let lower_options = LowerOptions {
        tolerance,
        tool_axis_levers: BTreeMap::from([(job.tool.0.clone(), lever)]),
        ..LowerOptions::default()
    };
    let lowered = chain::lower(LowerInput {
        paths: std::slice::from_ref(&planned.path),
        machine: &machine,
        setup: &setup,
        tolerance,
        scene: &planned.scene,
        stock: &stock,
        tools: &BTreeMap::from([(
            job.tool.0.clone(),
            LowerTool {
                assembly: &assembly,
                axis_lever_mm: None,
            },
        )]),
    })
    .unwrap()
    .lowered;
    let chord_count = lowered
        .moves()
        .filter(|motion| motion.source.span as usize == span)
        .count();
    assert!(
        chord_count > 8,
        "expected dense fallback, got {chord_count}"
    );
    let assignments = BTreeMap::from([(
        job.tool.0.clone(),
        tcp::ToolAssignment {
            number: 1,
            length_register: 1,
            comment: None,
        },
    )]);
    let request = tcp::Request {
        lowered: &lowered,
        machine: &machine,
        setup: &setup,
        tools: &assignments,
        operation_names: &BTreeMap::new(),
        work_offset: WorkOffset::G54,
        header_comments: &[],
        lowering_options: Some(&lower_options),
    };
    let dialect = tcp::lookup("linuxcnc-tcp").unwrap();
    let post_in = |native_splines, path_mode| {
        tcp::post(
            &request,
            dialect.as_ref(),
            &tcp::Options {
                native_splines,
                path_mode,
                ..tcp::Options::default()
            },
        )
        .unwrap()
    };
    // The default post writes no path mode, and the spline posts in the
    // controller's own (#363).
    let post = |native_splines| post_in(native_splines, None);
    let native = post(true);
    let fallback = post(false);
    let g5 = |line: &str| line.split_ascii_whitespace().any(|word| word == "G5");
    assert_eq!(native.text.lines().filter(|line| g5(line)).count(), 1);
    assert!(!fallback.text.lines().any(g5));
    for program in [&native, &fallback] {
        assert!(
            program.checks.max_tip_error_mm
                <= program.checks.rounding_mm + program.checks.linearization_mm
        );
    }

    case.operations.push(Operation {
        path: planned.path,
        allowance_mm: job.allowance,
        target_faces: Vec::new(),
    });
    let replay = |program| {
        let replay = PostedCase::from_program(
            machine.clone(),
            setup.clone(),
            lowered.clone(),
            program,
            lower_options.tool_axis_levers.clone(),
        )
        .unwrap()
        .replay(&case, 0.1)
        .unwrap();
        assert!(
            replay.fidelity_gates.iter().all(|gate| gate.pass),
            "{:?}",
            replay.fidelity_gates
        );
        let summary = replay.sweep.simulation.summary;
        let jerk_s = replay.sweep.motion.cycle_time_jerk_s.unwrap();
        let origins = replay
            .sweep
            .motion
            .origins
            .into_iter()
            .filter(|origin| origin.span == span)
            .collect::<Vec<_>>();
        assert!(!origins.is_empty());
        (summary, jerk_s, origins)
    };
    let (native_summary, native_s, native_origins) = replay(native);
    let (fallback_summary, fallback_s, fallback_origins) = replay(fallback);
    eprintln!("spline {native_s:.6} s, {chord_count} chords {fallback_s:.6} s");
    // Blending without a limit, the controller runs the chords through
    // their corners at feed, as fast as the spline.
    assert!((native_s - fallback_s).abs() <= 1e-4 * fallback_s);
    // In exact path the chords stop at every corner and the spline does not.
    let exact = |native_splines| {
        post_in(native_splines, Some(chipwise_post::PathMode::Exact))
            .cycle_time_jerk_s
            .unwrap()
    };
    let (exact_native_s, exact_fallback_s) = (exact(true), exact(false));
    eprintln!("exact path: spline {exact_native_s:.6} s, chords {exact_fallback_s:.6} s");
    assert!(exact_native_s < exact_fallback_s);
    assert_eq!(native_summary.collisions, 0);
    assert_eq!(fallback_summary.collisions, 0);
    assert!(native_summary.remaining_mm3 < (max - min).element_product() - 1.0);
    assert_eq!(native_summary.remaining_mm3, fallback_summary.remaining_mm3);
    let sample_step = tolerance.total() / 2.0;
    let separation = path_distance_bound(&native_origins, &fallback_origins, sample_step).max(
        path_distance_bound(&fallback_origins, &native_origins, sample_step),
    );
    assert!(
        separation <= tolerance.total(),
        "simulated path separation bound is {separation} mm"
    );
    eprintln!("simulated tip separation <= {separation:.6} mm");
}

fn path_distance_bound(source: &[MoveOrigin], target: &[MoveOrigin], step: f64) -> f64 {
    // Distance to a polyline changes by at most the tip displacement.
    // Every unsampled point is within half a sample interval of a sample.
    source
        .iter()
        .flat_map(|segment| {
            let length = segment.from.tip.distance(segment.to.tip);
            let count = (length / step).ceil().max(1.0) as usize;
            (0..=count).map(move |i| {
                segment
                    .from
                    .tip
                    .lerp(segment.to.tip, i as f64 / count as f64)
            })
        })
        .map(|point| {
            target
                .iter()
                .map(|segment| {
                    let chord = segment.to.tip - segment.from.tip;
                    let length_squared = chord.length_squared().max(f64::MIN_POSITIVE);
                    let t =
                        ((point - segment.from.tip).dot(chord) / length_squared).clamp(0.0, 1.0);
                    point.distance(segment.from.tip + chord * t)
                })
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
        + step / 2.0
}
