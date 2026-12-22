use chipwise_camcore::{
    axis::{Admissible, AdmissibleAxes, AxisPolicy, ChartNormal, Fixed, SolverAxes},
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CancellationToken, CollisionResponse, DirectRetractLinker, MoveFeeds, OpInput, PlanEnv,
        PlanError, PlanErrorKind, PlanOptions, ProgressSink, ResolvedOperation, SplitReason, Stage,
        plan, resolve, resolve_with_options,
    },
    select::{Selection, Target},
};
use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, ClearanceScene, Guide, GuideAxes,
    GuideProjection, LinearMove, Locator, ObstacleKind, SweepOptions, SweepStatus, ToolPose,
    clearance, gouge, swept_clearance, swept_gouge,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Bvh, Chart, Curve3, FaceId, FaceInfo, MeshBuildOptions, Part, Point3, Polyline3, Rigid,
    SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{
    Contact, Feed, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath, ValidateOptions,
};
use std::{f64::consts::FRAC_PI_2, sync::Mutex};

#[path = "pipeline/barrel.rs"]
mod barrel;
#[path = "pipeline/chart_trim.rs"]
mod chart_trim;
#[path = "pipeline/radial.rs"]
mod radial;
#[path = "pipeline/selection.rs"]
mod selection;
#[path = "pipeline/stats.rs"]
mod stats;

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();

struct Passes(Vec<Pass>);

impl Pattern for Passes {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

fn op<'a>(
    chart: &'a PlaneChart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
) -> OpInput<'a> {
    OpInput {
        op: OpId("coupon".into()),
        tool: ToolId("test cutter".into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: -1.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 110.0,
            plunge: 60.0,
            ramp: 110.0,
            link: 180.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    }
}

fn env<'a>(
    part_bvh: &'a Bvh<'a>,
    scene: &'a ClearanceScene<'a>,
    assembly: &'a Assembly,
    admissible: &'a dyn AdmissibleAxes,
) -> PlanEnv<'a> {
    PlanEnv {
        pose_obstacles: None,
        part: part_bvh.mesh(),
        part_bvh,
        scene,
        assembly,
        admissible,
        tolerance: BUDGET,
        stock: None,
        cancellation: CancellationToken::default(),
        progress: None,
    }
}

fn chart() -> PlaneChart {
    PlaneChart::new(
        Rigid::<Chart, Part>::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
    )
}

fn guide(vertices: &[Point3]) -> Passes {
    Passes(vec![Pass::Guide {
        projection: None,
        info: PassInfo::cut(17, -1.0),
        path: Polyline3::new(vertices.to_vec()).unwrap(),
    }])
}

fn linear_guide() -> Passes {
    guide(&[Point3::new(-4.0, 0.0, -1.0), Point3::new(4.0, 0.0, -1.0)])
}

fn assembly(shape: CutterShape) -> Assembly {
    Assembly::new(
        Cutter::new(shape, 4.0).unwrap(),
        AssemblyGeometry {
            stickout: 7.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn ball() -> Assembly {
    assembly(CutterShape::Ball { diameter: 1.0 })
}

fn mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    let id = FaceId(42);
    let face_of = vec![id; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let mut vertices = Vec::new();
    for z in [min.z, max.z] {
        vertices.extend(
            [
                (min.x, min.y),
                (max.x, min.y),
                (max.x, max.y),
                (min.x, max.y),
            ]
            .map(|(x, y)| Point3::new(x, y, z)),
        );
    }
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
    }
    let mesh = mesh(vertices, triangles);
    assert!(mesh.is_closed());
    mesh
}

fn flat_part() -> TriMesh {
    box_mesh(Point3::new(-5.0, -4.0, -1.0), Point3::new(5.0, 4.0, 0.0))
}

fn step_part() -> TriMesh {
    // A single closed solid with low and high treads meeting at a vertical
    // riser. The flat end mill enters the high tread at one cutter radius
    // from that riser.
    let profile = [
        (-5.0, -1.0),
        (5.0, -1.0),
        (5.0, 0.0),
        (5.0, 2.0),
        (0.0, 2.0),
        (0.0, 0.0),
        (-5.0, 0.0),
    ];
    let vertices = profile
        .into_iter()
        .flat_map(|(x, z)| [-4.0, 4.0].map(move |y| Point3::new(x, y, z)))
        .collect();
    let mut triangles = Vec::new();
    for i in 0..profile.len() as u32 {
        let a = 2 * i;
        let b = 2 * ((i + 1) % profile.len() as u32);
        triangles.extend([[a, a + 1, b], [a + 1, b + 1, b]]);
    }
    for [a, b, c] in [[0, 1, 5], [1, 2, 5], [0, 5, 6], [5, 2, 3], [5, 3, 4]] {
        triangles.extend([[2 * a, 2 * b, 2 * c], [2 * a + 1, 2 * c + 1, 2 * b + 1]]);
    }
    let mesh = mesh(vertices, triangles);
    assert!(mesh.is_closed());
    mesh
}

fn scene(part: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("coupon", part, 0.0, 0.0).unwrap();
    scene
}

fn assert_checked_line(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    from: ToolPose,
    to: ToolPose,
) {
    let options = SweepOptions::default();
    let motion = LinearMove::new(from, to, assembly).unwrap();
    assert!(
        matches!(
            swept_clearance(scene, assembly, &motion, options)
                .unwrap()
                .status,
            SweepStatus::Clear
        ),
        "unchecked motion {from:?} to {to:?}",
    );
}

fn assert_checked_fixed_path(path: &Toolpath, scene: &ClearanceScene<'_>, assembly: &Assembly) {
    path.validate(&ValidateOptions {
        axis_lever: assembly.reach(),
        ..ValidateOptions::default()
    })
    .unwrap();
    for span in &path.spans {
        let Span::ConstantAxis { axis, moves } = span else {
            panic!("unexpected non-constant span {span:?}");
        };
        for motion in moves {
            let Curve3::Line { from, to } = motion.curve else {
                panic!("expected a linear move");
            };
            assert_checked_line(
                scene,
                assembly,
                ToolPose {
                    tip: from,
                    axis: *axis,
                },
                ToolPose {
                    tip: to,
                    axis: *axis,
                },
            );
        }
    }
}

#[test]
fn exact_policy_reports_unreachable_axis_at_the_guide_point() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let fixed = Fixed(Unit3::Y);
    let job = op(&chart, &pattern, &fixed);
    for admissible in [
        Admissible::Single(Unit3::Z),
        Admissible::GreatCircle { normal: Unit3::Y },
    ] {
        let env = env(&bvh, &scene, &assembly, &admissible);
        let err = resolve(&job, &env).unwrap_err();
        assert_eq!(err.op, job.op);
        assert_eq!(err.stage, Stage::Admissibility);
        assert_eq!(err.location, Some(Point3::new(-4.0, 0.0, -1.0)));
        assert!(matches!(
            err.kind, PlanErrorKind::UnreachableOrientation { error_rad }
                if (error_rad - FRAC_PI_2).abs() < 1e-12
        ));
    }
}

#[test]
fn flexible_policy_projects_relocates_and_records_angular_error() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let tilt: f64 = 0.2;
    let axis = Unit3::new(Vec3::new(0.0, tilt.sin(), tilt.cos())).unwrap();
    let admissible = Admissible::Single(axis);
    let mut env = env(&bvh, &scene, &assembly, &admissible);
    let job = op(&chart, &pattern, &ChartNormal);
    let result = resolve(&job, &env).unwrap();
    assert!((result.max_projection_error_rad - tilt).abs() < 1e-12);
    assert_eq!(result.passes.len(), 1);
    for sample in &result.passes[0].samples {
        assert_eq!(sample.axis, axis);
        assert!((sample.tip.z - 0.5 * (1.0 - tilt.cos())).abs() < 1e-10);
        assert!(sample.contact.is_some());
    }
    assert_checked_fixed_path(
        &plan(&job, &mut env, &DirectRetractLinker).unwrap().path,
        &scene,
        &assembly,
    );
}

#[test]
fn step_transition_is_excluded_from_cutting_and_joined_by_a_checked_link() {
    let (part, chart, pattern) = (step_part(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let cutter = assembly(CutterShape::Flat { diameter: 1.0 });
    let mut env = env(&bvh, &scene, &cutter, &Admissible::All);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let result = resolve(&job, &env).unwrap();
    let location = |tip: Point3| (tip.x + 0.5).abs() < 0.02;
    let (lower, upper) = result
        .passes
        .windows(2)
        .find_map(|pair| {
            matches!(
                pair[0].split_after,
                Some(SplitReason::ContactTransition { height_jump: true })
            )
            .then_some((&pair[0], &pair[1]))
        })
        .expect("the flat cutter entering the riser has a height jump");
    let from = lower.samples.last().unwrap().tip;
    let to = upper.samples.first().unwrap().tip;
    assert!(
        location(from) && location(to) && to.z - from.z > 1.99,
        "{from:?} {to:?}"
    );
    assert_eq!(lower.info.id, upper.info.id);
    assert!(
        matches!(
            upper.split_before,
            Some(
                SplitReason::ContactTransition { height_jump: true }
                    | SplitReason::ContactUnresolved
            )
        ),
        "the high tread must start at a contact break, got {:?}",
        upper.split_before
    );

    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    assert_checked_fixed_path(&path, &scene, &cutter);
    let cuts: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| {
            let Span::ConstantAxis { moves, .. } = span else {
                unreachable!()
            };
            moves
        })
        .filter(|motion| motion.kind == MoveKind::Cut)
        .collect();
    assert!(!cuts.is_empty());
    assert!(
        cuts.iter().all(|motion| matches!(motion.curve, Curve3::Line { from, to } if (from.z - to.z).abs() < 0.01)),
        "a cutting chord crossed the step",
    );
    assert!(path.spans.iter().any(|span| matches!(
        span, Span::ConstantAxis { moves, .. } if moves.iter().any(|motion| motion.kind == MoveKind::Rapid)
    )));
}

#[test]
fn fixture_trim_returns_clear_pieces_and_fail_reports_collision_location() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let fixture = box_mesh(Point3::new(-0.5, 0.25, 0.0), Point3::new(0.5, 2.5, 1.5));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &fixture, 0.0)
        .unwrap();
    let mut env = env(&bvh, &scene, &assembly, &Admissible::All);
    let mut job = op(&chart, &pattern, &Fixed(Unit3::Z));

    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    let hit = error.location.unwrap();
    assert!(
        (-1.01..=0.0).contains(&hit.x) && hit.y == 0.0 && hit.z.abs() < 1e-12,
        "{hit:?}"
    );

    job.collision_response = CollisionResponse::Trim;
    let result = resolve(&job, &env).unwrap();
    let [left, right] = result.passes.as_slice() else {
        panic!(
            "expected two clear pieces around the fixture, got {}",
            result.passes.len()
        );
    };
    assert_eq!(left.info.id, right.info.id);
    assert_eq!(left.split_after, Some(SplitReason::PoseCollision));
    assert_eq!(right.split_before, Some(SplitReason::PoseCollision));
    assert!(left.samples.iter().all(|sample| sample.tip.x < -0.5));
    assert!(right.samples.iter().all(|sample| sample.tip.x > 0.5));
    for piece in [&left.samples, &right.samples] {
        for sample in piece {
            assert!(
                clearance(&scene, &assembly, tool_pose(sample), 0.003)
                    .unwrap()
                    .ok
            );
        }
        for pair in piece.windows(2) {
            assert_checked_line(&scene, &assembly, tool_pose(&pair[0]), tool_pose(&pair[1]));
        }
    }
    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    assert_checked_fixed_path(&path, &scene, &assembly);
    let bytes = serde_json::to_vec(&result).unwrap();
    assert_eq!(
        serde_json::from_slice::<ResolvedOperation>(&bytes).unwrap(),
        result
    );
}

/// A clamp blocks the middle of the upper row only. The upper row keeps
/// what comes before the clamp. The row below and beside it would cut the
/// material the rest leaves, at more than its own depth, so it stops a
/// cutter diameter short of it. A row a cutter clear of both keeps its whole
/// cut, and what is left links clear in an order it relies on.
#[test]
fn a_trimmed_row_is_carried_to_the_rows_below_that_reach_its_material() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let clamp = box_mesh(Point3::new(-0.5, 0.25, 0.0), Point3::new(0.5, 2.5, 1.5));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, &clamp, 0.0)
        .unwrap();
    let mut env = env(&bvh, &scene, &assembly, &Admissible::All);
    // Rows along x in the air above the part: the upper one meets the
    // clamp; the two below step away from it.
    let row = |id: u32, y: f64, z: f64| Pass::Poses {
        info: PassInfo::cut(id, z),
        samples: (-8..=8)
            .map(|i| PoseSample {
                tag: MoveTag {
                    pass: Some(id),
                    ..MoveTag::default()
                },
                ..explicit(Point3::new(0.5 * f64::from(i), y, z))
            })
            .collect(),
    };
    let pattern = Passes(vec![row(0, 0.0, 1.0), row(1, -0.6, 0.5), row(2, -1.7, 0.5)]);
    let mut job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let refusal = resolve(&job, &env).unwrap_err();
    assert_eq!(refusal.kind, PlanErrorKind::CollisionUnresolved);

    job.collision_response = CollisionResponse::Trim;
    let trimmed = resolve(&job, &env).unwrap();
    let (linked, carried) = ResolvedOperation::carried(
        &job,
        &mut env,
        &DirectRetractLinker,
        &PlanOptions::default(),
    )
    .unwrap();
    assert!(linked.omitted.is_empty());
    let path = linked.path;
    let extents = |resolved: &ResolvedOperation, id: u32| -> Vec<[f64; 2]> {
        resolved
            .passes
            .iter()
            .filter(|pass| pass.info.id == id)
            .map(|pass| [pass.samples[0].tip.x, pass.samples.last().unwrap().tip.x])
            .collect()
    };
    let upper = extents(&trimmed, 0);
    let [[start, left], [right, end]] = upper[..] else {
        panic!("the clamp splits the upper row: {upper:?}");
    };
    assert_eq!([start, end], [-4.0, 4.0]);
    assert!(left < -0.5 && right > 0.5, "{upper:?}");
    assert_eq!(extents(&carried, 0), [[-4.0, left]]);
    assert_eq!(extents(&trimmed, 1), [[-4.0, 4.0]]);
    // The cutter of the row 0.6 mm below overlaps a cutter on what the upper
    // row leaves within a cutter diameter, with a chord error allowance.
    let reach: f64 = 1.0 + 2e-3;
    let spread = (reach * reach - 0.6 * 0.6).sqrt();
    let [[start, stop]] = extents(&carried, 1)[..] else {
        panic!("the row below keeps one stretch");
    };
    assert_eq!(start, -4.0);
    assert!((stop - (left - spread)).abs() < 1e-9, "{stop}");
    assert_eq!(extents(&carried, 2), [[-4.0, 4.0]]);
    assert_checked_fixed_path(&path, &scene, &assembly);
    // The upper row is cut before the row below that relies on it.
    let passes: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind == MoveKind::Cut)
        .filter_map(|motion| motion.tag.pass)
        .collect();
    let last_upper = passes.iter().rposition(|&pass| pass == 0).unwrap();
    let first_lower = passes.iter().position(|&pass| pass == 1).unwrap();
    assert!(last_upper < first_lower, "{passes:?}");
}

#[test]
fn fixture_trim_preserves_selected_explicit_contact_chords() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let fixture = box_mesh(Point3::new(-0.5, 0.25, 0.0), Point3::new(0.5, 2.5, 1.5));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &fixture, 0.0)
        .unwrap();
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let samples = [-4.0, 4.0].map(|x| {
        let tip = Point3::new(x, 0.0, 0.0);
        PoseSample {
            contact: Some(Contact {
                point: tip,
                normal: Unit3::Z,
            }),
            tag: MoveTag {
                pass: Some(17),
                ..MoveTag::default()
            },
            ..explicit(tip)
        }
    });
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(17, 0.0),
        samples: samples.to_vec(),
    }]);
    let selection = Selection {
        target: Target::Faces(vec![FaceId(42)]),
        slope: Some((0.0, 0.1)),
        ..Selection::default()
    };
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let job = job.with_selection(&selection);
    let resolved = resolve_with_options(&job.as_input(), &env, &PlanOptions::for_setup()).unwrap();
    assert_eq!(resolved.fixture_leftovers, ["vise jaw"]);
    let [left, right] = resolved.passes.as_slice() else {
        panic!("expected two pieces, got {}", resolved.passes.len());
    };
    assert_eq!(left.split_after, Some(SplitReason::FixtureAvoid));
    assert_eq!(right.split_before, Some(SplitReason::FixtureAvoid));
    assert_eq!(left.samples.first(), Some(&samples[0]));
    assert_eq!(right.samples.last(), Some(&samples[1]));
    assert!(left.samples.last().unwrap().contact.is_none());
    assert!(right.samples.first().unwrap().contact.is_none());
    for piece in [left, right] {
        for pair in piece.samples.windows(2) {
            assert_checked_line(&scene, &assembly, tool_pose(&pair[0]), tool_pose(&pair[1]));
        }
    }
}

/// A shank whose flat underside runs along the top of a clamp touches it
/// and clears it nowhere: no pose has a witness short of the bare margin and
/// none proves the margin. Trimming used to sweep each such chord at the
/// bare margin first, refining an exact distance at every pose. A profile
/// that passed a clamp this way took minutes to plan. The reserved margin
/// decides the same chords at once.
#[test]
fn fixture_trim_decides_motion_that_touches_a_fixture_in_seconds() {
    let (part, chart) = (flat_part(), chart());
    // The shank's underside is 4 mm above the tip, level with the clamp.
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 4.0).unwrap(),
        AssemblyGeometry {
            stickout: 7.0,
            shank_diameter: 3.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let clamp = box_mesh(Point3::new(1.0, -2.0, 0.0), Point3::new(4.0, 2.0, 4.0));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, &clamp, 0.0)
        .unwrap();
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let pattern = Passes(
        (0..4)
            .map(|pass| Pass::Poses {
                info: PassInfo::cut(pass, 0.0),
                samples: [-4.0, 4.0]
                    .map(|y| explicit(Point3::new(-0.1 * f64::from(pass), y, 0.0)))
                    .to_vec(),
            })
            .collect(),
    );
    let selection = Selection::default();
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let job = job.with_selection(&selection);
    let started = std::time::Instant::now();
    let resolved = resolve_with_options(&job.as_input(), &env, &PlanOptions::for_setup()).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(resolved.fixture_leftovers, ["clamp"]);
    // Only motion beside the clamp is kept.
    assert!(!resolved.passes.is_empty());
    for pass in &resolved.passes {
        for sample in &pass.samples {
            assert!(
                sample.tip.y.abs() > 2.0,
                "kept {:?} over the clamp",
                sample.tip
            );
        }
    }
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "trimming four passes that touch a clamp took {elapsed:?}"
    );
}

fn tool_pose(sample: &PoseSample) -> ToolPose {
    ToolPose {
        tip: sample.tip,
        axis: sample.axis,
    }
}

fn explicit(tip: Point3) -> PoseSample {
    PoseSample {
        tip,
        axis: Unit3::Z,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(100.0),
        contact: Some(Contact {
            point: tip - 0.25 * Vec3::Z,
            normal: Unit3::Z,
        }),
        tag: MoveTag::default(),
    }
}

#[test]
fn planar_certificate_refuses_a_holder_crossing_between_clear_stations() {
    use chipwise_tools::{Holder, HolderSegment};
    let holder = Holder {
        segments: vec![HolderSegment {
            height: 2.0,
            lower_diameter: 4.0,
            upper_diameter: 4.0,
        }],
        ..Holder::default()
    };
    let cutter = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 1.0 }, 4.0).unwrap(),
        AssemblyGeometry {
            stickout: 7.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        Some(&holder),
    )
    .unwrap();
    let part = flat_part();
    let bvh = Bvh::new(&part);
    let chart = chart();
    let samples: Vec<_> = [-5.0, -4.0, 4.0, 5.0]
        .into_iter()
        .map(|x| explicit(Point3::new(x, 0.0, 1.0)))
        .collect();
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(0, 1.0),
        samples,
    }]);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let fixture = box_mesh(Point3::new(-0.2, 1.5, 8.2), Point3::new(0.2, 2.5, 9.8));
    let mut scene = scene(&part);
    assert!(resolve(&job, &env(&bvh, &scene, &cutter, &Admissible::All)).is_ok());
    // The cutter and shank miss this fixture even at the centre of the
    // chord. The holder, spanning Z 8–10, crosses its near face.
    scene
        .add_mesh(
            "fixture at holder height",
            ObstacleKind::Fixture,
            &fixture,
            0.0,
        )
        .unwrap();
    let error = resolve(&job, &env(&bvh, &scene, &cutter, &Admissible::All)).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert!(matches!(error.kind, PlanErrorKind::CollisionUnresolved));
}

#[test]
fn planar_boundary_separation_does_not_clear_an_open_mesh_burial() {
    let (part, cutter, chart) = (flat_part(), ball(), chart());
    let closed = box_mesh(Point3::new(-8.0, -8.0, 0.0), Point3::new(8.0, 8.0, 12.0));
    let fixture = mesh(
        closed.vertices().to_vec(),
        closed
            .triangles()
            .iter()
            .enumerate()
            .filter_map(|(i, &face)| (!matches!(i, 2 | 3)).then_some(face))
            .collect(),
    );
    assert!(!fixture.is_closed());
    let bvh = Bvh::new(&part);
    let mut scene = scene(&part);
    scene
        .add_mesh(
            "open surrounding fixture",
            ObstacleKind::Fixture,
            &fixture,
            0.0,
        )
        .unwrap();
    let samples = [-2.0, 0.0, 2.0]
        .into_iter()
        .map(|x| explicit(Point3::new(x, 0.0, 1.0)))
        .collect();
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(0, 1.0),
        samples,
    }]);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let error = resolve(&job, &env(&bvh, &scene, &cutter, &Admissible::All)).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert!(matches!(error.kind, PlanErrorKind::CollisionUnresolved));
}

#[test]
fn axis_contract_checks_each_pass_and_each_solved_sample() {
    use chipwise_camcore::axis::AxisStack;
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let first = Point3::new(-4.0, 0.0, 0.25);
    let last = Point3::new(4.0, 0.0, 0.25);
    let mut mixed = linear_guide();
    mixed.0.push(Pass::Poses {
        info: PassInfo::cut(29, 0.25),
        samples: vec![
            explicit(first),
            PoseSample {
                axis: Unit3::X,
                ..explicit(last)
            },
        ],
    });
    let conflict = |passes: &Passes, policy: &dyn AxisPolicy| {
        let err = resolve(&op(&chart, passes, policy), &env).unwrap_err();
        assert_eq!(err.stage, Stage::AxisPolicy);
        assert!(matches!(err.kind, PlanErrorKind::AxisPolicyConflict));
        err.location
    };
    assert_eq!(conflict(&mixed, &ChartNormal), Some(first));
    let fixed = Fixed(Unit3::Z);
    assert_eq!(conflict(&mixed, &AxisStack::new(&fixed)), Some(last));
    let limited = AxisStack::new(&fixed).max_tilt_from(Unit3::Z, 0.1).unwrap();
    assert_eq!(conflict(&mixed, &limited), Some(first));
    let solver = AxisStack::new(&SolverAxes)
        .max_tilt_from(Unit3::Z, 0.1)
        .unwrap();
    for policy in [&SolverAxes as &dyn AxisPolicy, &solver] {
        assert_eq!(conflict(&mixed, policy), Some(Point3::new(-4.0, 0.0, -1.0)));
    }
}

#[test]
fn explicit_poses_keep_supplied_geometry_and_check_between_sample_clearance() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let jaw = box_mesh(Point3::new(-0.25, 0.25, 0.25), Point3::new(0.25, 1.0, 1.5));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    let samples = vec![
        explicit(Point3::new(-4.0, 0.0, 0.25)),
        explicit(Point3::new(4.0, 0.0, 0.25)),
    ];
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(29, -1.0),
        samples: samples.clone(),
    }]);
    // Contact location would lower the tip by 0.25 mm.
    let job = op(&chart, &pattern, &SolverAxes);
    let admissible = Admissible::Single(Unit3::Z);
    let result = {
        let mut env = env(&bvh, &scene, &assembly, &admissible);
        let resolved = resolve(&job, &env).unwrap();
        assert_checked_fixed_path(
            &plan(&job, &mut env, &DirectRetractLinker).unwrap().path,
            &scene,
            &assembly,
        );
        resolved
    };
    let mut expected = samples;
    for sample in &mut expected {
        sample.tag.pass = Some(29);
    }
    assert_eq!(result.passes[0].samples, expected);

    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    let env = env(&bvh, &scene, &assembly, &admissible);
    let err = resolve(&job, &env).unwrap_err();
    assert_eq!(err.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(err.stage, Stage::Clearance);
    assert!(err.location.unwrap().abs().x < 0.75);
}

#[test]
fn explicit_retraces_preserve_motion_and_new_link_chords_check_the_scene() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let jaw = box_mesh(
        Point3::new(-0.15, -0.15, 0.45),
        Point3::new(0.15, 0.15, 1.5),
    );
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let a = Point3::new(-2.0, -1.0, 0.25);
    let b = Point3::new(-2.0, 1.0, 0.25);
    let c = Point3::new(2.0, 1.0, 0.25);
    let retrace = |targets: &[Point3]| {
        let samples = [a, b, c]
            .into_iter()
            .map(explicit)
            .chain(targets.iter().copied().map(|tip| {
                let mut sample = explicit(tip);
                sample.kind = MoveKind::Link;
                sample
            }))
            .collect();
        Passes(vec![Pass::Poses {
            info: PassInfo::cut(29, 0.25),
            samples,
        }])
    };
    let pattern = retrace(&[b, a]);
    let mut job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let fast = resolve(&job, &env).unwrap();
    let fail = [CollisionResponse::Fail];
    job.collision_response = CollisionResponse::Sequence(&fail);
    assert_eq!(fast, resolve(&job, &env).unwrap());
    assert_eq!(fast.passes[0].samples.len(), 5);

    let pattern = retrace(&[a]);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let failure = resolve(&job, &env).unwrap_err();
    assert_eq!(failure.stage, Stage::Clearance);
    assert_eq!(failure.kind, PlanErrorKind::CollisionUnresolved);
    assert!(failure.location.unwrap().abs().x < 0.75);
}

#[derive(Default)]
struct Progress(Mutex<Vec<(f64, Stage)>>);

impl ProgressSink for Progress {
    fn report(&self, fraction: f64, stage: Stage) {
        self.0.lock().unwrap().push((fraction, stage));
    }
}

#[test]
fn progress_is_monotone_and_cancellation_stops_before_generation() {
    let (part, assembly, chart, pattern) = (flat_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let progress = Progress::default();
    let mut env = env(&bvh, &scene, &assembly, &Admissible::All);
    env.progress = Some(&progress);
    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    assert!(!path.spans.is_empty());
    let entries = progress.0.lock().unwrap();
    assert_eq!(entries.first(), Some(&(0.0, Stage::Pattern)));
    assert_eq!(entries.last(), Some(&(1.0, Stage::Validation)));
    assert!(entries.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    drop(entries);
    env.cancellation.clone().cancel();
    let error = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(error.stage, Stage::Pattern);
    assert_eq!(error.kind, PlanErrorKind::Cancelled);
}

#[test]
fn direct_linker_checks_clearance_for_orientation_changes() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let tilted = Unit3::new(Vec3::new(0.0, 0.10, 1.0)).unwrap();
    let from = |x| explicit(Point3::new(x, 0.0, 0.25));
    let to = |x| PoseSample {
        axis: tilted,
        ..from(x)
    };
    let pattern = Passes(vec![
        Pass::Poses {
            info: PassInfo::cut(0, 0.0),
            samples: vec![from(-4.0), from(-2.0)],
        },
        Pass::Poses {
            info: PassInfo::cut(1, 0.0),
            samples: vec![to(2.0), to(4.0)],
        },
    ]);
    let (job, mut env) = (
        op(&chart, &pattern, &SolverAxes),
        env(&bvh, &scene, &assembly, &Admissible::All),
    );
    let path = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    let reposition: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| {
            if let Span::Reposition { from, to, via, .. } = span {
                Some((from, to, via))
            } else {
                None
            }
        })
        .collect();
    let [(from, to, chipwise_toolpath::Clearance::Plane { point, normal })] = reposition.as_slice()
    else {
        panic!("expected one reposition across a clearance plane, got {reposition:?}");
    };
    assert_eq!(from.axis, Unit3::Z);
    assert_eq!(to.axis, tilted);
    for tip in [from.tip, to.tip] {
        assert!((tip - *point).dot(normal.get()) > 0.0);
    }
    assert_checked_line(
        &scene,
        &assembly,
        ToolPose {
            tip: from.tip,
            axis: from.axis,
        },
        ToolPose {
            tip: to.tip,
            axis: to.axis,
        },
    );
}

#[test]
fn direct_linker_refuses_a_blocked_traverse_after_clear_cuts() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let jaw = box_mesh(Point3::new(-0.2, -0.5, 1.0), Point3::new(0.2, 0.5, 3.0));
    let (bvh, mut scene) = (Bvh::new(&part), scene(&part));
    scene
        .add_mesh("vise jaw", ObstacleKind::Fixture, &jaw, 0.0)
        .unwrap();
    let row = |id, from, to| Pass::Poses {
        info: PassInfo::cut(id, 0.0),
        samples: [from, to]
            .map(|x| explicit(Point3::new(x, 0.0, 0.25)))
            .to_vec(),
    };
    let pattern = Passes(vec![row(0, -4.0, -2.0), row(1, 2.0, 4.0)]);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let mut env = env(&bvh, &scene, &assembly, &Admissible::All);
    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 2);
    let err = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(err.stage, Stage::Linking);
    assert_eq!(err.kind, PlanErrorKind::CollisionUnresolved);
    let point = err.location.unwrap();
    assert!(point.x.abs() < 0.7 && point.z >= 2.0, "{point:?}");
}

fn locate_fixed_step(bvh: &Bvh<'_>, assembly: &Assembly, pattern: &Passes) -> AdaptivePath {
    let Pass::Guide { path, .. } = &pattern.0[0] else {
        panic!("expected a part-frame guide");
    };
    // The plane floor is -1 mm, the step top is +2 mm, and the approach margin is 2 mm.
    let guide = Guide {
        path,
        axes: GuideAxes::Fixed(Unit3::Z),
        projection: GuideProjection::ToolAxis,
        t_min: 0.0,
        t_max: 5.0,
    };
    Locator::new(bvh, assembly.cutter(), 0.0, &BUDGET)
        .unwrap()
        .sample_guide(&guide, &AdaptiveOptions::default(), &BUDGET)
        .unwrap()
}

#[test]
fn unresolved_intervals_break_cutting_passes() {
    let (part, chart, pattern) = (step_part(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let cutter = assembly(CutterShape::Flat { diameter: 1.0 });
    let adaptive = locate_fixed_step(&bvh, &cutter, &pattern);
    let unresolved: Vec<_> = adaptive
        .intervals
        .iter()
        .zip(adaptive.samples.windows(2))
        .filter_map(|(status, pair)| {
            matches!(status, AdaptiveInterval::Unresolved).then_some([pair[0].s, pair[1].s])
        })
        .collect();
    assert!(!unresolved.is_empty(), "{:?}", adaptive.stats);

    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let env = env(&bvh, &scene, &cutter, &Admissible::All);
    let resolved = resolve(&job, &env).unwrap();
    assert!(resolved.passes.iter().any(|pass| {
        [pass.split_before, pass.split_after].contains(&Some(SplitReason::ContactUnresolved))
    }));
    for pass in &resolved.passes {
        for chord in pass.guide_parameters.as_ref().unwrap().windows(2) {
            assert!(
                unresolved
                    .iter()
                    .all(|[a, b]| chord[1] <= *a || chord[0] >= *b),
                "retained chord {chord:?} crosses an unresolved interval {unresolved:?}"
            );
        }
    }
}

#[test]
fn contact_tolerance_records_the_locators_certified_bound() {
    let (part, cutter, chart, pattern) = (step_part(), ball(), chart(), linear_guide());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let adaptive = locate_fixed_step(&bvh, &cutter, &pattern);
    let certified = adaptive.stats.max_chord_deviation;
    let observed = adaptive.stats.max_observed_chord_deviation;
    assert!(
        certified > 1e-5 && certified - observed > 1e-5,
        "{:?}",
        adaptive.stats
    );

    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let env = env(&bvh, &scene, &cutter, &Admissible::All);
    let used = resolve(&job, &env)
        .unwrap()
        .tolerance
        .used(ToleranceStage::Contact);
    assert!(
        (used - certified).abs() < 1e-12,
        "used {used}, certified {certified}, observed {observed}"
    );
}

#[test]
fn trims_pose_gouge_before_checking_the_chord() {
    let (part, assembly, chart) = (flat_part(), ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let first = Point3::new(-2.0, 0.0, -0.25);
    let clear = [Point3::new(-1.0, 0.0, 0.25), Point3::new(1.0, 0.0, 0.25)];
    let samples: Vec<_> = std::iter::once(first).chain(clear).map(explicit).collect();
    let pose = tool_pose(&samples[0]);
    assert!(clearance(&scene, &assembly, pose, 0.003).unwrap().ok);
    let report = gouge(&scene, &assembly, pose, 0.003).unwrap();
    assert!(report.lower_bound < -BUDGET.total(), "{report:?}");
    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(0, 0.0),
        samples,
    }]);
    let mut job = op(&chart, &pattern, &Fixed(Unit3::Z));
    job.collision_response = CollisionResponse::Trim;
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let resolved = resolve(&job, &env).unwrap();
    let [pass] = resolved.passes.as_slice() else {
        panic!("expected one retained piece");
    };
    assert_eq!(pass.split_before, Some(SplitReason::PoseCollision));
    assert_eq!(
        pass.samples
            .iter()
            .map(|sample| sample.tip)
            .collect::<Vec<_>>(),
        clear
    );
}

#[test]
fn explicit_cut_chord_checks_gouge_between_clear_poses() {
    let part = box_mesh(Point3::new(-0.3, -1.0, -1.0), Point3::new(0.3, 1.0, 0.4));
    let (assembly, chart) = (ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let samples = [-2.0, 2.0].map(|x| explicit(Point3::new(x, 0.0, 0.15)));
    let [from, to] = samples.each_ref().map(tool_pose);
    for pose in [from, to] {
        assert!(gouge(&scene, &assembly, pose, 0.003).unwrap().lower_bound >= -BUDGET.total());
    }
    assert_checked_line(&scene, &assembly, from, to);
    let motion = LinearMove::new(from, to, &assembly).unwrap();
    let options = SweepOptions {
        tolerance: BUDGET.total(),
        ..SweepOptions::default()
    };
    let direct = swept_gouge(&scene, &assembly, &motion, options).unwrap();
    assert!(
        matches!(direct.status, SweepStatus::Violation { .. }),
        "{direct:?}"
    );

    let pattern = Passes(vec![Pass::Poses {
        info: PassInfo::cut(0, 0.0),
        samples: samples.to_vec(),
    }]);
    let job = op(&chart, &pattern, &Fixed(Unit3::Z));
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let error = resolve(&job, &env).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.location.unwrap().x.abs() < 0.5, "{error}");
}

#[test]
fn fixed_explicit_path_uses_planar_certificate_and_falls_back_at_a_blocked_chord() {
    use chipwise_camcore::pipeline::{PlanOptions, resolve_with_stats};

    let part = box_mesh(Point3::new(-0.1, -1.0, -1.0), Point3::new(0.1, 1.0, 0.4));
    let (assembly, chart) = (ball(), chart());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let env = env(&bvh, &scene, &assembly, &Admissible::All);
    let run = |points: Vec<Point3>| {
        let samples = points.into_iter().map(explicit).collect();
        let pattern = Passes(vec![Pass::Poses {
            info: PassInfo::cut(0, 0.0),
            samples,
        }]);
        let job = op(&chart, &pattern, &Fixed(Unit3::Z));
        resolve_with_stats(&job, &env, &PlanOptions::default())
    };
    let clear: Vec<_> = (0..=24)
        .map(|i| Point3::new(-2.0 + 0.05 * f64::from(i), 0.0, 2.0))
        .collect();
    let (resolved, stats) = run(clear.clone()).unwrap();
    assert_eq!(resolved.passes[0].samples.len(), clear.len());
    assert_eq!(stats.work.planar_path_chords, clear.len() - 1);
    assert_eq!(stats.work.pose_clearance_checks, 0);
    assert_eq!(stats.work.swept_checks, 0);

    let mut blocked = clear;
    blocked.extend((-8..=8).map(|i| Point3::new(0.1 * f64::from(i), 0.0, 0.15)));
    let error = run(blocked).unwrap_err();
    assert_eq!(error.stage, Stage::Clearance);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.location.unwrap().x.abs() < 0.65, "{error}");
}

#[path = "pipeline/axis_refinement.rs"]
mod axis_refinement;

/// A job and its twin, the same work planned in a part frame moved by a
/// rigid transform: resolution samples both alike, so each pose of the twin
/// is the job's own, moved.
mod guide {
    use chipwise_camcore::{chart::CylinderChart, pattern::ChartPath, pipeline::Projection};
    use chipwise_geom::{Point2, PointIn, UnitIn, plane2d::Seg2};
    use chipwise_stockview::{AnalyticStock, StockBlank, StockView};

    use super::*;

    /// A part frame moved within itself.
    #[derive(Clone, Copy)]
    pub(super) struct Moved {
        rotation: DQuat,
        shift: Vec3,
    }

    impl Moved {
        fn twin(self) -> Rigid<Part, Part> {
            Rigid::from_rotation_translation(self.rotation, self.shift).unwrap()
        }

        pub(super) fn point(self, point: Point3) -> Point3 {
            self.twin().apply_point(PointIn::new(point)).into_inner()
        }

        pub(super) fn unit(self, unit: Unit3) -> Unit3 {
            self.twin().apply_unit(UnitIn::new(unit)).into_inner()
        }

        pub(super) fn mesh(self, mesh: &TriMesh) -> TriMesh {
            mesh.transformed(&self.twin()).unwrap()
        }

        /// The plane of [chart], moved.
        fn plane(self) -> PlaneChart {
            PlaneChart::new(
                Rigid::<Chart, Part>::from_rotation_translation(self.rotation, self.shift).unwrap(),
            )
        }

        /// The cylinder about +X through `origin` with arc zero facing +Z,
        /// moved.
        pub(super) fn cylinder(self, origin: Point3, radius: f64) -> CylinderChart {
            let (axis, seam) = (self.unit(Unit3::X), self.unit(Unit3::Z));
            CylinderChart::with_seam(self.point(origin), axis, radius, seam).unwrap()
        }
    }

    /// The frame as it is, then frames materially different from it: its
    /// axes permuted exactly, and three turned about no axis of the part
    /// and shifted off the origin.
    pub(super) fn frames() -> Vec<Moved> {
        let about = |axis: Vec3, angle: f64| DQuat::from_axis_angle(axis.normalize(), angle);
        [
            (DQuat::IDENTITY, Vec3::ZERO),
            (DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5), Vec3::ZERO),
            (
                about(Vec3::new(1.0, 2.0, 3.0), 0.7),
                Vec3::new(12.5, -7.25, 3.0),
            ),
            (
                about(Vec3::new(-2.0, 1.0, 0.5), 2.1),
                Vec3::new(-40.0, 15.0, 80.0),
            ),
            (
                about(Vec3::new(0.3, -1.0, 2.0), 1.3),
                Vec3::new(3.0, 250.0, -9.5),
            ),
        ]
        .map(|(rotation, shift)| Moved { rotation, shift })
        .to_vec()
    }

    /// A plate with its top at the chart level, wide enough for each row
    /// below to stay on one of the top's two triangles.
    fn plate() -> TriMesh {
        box_mesh(Point3::new(-8.0, -5.0, -3.0), Point3::new(8.0, 5.0, 0.0))
    }

    /// The tip and tool axis of every resolved pose, piece by piece.
    pub(super) fn poses(resolved: &ResolvedOperation) -> Vec<Vec<(Point3, Unit3)>> {
        resolved
            .passes
            .iter()
            .map(|pass| {
                pass.samples
                    .iter()
                    .map(|sample| (sample.tip, sample.axis))
                    .collect()
            })
            .collect()
    }

    /// Every pose of `twin` is the reference's moved into `frame`, within
    /// roundoff of the coordinates either reaches.
    pub(super) fn assert_moved(
        reference: &[Vec<(Point3, Unit3)>],
        twin: &[Vec<(Point3, Unit3)>],
        frame: Moved,
        context: &str,
    ) {
        let counts =
            |pieces: &[Vec<(Point3, Unit3)>]| pieces.iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(
            counts(reference),
            counts(twin),
            "{context}: poses in each piece"
        );
        let shift = frame.shift.abs().max_element();
        for ((tip, axis), (moved_tip, moved_axis)) in
            reference.iter().flatten().zip(twin.iter().flatten())
        {
            let limit = 1e-9 * (1.0 + tip.abs().max_element() + shift);
            let off = frame.point(*tip).distance(*moved_tip);
            assert!(
                off <= limit,
                "{context}: tip {moved_tip:?} is {off:e} mm off {tip:?} moved"
            );
            let turned = frame.unit(*axis).angle_to(moved_axis);
            assert!(
                turned <= 1e-9,
                "{context}: axis at {tip:?} is {turned:e} rad off"
            );
        }
    }

    /// Eight millimetres of guide in a flat top is eight of the locator's
    /// millimetre spacings: nine poses a millimetre apart with the ball on
    /// the top, in every frame, though the length read from moved
    /// coordinates comes out an ulp either side of eight. Ten micrometres
    /// more is longer than eight spacings in every frame, and takes nine.
    #[test]
    fn a_whole_number_of_spacings_takes_that_many_intervals_in_every_frame() {
        let assembly = ball();
        let row = |frame: Moved, length: f64| {
            let part = frame.mesh(&plate());
            let (bvh, scene) = (Bvh::new(&part), scene(&part));
            let chart = frame.plane();
            let ends = [-4.0, -4.0 + length].map(|x| frame.point(Point3::new(x, -3.0, -1.0)));
            let pattern = guide(&ends);
            let policy = Fixed(frame.unit(Unit3::Z));
            let env = env(&bvh, &scene, &assembly, &Admissible::All);
            poses(&resolve(&op(&chart, &pattern, &policy), &env).unwrap())
        };
        let on_top = |length: f64, intervals: u32| -> Vec<(Point3, Unit3)> {
            (0..=intervals)
                .map(|i| -4.0 + length * f64::from(i) / f64::from(intervals))
                .map(|x| (Point3::new(x, -3.0, 0.0), Unit3::Z))
                .collect()
        };
        for (index, frame) in frames().into_iter().enumerate() {
            for (length, intervals) in [(8.0, 8), (8.00001, 9)] {
                let context = format!("frame {index}, {length} mm");
                assert_moved(
                    &[on_top(length, intervals)],
                    &row(frame, length),
                    frame,
                    &context,
                );
            }
        }
    }

    /// Two spacings of a line along a cylinder chart, lifted from chart
    /// coordinates and cast along the chart's outward direction onto a flat
    /// top: three poses in every frame.
    #[test]
    fn a_chart_line_of_whole_spacings_takes_that_many_intervals_in_every_frame() {
        let (assembly, plane) = (ball(), chart());
        // Along the axis, which lies ten millimetres under the top.
        let pattern = Passes(vec![Pass::Chart {
            info: PassInfo::cut(0, -0.5),
            path: ChartPath::new(vec![Seg2::Line {
                from: Point2::new(-1.0, 0.0),
                to: Point2::new(1.0, 0.0),
            }]),
            projection: Some(Projection::ChartNormal),
        }]);
        let on_top = [-1.0, 0.0, 1.0].map(|x| (Point3::new(x, -3.0, 0.0), Unit3::Z));
        for (index, frame) in frames().into_iter().enumerate() {
            let part = frame.mesh(&plate());
            let (bvh, scene) = (Bvh::new(&part), scene(&part));
            let cylinder = frame.cylinder(Point3::new(0.0, -3.0, -10.0), 10.0);
            let mut job = op(&plane, &pattern, &ChartNormal);
            job.chart = &cylinder;
            job.depth = -0.5;
            let env = env(&bvh, &scene, &assembly, &Admissible::All);
            let resolved = poses(&resolve(&job, &env).unwrap());
            assert_moved(
                &[on_top.to_vec()],
                &resolved,
                frame,
                &format!("frame {index}"),
            );
        }
    }

    /// Two millimetres of check-only guide under a selection is eight of
    /// its quarter millimetre stations: nine poses in every frame.
    #[test]
    fn selection_stations_of_whole_spacings_are_alike_in_every_frame() {
        let assembly = ball();
        let selection = Selection {
            height: Some((0.5, 2.0)),
            ..Selection::default()
        };
        let above: Vec<_> = (0..=8)
            .map(|i| -1.0 + 0.25 * f64::from(i))
            .map(|x| (Point3::new(x, -3.0, 1.0), Unit3::Z))
            .collect();
        for (index, frame) in frames().into_iter().enumerate() {
            let part = frame.mesh(&plate());
            let (bvh, scene) = (Bvh::new(&part), scene(&part));
            let chart = frame.plane();
            let pattern = guide(&[-1.0, 1.0].map(|x| frame.point(Point3::new(x, -3.0, 1.0))));
            let policy = Fixed(frame.unit(Unit3::Z));
            let mut job = op(&chart, &pattern, &policy);
            job.projection = Projection::CheckOnly;
            let env = env(&bvh, &scene, &assembly, &Admissible::All);
            let resolved = resolve(&job.with_selection(&selection).as_input(), &env).unwrap();
            assert_moved(
                &[above.clone()],
                &poses(&resolved),
                frame,
                &format!("frame {index}"),
            );
        }
    }

    /// An arc across a flat top about an axis ten millimetres under it, the
    /// ball leaning with the chart: each tip is where a ball leaning that
    /// far rests on the top. The cast that locates it meets the part alone,
    /// so the arc is sampled the same in a blank far larger than the part
    /// as in none, and in every frame, whose box round that blank differs.
    #[test]
    fn a_located_arc_is_sampled_alike_whatever_blank_or_frame_holds_it() {
        const BALL_RADIUS: f64 = 0.5;
        let (assembly, plane, plate) = (ball(), chart(), plate());
        let pattern = Passes(vec![Pass::Chart {
            info: PassInfo::cut(0, -0.5),
            path: ChartPath::new(vec![Seg2::Line {
                from: Point2::new(7.0, -3.4),
                to: Point2::new(7.0, 3.4),
            }]),
            projection: Some(Projection::ChartNormal),
        }]);
        let arc = |frame: Moved, blank: bool| {
            let part = frame.mesh(&plate);
            let (bvh, scene) = (Bvh::new(&part), scene(&part));
            let cylinder = frame.cylinder(Point3::new(0.0, 0.0, -10.0), 10.0);
            let stock = AnalyticStock::new(
                StockBlank::Cylinder {
                    start: frame.point(Point3::new(-60.0, 0.0, -1.5)),
                    end: frame.point(Point3::new(60.0, 0.0, -1.5)),
                    radius: 40.0,
                },
                BUDGET.total(),
            )
            .unwrap();
            let mut job = op(&plane, &pattern, &ChartNormal);
            job.chart = &cylinder;
            job.depth = -0.5;
            let env = PlanEnv {
                stock: blank.then_some(&stock as &dyn StockView),
                ..env(&bvh, &scene, &assembly, &Admissible::All)
            };
            poses(&resolve(&job, &env).unwrap())
        };
        let frames = frames();
        let reference = arc(frames[0], false);
        let [piece] = reference.as_slice() else {
            panic!("the arc stays on the top in one piece: {reference:?}");
        };
        assert!(piece.len() > 2, "{piece:?}");
        for (tip, axis) in piece {
            let rests = BALL_RADIUS * (1.0 - axis.get().z);
            assert!(
                (tip.x - 7.0).abs() < 1e-6 && (tip.z - rests).abs() < 1e-6,
                "tip {tip:?} leaning {axis:?}"
            );
        }
        let lean = |pose: &(Point3, Unit3)| pose.1.get().y.asin();
        let [first, last] = [&piece[0], &piece[piece.len() - 1]].map(lean);
        assert!(
            (first - 0.34).abs() < 1e-9 && (last + 0.34).abs() < 1e-9,
            "{first} {last}"
        );
        for (index, frame) in frames.into_iter().enumerate() {
            for blank in [false, true] {
                let context = format!("frame {index}, blank {blank}");
                assert_moved(&reference, &arc(frame, blank), frame, &context);
            }
        }
    }
}

/// Orientation sampled along a guide and its twin in a moved part frame.
mod orientation {
    use std::f64::consts::TAU;

    use chipwise_camcore::{
        axis::{AxisCtx, AxisFreedom, AxisRequest, PassPoint},
        pattern::ChartPath,
        pipeline::Projection,
    };
    use chipwise_geom::{Point2, plane2d::Seg2};

    use super::{
        guide::{Moved, assert_moved, frames, poses},
        *,
    };

    const BAR: f64 = 2.8;
    const RING: f64 = 1.7;
    const OFFSET: f64 = 0.3;

    /// The chart's outward direction turned about the cylinder's axis until
    /// the tool's axis line passes that axis `OFFSET` mm to the side.
    struct Offset {
        origin: Point3,
        along: Unit3,
    }

    impl AxisPolicy for Offset {
        fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
            let along = self.along.get();
            let from = at.guide - self.origin;
            let radius = (from - along * from.dot(along)).length();
            let turn = DQuat::from_axis_angle(along, -(OFFSET / radius).asin());
            AxisRequest::new(
                Unit3::new(turn * at.chart_normal.get()).unwrap(),
                AxisFreedom::Flexible,
            )
        }
    }

    /// The policy's own axis at a point of the unmoved frame.
    fn offset_axis(at: Point3) -> Unit3 {
        let radial = Vec3::new(0.0, at.y, at.z);
        let turn = DQuat::from_rotation_x(-(OFFSET / radial.length()).asin());
        Unit3::new(turn * radial).unwrap()
    }

    /// A ring round a cylinder chart under a policy that turns the tool
    /// further on the chords of the lifted ring than at their ends. The
    /// axis at each pose, and halfway between each two, is within the
    /// orientation share of the policy there, and the poses are the same
    /// in every frame.
    #[test]
    fn a_policy_field_is_sampled_alike_in_every_part_frame() {
        let (assembly, plane) = (ball(), chart());
        // Clear of every pose, and moved with the frame.
        let far = box_mesh(Point3::splat(-52.0), Point3::splat(-51.0));
        let pattern = Passes(vec![Pass::Chart {
            info: PassInfo::cut(0, RING - BAR),
            path: ChartPath::new(vec![Seg2::Line {
                from: Point2::new(1.0, 0.0),
                to: Point2::new(1.0, TAU * BAR),
            }]),
            projection: Some(Projection::CheckOnly),
        }]);
        let ring = |frame: Moved| {
            let part = frame.mesh(&far);
            let (bvh, scene) = (Bvh::new(&part), scene(&part));
            let cylinder = frame.cylinder(Point3::ZERO, BAR);
            let policy = Offset {
                origin: frame.point(Point3::ZERO),
                along: frame.unit(Unit3::X),
            };
            let mut job = op(&plane, &pattern, &policy);
            job.chart = &cylinder;
            job.depth = RING - BAR;
            let env = env(&bvh, &scene, &assembly, &Admissible::All);
            poses(&resolve(&job, &env).unwrap())
        };
        let frames = frames();
        let reference = ring(frames[0]);
        let [piece] = reference.as_slice() else {
            panic!("the ring is one piece: {reference:?}");
        };
        let share = BUDGET.share(ToleranceStage::Orientation);
        for pair in piece.windows(2) {
            let [(from, a), (to, b)] = [pair[0], pair[1]];
            let halfway = Unit3::new(a.get() + b.get()).unwrap();
            for (axis, at) in [(a, from), (halfway, from.lerp(to, 0.5)), (b, to)] {
                let error = assembly.reach() * axis.angle_to(&offset_axis(at));
                assert!(error <= share, "{error} mm off the policy at {at:?}");
            }
        }
        for (index, frame) in frames.into_iter().enumerate() {
            assert_moved(&reference, &ring(frame), frame, &format!("frame {index}"));
        }
    }
}
