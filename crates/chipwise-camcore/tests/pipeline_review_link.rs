use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use chipwise_camcore::{
    axis::{Admissible, Fixed, SolverAxes},
    chart::PlaneChart,
    link::{LinkOptions, StandardLinker},
    pattern::{ContourPath, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CheckedPasses, CollisionResponse, DirectRetractLinker, Linked, Linker, MoveFeeds, OpInput,
        PlanEnv, PlanError, PlanErrorKind, PlanOptions, PlanWork, Projection, ResolvedOperation,
        ResolvedPass, ResolvedPasses, SplitReason, Stage, link_resolved, plan, resolve,
    },
    select::{Avoid, AvoidGeometry, Selection},
};
use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, SweepOptions, SweepStatus, ToolPose, swept_clearance,
    swept_gouge,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Curve3, FaceId, FaceInfo, Point2, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat,
    plane2d::{Contour2, Seg2},
    tolerance::{ToleranceBudget, ToleranceUse},
};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const CLEARANCE_MARGIN: f64 = 2.0;

struct Rows(Vec<Pass>);

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

fn job<'a>(chart: &'a PlaneChart, pattern: &'a dyn Pattern) -> OpInput<'a> {
    OpInput {
        op: OpId("link safety".into()),
        tool: ToolId("ball".into()),
        chart,
        region: None,
        pattern,
        policy: &SolverAxes,
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 110.0,
            plunge: 60.0,
            ramp: 110.0,
            link: 180.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: CLEARANCE_MARGIN,
        parameters: Default::default(),
    }
}

fn env<'a>(bvh: &'a Bvh<'a>, scene: &'a ClearanceScene<'a>, assembly: &'a Assembly) -> PlanEnv<'a> {
    PlanEnv {
        pose_obstacles: None,
        part: bvh.mesh(),
        part_bvh: bvh,
        scene,
        assembly,
        admissible: &Admissible::All,
        tolerance: BUDGET,
        stock: None,
        cancellation: Default::default(),
        progress: None,
    }
}

fn chart() -> PlaneChart {
    PlaneChart::new(
        chipwise_geom::Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
    )
}

fn assembly(shape: CutterShape) -> Assembly {
    Assembly::new(
        Cutter::new(shape, 1.3).unwrap(),
        AssemblyGeometry {
            stickout: 7.0,
            shank_diameter: 0.2,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn corners(min: Point3, max: Point3) -> [Point3; 8] {
    let ring = [
        (min.x, min.y),
        (max.x, min.y),
        (max.x, max.y),
        (min.x, max.y),
    ];
    std::array::from_fn(|i| {
        let (x, y) = ring[i % 4];
        Point3::new(x, y, [min.z, max.z][i / 4])
    })
}

fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let vertices = corners(min, max).to_vec();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
    }
    let face = FaceId(0);
    let tags = vec![face; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        tags,
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

fn scene(part: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", part, 0.0, 0.0).unwrap();
    scene
}

fn row(id: u32, tips: [Point3; 2], axis: Unit3) -> Pass {
    Pass::Poses {
        info: PassInfo::cut(id, 0.0),
        samples: tips
            .map(|tip| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                contact: None,
                tag: Default::default(),
            })
            .to_vec(),
    }
}

#[test]
fn linker_rejects_an_axial_plunge_that_gouges_an_overhang() {
    let chart = chart();
    let assembly = assembly(CutterShape::Lollipop {
        diameter: 1.0,
        neck_diameter: 0.2,
    });
    let roof = box_mesh(Point3::new(-1.0, 0.2, 2.5), Point3::new(1.0, 1.5, 2.75));
    let (bvh, scene) = (Bvh::new(&roof), scene(&roof));
    let mut env = env(&bvh, &scene, &assembly);
    let start = Point3::new(-0.5, 0.0, 0.25);
    let pattern = Rows(vec![row(0, [start, Point3::new(0.5, 0.0, 0.25)], Unit3::Z)]);
    let job = job(&chart, &pattern);

    // The narrow neck and shank clear the shelf throughout the plunge.
    // The wider cutting head intersects it midway, so assembly clearance alone
    // does not protect the finished part here.
    let plunge = LinearMove::new(
        ToolPose {
            tip: Point3::new(start.x, start.y, 2.75 + CLEARANCE_MARGIN),
            axis: Unit3::Z,
        },
        ToolPose {
            tip: start,
            axis: Unit3::Z,
        },
        &assembly,
    )
    .unwrap();
    assert!(matches!(
        swept_clearance(&scene, &assembly, &plunge, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(matches!(
        swept_gouge(
            &scene,
            &assembly,
            &plunge,
            SweepOptions {
                tolerance: BUDGET.total(),
                ..SweepOptions::default()
            }
        )
        .unwrap()
        .status,
        SweepStatus::Violation { .. }
    ));

    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 1);
    let error = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("part and its machining allowance"));
    let location = error.location.unwrap();
    assert_eq!(location.truncate(), start.truncate());
    assert!((1.0..3.0).contains(&location.z), "{location:?}");
}

#[test]
fn reposition_requires_a_clearance_plane_over_the_stock_enclosure() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-0.5, 0.8, -0.5), Point3::new(0.5, 1.0, 0.5));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let min = Point3::splat(-1.0);
    let max = Point3::splat(1.0);
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([min, max])),
        BUDGET.total(),
    )
    .unwrap();
    let mut env = env(&bvh, &scene, &assembly);
    env.stock = Some(&stock);

    let from = [-0.25, 0.0].map(|y| Point3::new(-3.0, y, 0.0));
    let to = [0.0, 0.25].map(|y| Point3::new(0.0, y, -3.0));
    let pattern = Rows(vec![row(0, from, Unit3::Z), row(1, to, Unit3::X)]);
    let job = job(&chart, &pattern);
    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 2);

    // The part lies off to the side, so the independent part-scene sweeps
    // pass. The two retract poses lie on opposite sides of the stock
    // enclosure. Their chord contains an interior point, precluding a
    // plane separating that chord from the enclosure.
    let first_top = ToolPose {
        tip: from[1] + (1.0 + CLEARANCE_MARGIN) * Vec3::Z,
        axis: Unit3::Z,
    };
    let second_top = ToolPose {
        tip: to[0] + (1.0 + CLEARANCE_MARGIN) * Vec3::X,
        axis: Unit3::X,
    };
    assert!(Aabb3::from_points([min, max]).contains_point(first_top.tip.lerp(second_top.tip, 0.5)));
    let traverse = LinearMove::new(first_top, second_top, &assembly).unwrap();
    assert!(matches!(
        swept_clearance(&scene, &assembly, &traverse, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(matches!(
        swept_gouge(&scene, &assembly, &traverse, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));

    let error = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.location, Some(first_top.tip));
    assert!(error.message.contains("no common clearance plane"));
}

#[test]
fn stock_view_excludes_the_blocked_rapid_and_accepts_the_raised_traverse() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-3.0, -1.0, -1.0), Point3::new(3.0, 1.0, 0.0));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            Point3::new(-0.6, -0.5, 1.0),
            Point3::new(0.6, 0.5, 3.0),
        ])),
        BUDGET.total(),
    )
    .unwrap();
    let pattern = Rows(
        [-2.0, 2.0]
            .into_iter()
            .enumerate()
            .map(|(id, x)| {
                row(
                    id as u32,
                    [-0.25, 0.25].map(|y| Point3::new(x, y, 0.25)),
                    Unit3::Z,
                )
            })
            .collect(),
    );
    let job = job(&chart, &pattern);
    let mut env = env(&bvh, &scene, &assembly);
    let without_stock = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;
    env.stock = Some(&stock);
    let with_stock = plan(&job, &mut env, &DirectRetractLinker).unwrap().path;

    let rapid = |path: &Toolpath| {
        let mut moves = path
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|motion| motion.kind == MoveKind::Rapid);
        let Curve3::Line { from, to } = moves.next().expect("one rapid connector").curve else {
            panic!("the direct traverse should be a line");
        };
        assert!(moves.next().is_none());
        [from, to]
    };
    let [blocked_from, blocked_to] = rapid(&without_stock);
    let [clear_from, clear_to] = rapid(&with_stock);
    assert!(
        stock
            .occupied(blocked_from.lerp(blocked_to, 0.5))
            .unwrap()
            .inside
    );
    assert_eq!(clear_from.z, 3.0 + CLEARANCE_MARGIN);
    assert_eq!(clear_to.z, clear_from.z);

    // Independently verify both chords using the stock snapshot as an
    // obstacle for the whole cutter assembly, including the cutting edge.
    let mut stock_scene = ClearanceScene::new();
    stock_scene
        .add_source(
            "remaining stock",
            ObstacleKind::Fixture,
            stock.distance_source().unwrap(),
            0.0,
            0.0,
        )
        .unwrap();
    let sweep = |from, to| {
        let pose = |tip| ToolPose {
            tip,
            axis: Unit3::Z,
        };
        let motion = LinearMove::new(pose(from), pose(to), &assembly).unwrap();
        swept_clearance(&stock_scene, &assembly, &motion, SweepOptions::default())
            .unwrap()
            .status
    };
    assert!(matches!(
        sweep(blocked_from, blocked_to),
        SweepStatus::Violation { .. }
    ));
    assert!(matches!(sweep(clear_from, clear_to), SweepStatus::Clear));
}

// A supplied piece of two cuts joined by its own non-cutting link. The
// standard linker sweeps the cuts on every route and certifies the link
// itself, refusing whichever crosses a post between clear ends.
#[test]
fn standard_linker_refuses_a_supplied_cut_or_link_through_a_post() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-4.0, -4.0, -3.0), Point3::new(4.0, 4.0, -2.0));
    let post = box_mesh(Point3::new(-0.2, -0.2, -2.0), Point3::new(0.2, 0.2, 1.0));
    let bvh = Bvh::new(&part);
    let mut scene = scene(&part);
    scene
        .add_mesh("post", ObstacleKind::Fixture, &post, 0.0)
        .unwrap();
    let mut env = env(&bvh, &scene, &assembly);
    let at = |x, y| Point3::new(x, y, 0.0);
    let pattern = Rows(vec![row(0, [at(-2.0, -1.5), at(2.0, -1.5)], Unit3::Z)]);
    let job = job(&chart, &pattern);
    let resolved = resolve(&job, &env).unwrap();
    // Cut `a`, link from its end to the start of `b`, then cut `b`.
    let piece = |a: [Point3; 2], b: [Point3; 2]| {
        let mut supplied = resolved.clone();
        let pass = &mut supplied.passes[0];
        let template = pass.samples[1].clone();
        pass.samples = [
            (a[0], MoveKind::Cut),
            (a[1], MoveKind::Cut),
            (b[0], MoveKind::Link),
            (b[1], MoveKind::Cut),
        ]
        .map(|(tip, kind)| PoseSample {
            tip,
            kind,
            ..template.clone()
        })
        .to_vec();
        pass.curves.clear();
        pass.guide_parameters = None;
        pass.axis_decisions.clear();
        pass.off_contact.clear();
        supplied
    };
    let standard = StandardLinker::new(LinkOptions::default(), None);
    let routes = |env: &mut PlanEnv<'_>, supplied: &ResolvedOperation| {
        [
            (
                "raw standard",
                standard.link(&supplied.passes, &job, env).map(drop),
            ),
            (
                "standard with report",
                standard
                    .link_with_report(&supplied.passes, &job, env)
                    .map(drop),
            ),
            (
                "link_resolved standard",
                link_resolved(&job, env, &standard, supplied).map(drop),
            ),
        ]
    };

    // Two rows either side of the post, linked beside it.
    let clear = piece(
        [at(-2.0, -1.5), at(2.0, -1.5)],
        [at(2.0, 1.5), at(-2.0, 1.5)],
    );
    for (route, result) in routes(&mut env, &clear) {
        result.unwrap_or_else(|error| panic!("{route}: {error:?}"));
    }
    // The second row runs through the post.
    let cut = piece(
        [at(-2.0, -1.5), at(2.0, -1.5)],
        [at(2.0, 0.0), at(-2.0, 0.0)],
    );
    for (route, result) in routes(&mut env, &cut) {
        let error = result.expect_err(route);
        assert_eq!(error.stage, Stage::Linking, "{route}: {error:?}");
        assert_eq!(
            error.kind,
            PlanErrorKind::CollisionUnresolved,
            "{route}: {error:?}"
        );
        let location = error.location.unwrap();
        assert!(location.y.abs() < 1e-9, "{route}: {error:?}");
        assert!(location.x.abs() < 1.0, "{route}: {error:?}");
    }
    // Rows clear of the post, with the link between them through it.
    let link = piece([at(0.0, -3.0), at(0.0, -1.5)], [at(0.0, 1.5), at(0.0, 3.0)]);
    for (route, result) in routes(&mut env, &link) {
        let error = result.expect_err(route);
        assert_eq!(
            error.kind,
            PlanErrorKind::CollisionUnresolved,
            "{route}: {error:?}"
        );
        assert!(error.message.contains("non-cutting"), "{route}: {error:?}");
    }
}

// A supplied piece clears two overlapping rows in stock with a flat cutter,
// then feeds diagonally back across them. The link retraces no cut, but the
// rows' footprint covers its sweep, so it may stay down in stock. That
// footprint says nothing of fixed obstacles: the narrow shank still has to
// clear a fixture over the rows.
#[test]
fn a_cleared_footprint_certifies_stock_but_not_a_fixture_over_it() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Flat { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-4.0, -4.0, -4.0), Point3::new(8.0, 4.0, -3.0));
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            Point3::new(0.0, -2.0, -1.0),
            Point3::new(4.0, 2.0, 0.5),
        ])),
        BUDGET.total(),
    )
    .unwrap();
    let at = |x, y| Point3::new(x, y, 0.0);
    let pattern = Rows(vec![row(0, [at(-1.0, -0.25), at(5.0, -0.25)], Unit3::Z)]);
    let job = job(&chart, &pattern);
    let bvh = Bvh::new(&part);
    let open = scene(&part);
    let mut supplied = resolve(&job, &env(&bvh, &open, &assembly)).unwrap();
    let pass = &mut supplied.passes[0];
    let template = pass.samples[1].clone();
    let (cut, link) = (MoveKind::Cut, MoveKind::Link);
    pass.samples = [
        (at(-1.0, -0.25), cut),
        (at(5.0, -0.25), cut),
        (at(5.0, 0.25), cut),
        (at(-1.0, 0.25), cut),
        // Through the middle of both rows, crossing y = 0 at x = 2.
        (at(5.0, -0.25), link),
        (at(5.0, 0.25), cut),
    ]
    .map(|(tip, kind)| PoseSample {
        tip,
        kind,
        ..template.clone()
    })
    .to_vec();
    pass.curves.clear();
    pass.guide_parameters = None;
    pass.axis_decisions.clear();
    pass.off_contact.clear();
    let [from, to] = [at(-1.0, 0.25), at(5.0, -0.25)];
    assert!(stock.occupied(from.lerp(to, 0.5)).unwrap().inside);

    // Fixtures above the 1.3 mm flutes, so only the 0.2 mm shank can meet
    // them: one over the link's crossing, 0.07 mm clear of either row's
    // shank, and one over the upper row that the link's shank clears.
    let over_link = box_mesh(Point3::new(1.9, -0.08, 2.0), Point3::new(2.1, 0.08, 3.0));
    let over_row = box_mesh(Point3::new(1.9, 0.17, 2.0), Point3::new(2.1, 0.33, 3.0));
    let (mut link_blocked, mut row_blocked) = (scene(&part), scene(&part));
    for (scene, fixture) in [
        (&mut link_blocked, &over_link),
        (&mut row_blocked, &over_row),
    ] {
        scene
            .add_mesh("fixture over the rows", ObstacleKind::Fixture, fixture, 0.0)
            .unwrap();
    }
    // Independently: each fixture meets the shank of only the move it is
    // over, and the open scene clears the link.
    let hits = |scene: &ClearanceScene<'_>, [from, to]: [Point3; 2]| {
        let pose = |tip| ToolPose {
            tip,
            axis: Unit3::Z,
        };
        let motion = LinearMove::new(pose(from), pose(to), &assembly).unwrap();
        let status = swept_clearance(scene, &assembly, &motion, SweepOptions::default())
            .unwrap()
            .status;
        matches!(status, SweepStatus::Violation { .. })
    };
    let rows = [
        [at(-1.0, -0.25), at(5.0, -0.25)],
        [at(5.0, 0.25), at(-1.0, 0.25)],
    ];
    assert!(!hits(&open, [from, to]));
    assert!(hits(&link_blocked, [from, to]));
    assert!(rows.iter().all(|&row| !hits(&link_blocked, row)));
    assert!(!hits(&row_blocked, [from, to]));
    assert!(hits(&row_blocked, rows[1]));

    let linked = |scene: &ClearanceScene<'_>, stock_margin| {
        let options = LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                margin: stock_margin,
                ..Default::default()
            },
            ..Default::default()
        };
        let standard = StandardLinker::new(options, Some(&stock));
        let mut env = env(&bvh, scene, &assembly);
        env.stock = Some(&stock);
        [
            (
                "raw standard",
                standard.link(&supplied.passes, &job, &mut env).map(drop),
            ),
            (
                "link_resolved standard",
                link_resolved(&job, &mut env, &standard, &supplied).map(|linked| {
                    let stays_down = linked.path.spans.iter().any(|span| {
                        matches!(span, Span::ConstantAxis { moves, .. } if moves.iter().any(
                            |motion| motion.kind == MoveKind::Link
                                && motion.curve == (Curve3::Line { from, to })
                        ))
                    });
                    assert!(stays_down, "the link stays down through cleared stock");
                }),
            ),
        ]
    };
    for (route, result) in linked(&open, 0.0) {
        result.unwrap_or_else(|error| panic!("{route}: {error:?}"));
    }
    // A stock margin denies the footprint, so the snapshot's stock refuses
    // the link; a fixture over it refuses it with the footprint allowed.
    for (case, scene, margin) in [
        ("stock margin", &open, 0.05),
        ("fixture over the link", &link_blocked, 0.0),
    ] {
        for (route, result) in linked(scene, margin) {
            let error = result.expect_err(&format!("{case}, {route}"));
            assert_eq!(error.stage, Stage::Linking, "{case}, {route}: {error:?}");
            assert_eq!(
                error.kind,
                PlanErrorKind::CollisionUnresolved,
                "{case}, {route}: {error:?}"
            );
            assert!(
                error.message.contains("non-cutting"),
                "{case}, {route}: {error:?}"
            );
        }
    }
    // A fixture over a row refuses that cut, not the link.
    for (route, result) in linked(&row_blocked, 0.0) {
        let error = result.expect_err(route);
        assert_eq!(error.stage, Stage::Linking, "{route}: {error:?}");
        assert_eq!(
            error.kind,
            PlanErrorKind::CollisionUnresolved,
            "{route}: {error:?}"
        );
        assert!(!error.message.contains("non-cutting"), "{route}: {error:?}");
    }
}

struct InvalidFeedLinker;

impl Linker for InvalidFeedLinker {
    fn link(
        &self,
        passes: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        let [pass] = passes else {
            panic!("expected one resolved pass")
        };
        let [start, end] = pass.samples.as_slice() else {
            panic!("expected two cut poses")
        };
        Ok(Linked::whole(vec![Span::ConstantAxis {
            axis: start.axis,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: start.tip,
                    to: end.tip,
                },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(0.0),
                tag: start.tag.clone(),
            }],
        }]))
    }
}

#[test]
fn plan_validates_the_canonical_path_returned_by_the_linker() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-1.0, -1.0, -1.0), Point3::new(1.0, 1.0, 0.0));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let start = Point3::new(-0.5, 0.0, 0.25);
    let pattern = Rows(vec![row(0, [start, Point3::new(0.5, 0.0, 0.25)], Unit3::Z)]);
    let job = job(&chart, &pattern);
    let error = plan(&job, &mut env, &InvalidFeedLinker).unwrap_err();
    assert_eq!(error.op, job.op);
    assert_eq!(error.stage, Stage::Validation);
    assert_eq!(error.kind, PlanErrorKind::Validation);
    assert_eq!(error.location, Some(start));
    assert!(error.message.contains("feed must be positive"));
}

// Pass evidence. Every cut below is short and clear, so checking one
// cutting move sweeps it exactly twice, once for clearance and once for
// gouge. What a link owes is the sweeps its first link makes beyond a second
// link of the same passes, which then owes nothing.

/// The floor under the work; every cut runs 1 mm above it, at z = 0.
fn floor() -> TriMesh {
    box_mesh(Point3::new(-6.0, -6.0, -2.0), Point3::new(6.0, 6.0, -1.0))
}

fn ball() -> Assembly {
    assembly(CutterShape::Ball { diameter: 1.0 })
}

/// A post from the floor to the top of a cutter at z = 0, 0.4 mm square
/// about `(x, y)`, under the direct linker's retract height.
fn post(x: f64, y: f64) -> TriMesh {
    box_mesh(
        Point3::new(x - 0.2, y - 0.2, -1.0),
        Point3::new(x + 0.2, y + 0.2, 1.0),
    )
}

/// Explicit cuts through `tips` at height `z`, the axis at each from its x.
fn poses(id: u32, tips: &[(f64, f64)], z: f64, axis: impl Fn(f64) -> Unit3) -> Pass {
    Pass::Poses {
        info: PassInfo::cut(id, z),
        samples: tips
            .iter()
            .map(|&(x, y)| PoseSample {
                tip: Point3::new(x, y, z),
                axis: axis(x),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                contact: None,
                tag: Default::default(),
            })
            .collect(),
    }
}

/// A cut along x from -2 to 2 at `y`, through `n` evenly spaced samples.
fn strip(id: u32, y: f64, n: usize, axis: impl Fn(f64) -> Unit3) -> Pass {
    let tips: Vec<_> = (0..n)
        .map(|i| (-2.0 + 4.0 * i as f64 / (n - 1) as f64, y))
        .collect();
    poses(id, &tips, 0.0, axis)
}

fn upright(_: f64) -> Unit3 {
    Unit3::Z
}

/// Leaning along travel by 0.1 rad per mm of x.
fn leaning(x: f64) -> Unit3 {
    Unit3::new(Vec3::new(0.1 * x, 0.0, 1.0)).unwrap()
}

fn cutting_moves(passes: &[ResolvedPass]) -> usize {
    passes
        .iter()
        .flat_map(|pass| pass.samples.windows(2))
        .filter(|pair| pair[1].kind.is_cutting())
        .count()
}

/// Link `set` once, counting its work.
fn link_work<'a, 'j: 'a, 'e: 'a>(
    set: &mut CheckedPasses<'a>,
    job: &OpInput<'j>,
    env: &mut PlanEnv<'e>,
    linker: &dyn Linker,
    tolerance: ToleranceUse,
) -> (Linked<Toolpath>, PlanWork) {
    let (path, stats) = set
        .link_with_stats(job, env, linker, tolerance)
        .unwrap_or_else(|error| panic!("{error:?}"));
    (path, stats.work)
}

/// Link `set` twice, and the sweeps the first made beyond the second. After
/// the first, every pass is proven, and the second makes the same path.
fn owed_sweeps<'a, 'j: 'a, 'e: 'a>(
    set: &mut CheckedPasses<'a>,
    job: &OpInput<'j>,
    env: &mut PlanEnv<'e>,
    linker: &dyn Linker,
    tolerance: ToleranceUse,
) -> (Linked<Toolpath>, PlanWork) {
    let (path, first) = link_work(set, job, env, linker, tolerance);
    assert!((0..set.len()).all(|index| set.is_proven(index, job, env)));
    let (again, second) = link_work(set, job, env, linker, tolerance);
    assert_eq!(again, path);
    let owed = PlanWork {
        swept_checks: first.swept_checks - second.swept_checks,
        avoid_swept_checks: first.avoid_swept_checks - second.avoid_swept_checks,
        ..PlanWork::default()
    };
    (path, owed)
}

/// The sweeps owed by the same passes with no evidence: a full recheck.
fn full_sweeps(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
    tolerance: ToleranceUse,
) -> (Linked<Toolpath>, PlanWork) {
    owed_sweeps(
        &mut CheckedPasses::unchecked(passes.to_vec()),
        job,
        env,
        linker,
        tolerance,
    )
}

/// The passes linked by [link_resolved], which rechecks every cut.
fn raw(
    record: &ResolvedOperation,
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &mut PlanEnv<'_>,
    linker: &dyn Linker,
) -> Result<Linked<Toolpath>, PlanError> {
    let supplied = ResolvedOperation {
        passes: passes.to_vec(),
        ..record.clone()
    };
    link_resolved(job, env, linker, &supplied)
}

fn proven(set: &CheckedPasses<'_>, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Vec<bool> {
    (0..set.len())
        .map(|index| set.is_proven(index, job, env))
        .collect()
}

fn ids(set: &CheckedPasses<'_>) -> Vec<u32> {
    set.as_slice().iter().map(|pass| pass.info.id).collect()
}

/// The same refusal, at the same move: the stage, kind and message agree,
/// and the locations to rounding between a batched and a single sweep.
fn assert_same_refusal(found: &PlanError, expected: &PlanError) {
    assert_eq!(
        (&found.op, found.stage, &found.kind, &found.message),
        (
            &expected.op,
            expected.stage,
            &expected.kind,
            &expected.message
        ),
        "{found:?} versus {expected:?}"
    );
    let [a, b] = [found, expected].map(|error| error.location.unwrap());
    assert!(a.distance(b) < 1e-6, "{found:?} versus {expected:?}");
}

/// A custom linker that must never see the passes.
struct Unreached;

impl Linker for Unreached {
    fn link(
        &self,
        _: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        panic!("a refused cut reached a custom linker");
    }
}

/// Reordered and removed passes keep their evidence: relinking them sweeps
/// no cut, where a full recheck sweeps every one, and makes the same path
/// as [link_resolved] with either built-in linker.
#[test]
fn pass_evidence_relinks_reordered_and_removed_passes_without_sweeping_a_cut() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let pattern = Rows(
        (0..4)
            .map(|id| strip(id, 1.5 * f64::from(id) - 2.0, 9, upright))
            .collect(),
    );
    let job = job(&chart, &pattern);
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    assert_eq!(ids(&set), [0, 1, 2, 3]);
    assert_eq!(proven(&set, &job, &env), [true; 4]);
    assert!(record.passes.is_empty());
    let tolerance = record.tolerance;
    let moves = cutting_moves(set.as_slice());
    assert_eq!(moves, 4 * 8);

    let (path, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 0);
    let (full_path, full) = full_sweeps(
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
        tolerance,
    );
    assert_eq!(full.swept_checks, 2 * moves);
    assert_eq!(full_path, path);
    let direct = raw(
        &record,
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
    )
    .unwrap();
    assert_eq!(direct, path);

    // The fourth pass first, the first two swapped, the third left out.
    set.arrange(&[3, 1, 0]);
    assert_eq!(ids(&set), [3, 1, 0]);
    assert_eq!(proven(&set, &job, &env), [true; 3]);
    let (path, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 0);
    let (_, full) = full_sweeps(
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
        tolerance,
    );
    assert_eq!(full.swept_checks, 2 * 3 * 8);
    let direct = raw(
        &record,
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
    )
    .unwrap();
    assert_eq!(direct, path);
    let cut_order: Vec<_> = path
        .path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind == MoveKind::Cut)
        .map(|motion| motion.curve.start().y)
        .fold(Vec::new(), |mut rows, y| {
            if rows.last() != Some(&y) {
                rows.push(y);
            }
            rows
        });
    assert_eq!(cut_order, [2.5, -0.5, -2.0]);

    let standard = StandardLinker::new(LinkOptions::default(), None);
    let removed = set.remove(1);
    assert_eq!(removed.info.id, 1);
    let linked = set.link(&job, &mut env, &standard, tolerance).unwrap();
    let expected = raw(&record, set.as_slice(), &job, &mut env, &standard).unwrap();
    assert_eq!(linked, expected);
}

/// Each edit owes just the moves it makes. A merge owes its joining move;
/// cutting a straight move short at one axis owes nothing, since what is
/// kept lies on the proven move, but at a turning axis owes that move; a
/// pass edited in place, and a new one, owe every move. The relinked path
/// is the one a full recheck makes.
#[test]
fn pass_evidence_rechecks_only_the_moves_an_edit_makes() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let pattern = Rows(vec![
        strip(0, -2.0, 9, upright),
        strip(1, -0.5, 9, upright),
        strip(2, 1.0, 9, upright),
        strip(3, 2.5, 9, leaning),
    ]);
    let job = job(&chart, &pattern);
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let tolerance = record.tolerance;
    assert_eq!(cutting_moves(set.as_slice()), 4 * 8);

    // Samples 2 and 3 of the first pass go: one move joins 1 to 4.
    set.keep_samples(0, &[0, 1, 4, 5, 6, 7, 8]);
    assert_eq!(set.as_slice()[0].samples.len(), 7);
    assert!(!set.is_proven(0, &job, &env));
    // Halfway along move 5, from x = 0.5 to 1, at one axis.
    set.stop_within(1, 5, 0.5);
    let kept = &set.as_slice()[1];
    assert_eq!(kept.samples.len(), 7);
    assert_eq!(kept.samples[6].tip, Point3::new(0.75, -0.5, 0.0));
    assert_eq!(kept.split_after, Some(SplitReason::PoseCollision));
    assert!(set.is_proven(1, &job, &env));
    // The same at a turning axis: the shortened move owes its sweeps.
    set.stop_within(3, 5, 0.5);
    assert!(!set.is_proven(3, &job, &env));
    // Edited in place.
    set.pass_mut(2).samples[4].tip.z = 0.1;
    assert!(!set.is_proven(2, &job, &env));
    // A new pass.
    let mut new = set.as_slice()[2].clone();
    for sample in &mut new.samples {
        sample.tip.y += 3.0;
    }
    new.info.id = 9;
    set.push(new);
    assert_eq!(proven(&set, &job, &env), [false, true, false, false, false]);

    let owed_moves = 1 + 0 + 8 + 1 + 8;
    let (path, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 2 * owed_moves);
    let moves = cutting_moves(set.as_slice());
    assert_eq!(moves, 6 + 6 + 8 + 6 + 8);
    let (full_path, full) = full_sweeps(
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
        tolerance,
    );
    assert_eq!(full.swept_checks, 2 * moves);
    assert_eq!(full_path, path);
    let direct = raw(
        &record,
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
    )
    .unwrap();
    assert_eq!(direct, path);
    let standard = StandardLinker::new(LinkOptions::default(), None);
    assert_eq!(
        set.link(&job, &mut env, &standard, tolerance).unwrap(),
        raw(&record, set.as_slice(), &job, &mut env, &standard).unwrap()
    );
}

/// An edit that joins a detour into a straight move through a post is
/// refused before any linker sees it, as a full recheck and
/// [link_resolved] refuse it. So is an edit that gouges the floor even
/// when it unwinds. An edit that panics before it changes anything keeps
/// every pass's evidence.
#[test]
fn pass_evidence_refuses_an_edit_into_a_post_as_a_full_recheck_does() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let column = post(0.0, 1.0);
    let bvh = Bvh::new(&part);
    let mut scene = scene(&part);
    scene
        .add_mesh("post", ObstacleKind::Fixture, &column, 0.0)
        .unwrap();
    let mut env = env(&bvh, &scene, &assembly);
    // The middle pass goes round the post, 0.8 mm clear of its side.
    let detour = [
        (-2.0, 1.0),
        (-1.0, 1.0),
        (-0.6, 2.0),
        (0.0, 2.0),
        (0.6, 2.0),
        (1.0, 1.0),
        (2.0, 1.0),
    ];
    let pattern = Rows(vec![
        strip(0, -1.0, 9, upright),
        poses(1, &detour, 0.0, upright),
        strip(2, 3.5, 9, upright),
    ]);
    let job = job(&chart, &pattern);
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let tolerance = record.tolerance;

    // Edits that unwind before they change anything keep all evidence.
    let before = set.as_slice().to_vec();
    let unwound = [
        catch_unwind(AssertUnwindSafe(|| {
            set.retain(|pass| match pass.info.id {
                2 => panic!("keep unwinds"),
                _ => false,
            })
        })),
        catch_unwind(AssertUnwindSafe(|| set.arrange(&[0, 2, 0]))),
        catch_unwind(AssertUnwindSafe(|| set.arrange(&[3]))),
        catch_unwind(AssertUnwindSafe(|| set.keep_samples(0, &[4, 2]))),
        catch_unwind(AssertUnwindSafe(|| set.keep_samples(0, &[0, 9]))),
        catch_unwind(AssertUnwindSafe(|| set.stop_within(0, 3, 0.0))),
        catch_unwind(AssertUnwindSafe(|| set.stop_within(0, 8, 1.0))),
    ];
    assert!(unwound.iter().all(Result::is_err));
    assert_eq!(set.as_slice(), before.as_slice());
    assert_eq!(proven(&set, &job, &env), [true; 3]);

    // The detour joined straight through the post.
    set.keep_samples(1, &[0, 1, 5, 6]);
    assert_eq!(proven(&set, &job, &env), [true, false, true]);
    let refused = set.link(&job, &mut env, &Unreached, tolerance).unwrap_err();
    let full = CheckedPasses::unchecked(set.as_slice().to_vec())
        .link(&job, &mut env, &Unreached, tolerance)
        .unwrap_err();
    let direct = raw(&record, set.as_slice(), &job, &mut env, &Unreached).unwrap_err();
    assert_eq!(full, direct);
    assert_same_refusal(&refused, &direct);
    assert_eq!(refused.stage, Stage::Linking);
    assert_eq!(refused.kind, PlanErrorKind::CollisionUnresolved);
    let at = refused.location.unwrap();
    assert!(at.x.abs() < 0.8 && at.y == 1.0, "{refused:?}");
    // The refused move is still owed; the rest stays proven.
    assert_eq!(proven(&set, &job, &env), [true, false, true]);
    set.remove(1);
    let (_, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 0);

    // An edit that dips into the floor and then unwinds is still owed.
    let edit = catch_unwind(AssertUnwindSafe(|| {
        let pass = set.pass_mut(0);
        pass.samples[4].tip.z = -1.2;
        panic!("the edit unwinds");
    }));
    assert!(edit.is_err());
    assert_eq!(proven(&set, &job, &env), [false, true]);
    let refused = set.link(&job, &mut env, &Unreached, tolerance).unwrap_err();
    let direct = raw(&record, set.as_slice(), &job, &mut env, &Unreached).unwrap_err();
    assert_eq!(refused, direct);
    assert!(refused.message.contains("gouges"), "{refused:?}");
}

/// A linker that hands the passes on in `scene`, with every other input.
struct InScene<'a> {
    scene: &'a ClearanceScene<'a>,
    inner: &'a dyn Linker,
}

impl Linker for InScene<'_> {
    fn link(
        &self,
        _: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        panic!("the pipeline offers these passes through link_resolved");
    }

    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        let mut moved = PlanEnv {
            part: env.part,
            part_bvh: env.part_bvh,
            scene: self.scene,
            pose_obstacles: env.pose_obstacles,
            assembly: env.assembly,
            admissible: env.admissible,
            tolerance: env.tolerance,
            stock: env.stock,
            cancellation: env.cancellation.clone(),
            progress: env.progress,
        };
        self.inner.link_resolved(passes, job, &mut moved)
    }
}

/// Evidence is scoped to the scene, assembly and tolerance it was checked
/// in, by identity: an equal scene or assembly built again, or another
/// tolerance, owes every cut, and a fixture added there refuses as
/// [link_resolved] does. Another part owes nothing without avoid zones; a
/// job with avoid zones owes only their sweeps and is refused by a zone
/// over a cut. A custom linker handing proven passes to another scene is
/// held to it.
#[test]
fn pass_evidence_is_owed_again_for_another_scene_assembly_tolerance_or_job() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (other_assembly, other_part) = (ball(), floor());
    let column = post(0.0, 1.0);
    let (bvh, other_bvh) = (Bvh::new(&part), Bvh::new(&other_part));
    let (mut blocked, rebuilt) = (scene(&part), scene(&part));
    let scene = scene(&part);
    blocked
        .add_mesh("post", ObstacleKind::Fixture, &column, 0.0)
        .unwrap();
    let clamp = |name: &str, y: f64| Selection {
        avoid: vec![Avoid {
            name: name.into(),
            geometry: AvoidGeometry::Volume(box_mesh(
                Point3::new(-0.3, y - 0.3, 2.0),
                Point3::new(0.3, y + 0.3, 3.0),
            )),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let (aside, over) = (clamp("clamp aside", 5.0), clamp("clamp over", 1.0));
    let pattern = Rows(vec![
        strip(0, -1.0, 9, upright),
        strip(1, 1.0, 9, upright),
        strip(2, 3.0, 9, leaning),
    ]);
    let job = job(&chart, &pattern);
    let (aside_job, over_job) = (job.with_selection(&aside), job.with_selection(&over));
    let (aside_job, over_job) = (aside_job.as_input(), over_job.as_input());
    let resolved_env = env(&bvh, &scene, &assembly);
    let resolved = || CheckedPasses::resolve(&job, &resolved_env, &PlanOptions::default()).unwrap();
    let (set, record) = resolved();
    let tolerance = record.tolerance;
    let moves = cutting_moves(set.as_slice());
    let original = set.into_passes();
    let direct = &DirectRetractLinker;

    // The same scene, assembly and tolerance built again owe every cut.
    let mut roughing = env(&bvh, &scene, &assembly);
    roughing.tolerance = ToleranceBudget::roughing();
    for mut elsewhere in [
        env(&bvh, &rebuilt, &assembly),
        env(&bvh, &scene, &other_assembly),
        roughing,
    ] {
        let (mut set, _) = resolved();
        assert_eq!(proven(&set, &job, &elsewhere), [false; 3]);
        let (path, owed) = owed_sweeps(
            &mut set,
            &job,
            &mut elsewhere,
            &DirectRetractLinker,
            tolerance,
        );
        assert_eq!(owed.swept_checks, 2 * moves);
        assert_eq!(
            path,
            raw(&record, &original, &job, &mut elsewhere, direct).unwrap()
        );
    }

    // Another part, which no avoid zone is made from, owes nothing.
    let mut moved = env(&other_bvh, &scene, &assembly);
    let (mut set, _) = resolved();
    assert_eq!(proven(&set, &job, &moved), [true; 3]);
    let (_, owed) = owed_sweeps(&mut set, &job, &mut moved, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 0);

    // A job with an avoid zone owes its sweep of each cut and nothing else.
    let mut same = env(&bvh, &scene, &assembly);
    let (mut set, _) = resolved();
    assert_eq!(proven(&set, &aside_job, &same), [false; 3]);
    let (path, owed) = owed_sweeps(
        &mut set,
        &aside_job,
        &mut same,
        &DirectRetractLinker,
        tolerance,
    );
    assert_eq!(owed.avoid_swept_checks, moves);
    assert_eq!(owed.swept_checks, moves);
    assert_eq!(
        path,
        raw(&record, &original, &aside_job, &mut same, direct).unwrap()
    );

    // A zone over the second pass refuses it, as linking afresh does.
    let (mut set, _) = resolved();
    let refused = set
        .link(&over_job, &mut same, &Unreached, tolerance)
        .unwrap_err();
    let expected = raw(&record, &original, &over_job, &mut same, direct).unwrap_err();
    assert_same_refusal(&refused, &expected);
    assert!(refused.message.contains("clamp over"), "{refused:?}");

    // A post in another scene refuses the second pass, as linking afresh does.
    let mut fixtured = env(&bvh, &blocked, &assembly);
    let (mut set, _) = resolved();
    let refused = set
        .link(&job, &mut fixtured, &Unreached, tolerance)
        .unwrap_err();
    let expected = raw(&record, &original, &job, &mut fixtured, direct).unwrap_err();
    assert_eq!(refused, expected);
    assert_eq!(refused.kind, PlanErrorKind::CollisionUnresolved);
    assert!(
        refused
            .location
            .unwrap()
            .distance(Point3::new(0.0, 1.0, 0.0))
            < 0.8
    );

    // Proven passes a custom linker takes to that scene are owed there.
    let (mut set, _) = resolved();
    let mut same = env(&bvh, &scene, &assembly);
    let forwarded = InScene {
        scene: &blocked,
        inner: &DirectRetractLinker,
    };
    let refused = set
        .link(&job, &mut same, &forwarded, tolerance)
        .unwrap_err();
    assert_same_refusal(&refused, &expected);
    assert_eq!(proven(&set, &job, &same), [true; 3]);
}

/// Resolved arcs keep their evidence whole. A pass may end at the end of
/// an arc but not inside it; joining across an arc owes only the new line.
#[test]
fn pass_evidence_keeps_resolved_arcs_whole() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let at = |turn: f64| {
        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
        Point2::new(1.5 * cos, 1.5 * sin)
    };
    let thirds: Vec<_> = (0..3)
        .map(|i| Seg2::Arc {
            center: Point2::ZERO,
            from: at(f64::from(i) / 3.0),
            to: at(f64::from(i + 1) / 3.0),
            ccw: true,
        })
        .collect();
    let pattern = ContourPath {
        contour: Contour2::new(thirds, true, 1e-11).unwrap(),
        depth: 0.0,
        tabs: Vec::new(),
    };
    let fixed = Fixed(Unit3::Z);
    let job = OpInput {
        policy: &fixed,
        projection: Projection::CheckOnly,
        ..job(&chart, &pattern)
    };
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let tolerance = record.tolerance;
    let arcs: Vec<(usize, usize)> = set
        .as_slice()
        .iter()
        .enumerate()
        .flat_map(|(index, pass)| {
            pass.curves
                .iter()
                .enumerate()
                .filter(|(_, curve)| matches!(curve, Curve3::Arc { .. }))
                .map(move |(motion, _)| (index, motion))
        })
        .collect();
    let &[(index, first), ..] = arcs.as_slice() else {
        panic!("the circle resolves to arcs: {:?}", set.as_slice());
    };
    let moves = cutting_moves(set.as_slice());
    let (path, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 0);
    let (_, full) = full_sweeps(
        set.as_slice(),
        &job,
        &mut env,
        &DirectRetractLinker,
        tolerance,
    );
    assert_eq!(full.swept_checks, 2 * moves);
    assert_eq!(
        path,
        raw(
            &record,
            set.as_slice(),
            &job,
            &mut env,
            &DirectRetractLinker
        )
        .unwrap()
    );

    // Inside an arc it is refused untouched; at its end it stays proven.
    let before = set.as_slice().to_vec();
    assert!(catch_unwind(AssertUnwindSafe(|| set.stop_within(index, first, 0.5))).is_err());
    assert_eq!(set.as_slice(), before.as_slice());
    assert!(set.is_proven(index, &job, &env));
    set.stop_within(index, first, 1.0);
    assert!(set.is_proven(index, &job, &env));
    assert_eq!(
        set.as_slice()[index].curves[first],
        before[index].curves[first]
    );

    // A line across two arc moves owes its own sweeps; the arcs kept whole
    // owe nothing.
    let (mut set, _) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let pass = &set.as_slice()[index];
    let n = pass.samples.len();
    assert!(n >= 4 && first + 2 < n, "{pass:?}");
    let keep: Vec<_> = (0..n).filter(|&sample| sample != first + 1).collect();
    let (from, to) = (pass.samples[first].tip, pass.samples[first + 2].tip);
    assert!(from.distance(to) > 0.1);
    set.keep_samples(index, &keep);
    let joined = &set.as_slice()[index];
    assert_eq!(joined.curves[first], Curve3::Line { from, to });
    assert_eq!(joined.curves.len(), n - 2);
    let (path, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 2);
    assert_eq!(
        path,
        raw(
            &record,
            set.as_slice(),
            &job,
            &mut env,
            &DirectRetractLinker
        )
        .unwrap()
    );
}

/// Restored passes carry no evidence, however equal to proven ones, and
/// owe a full check; joined to a proven set, only they are owed.
#[test]
fn pass_evidence_is_not_restored_with_the_passes() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let pattern = Rows(vec![strip(0, -1.0, 9, upright), strip(1, 1.0, 9, leaning)]);
    let job = job(&chart, &pattern);
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let tolerance = record.tolerance;
    let bytes = serde_json::to_vec(set.as_slice()).unwrap();
    let restored: Vec<ResolvedPass> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored, set.as_slice());

    let mut copy = CheckedPasses::unchecked(restored.clone());
    assert_eq!(proven(&copy, &job, &env), [false; 2]);
    let (path, owed) = owed_sweeps(&mut copy, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 2 * 16);
    let (proven_path, _) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(path, proven_path);

    let (mut set, _) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    set.extend(CheckedPasses::unchecked(restored[1..].to_vec()));
    assert_eq!(proven(&set, &job, &env), [true, true, false]);
    let (_, owed) = owed_sweeps(&mut set, &job, &mut env, &DirectRetractLinker, tolerance);
    assert_eq!(owed.swept_checks, 2 * 8);
}

/// A trimmed row is carried to the row below: the kept pieces are cut
/// short along proven moves, so they owe nothing, and the carried path is
/// the one a full recheck links.
#[test]
fn pass_evidence_carries_trimmed_rows_as_a_full_recheck_links_them() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let clamp = box_mesh(Point3::new(-0.5, 0.25, 0.0), Point3::new(0.5, 2.5, 1.5));
    let bvh = Bvh::new(&part);
    let mut scene = scene(&part);
    scene
        .add_mesh("clamp", ObstacleKind::Fixture, &clamp, 0.0)
        .unwrap();
    let mut env = env(&bvh, &scene, &assembly);
    let row = |id: u32, y: f64, z: f64| {
        let tips: Vec<_> = (-8..=8).map(|i| (0.5 * f64::from(i), y)).collect();
        poses(id, &tips, z, upright)
    };
    let pattern = Rows(vec![row(0, 0.0, 1.0), row(1, -0.6, 0.5), row(2, -1.7, 0.5)]);
    let job = OpInput {
        collision_response: CollisionResponse::Trim,
        ..job(&chart, &pattern)
    };
    let (path, carried) = ResolvedOperation::carried(
        &job,
        &mut env,
        &DirectRetractLinker,
        &PlanOptions::default(),
    )
    .unwrap();
    let ends: Vec<_> = carried
        .passes
        .iter()
        .map(|pass| (pass.info.id, pass.samples.last().unwrap().tip.x))
        .collect();
    let [(0, upper), (1, lower), (2, apart)] = ends[..] else {
        panic!("one kept piece per row: {ends:?}");
    };
    assert!(upper < -0.5 && lower < upper && apart == 4.0, "{ends:?}");
    assert_eq!(
        path,
        link_resolved(&job, &mut env, &DirectRetractLinker, &carried).unwrap()
    );

    // The row below cut short inside a move, as carrying it does, owes nothing.
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let below = ids(&set).iter().position(|&id| id == 1).unwrap();
    set.stop_within(below, 3, 0.25);
    assert!(set.is_proven(below, &job, &env));
    let (path, owed) = owed_sweeps(
        &mut set,
        &job,
        &mut env,
        &DirectRetractLinker,
        record.tolerance,
    );
    assert_eq!(owed.swept_checks, 0);
    assert_eq!(
        path,
        raw(
            &record,
            set.as_slice(),
            &job,
            &mut env,
            &DirectRetractLinker
        )
        .unwrap()
    );
}

/// Measurement: 16 rows of 32 moves relinked after a removal, a reversal,
/// two merges and a new row, against a full recheck and [link_resolved].
/// Run on a quiet host with `--no-capture` for the times.
#[test]
fn pass_evidence_measure_partial_relink_against_full_recheck() {
    let (chart, assembly, part) = (chart(), ball(), floor());
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let pattern = Rows(
        (0..16)
            .map(|id| strip(id, 0.6 * f64::from(id) - 4.5, 33, upright))
            .collect(),
    );
    let job = job(&chart, &pattern);
    let (mut set, record) = CheckedPasses::resolve(&job, &env, &PlanOptions::default()).unwrap();
    let tolerance = record.tolerance;
    set.remove(7);
    set.arrange(&(0..15).rev().collect::<Vec<_>>());
    for index in [2, 9] {
        set.keep_samples(index, &[0, 8, 16, 24, 32]);
    }
    let mut new = set.as_slice()[0].clone();
    for sample in &mut new.samples {
        sample.tip.y += 0.6;
    }
    set.push(new);
    let moves = cutting_moves(set.as_slice());
    assert_eq!(moves, 14 * 32 + 2 * 4);

    let time = |run: &mut dyn FnMut() -> usize| {
        let start = Instant::now();
        let sweeps = run();
        (sweeps, start.elapsed().as_secs_f64() * 1e3)
    };
    let supplied = set.as_slice().to_vec();
    let (partial, partial_ms) = time(&mut || {
        let (_, stats) = set
            .link_with_stats(&job, &mut env, &DirectRetractLinker, tolerance)
            .unwrap();
        stats.work.swept_checks
    });
    let (proven, proven_ms) = time(&mut || {
        let (_, stats) = set
            .link_with_stats(&job, &mut env, &DirectRetractLinker, tolerance)
            .unwrap();
        stats.work.swept_checks
    });
    let (full, full_ms) = time(&mut || {
        let (_, stats) = CheckedPasses::unchecked(supplied.clone())
            .link_with_stats(&job, &mut env, &DirectRetractLinker, tolerance)
            .unwrap();
        stats.work.swept_checks
    });
    let raw_ms = time(&mut || {
        raw(&record, &supplied, &job, &mut env, &DirectRetractLinker).unwrap();
        0
    })
    .1;
    println!(
        "pass evidence: {moves} cutting moves; sweeps partial {partial}, proven {proven}, full {full}; \
         ms partial {partial_ms:.2}, proven {proven_ms:.2}, full {full_ms:.2}, link_resolved {raw_ms:.2}"
    );
    assert_eq!(partial - proven, 2 * (2 * 4 + 32));
    assert_eq!(full - proven, 2 * moves);
}

/// A failed check under B cannot bless a new chord under the old A.
#[test]
fn pass_evidence_failed_retry_does_not_transfer_an_edit_across_keep_outs() {
    use chipwise_camcore::{
        pipeline::CheckedPasses,
        select::{Avoid, AvoidGeometry, Selection},
    };
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-5., -3., -1.), Point3::new(5., 3., 0.));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let mut pass = row(9, [Point3::ZERO, Point3::X], Unit3::Z);
    let Pass::Poses { samples, .. } = &mut pass else {
        unreachable!()
    };
    *samples = [(-4., 0.), (-2., 2.), (0., 0.), (4., 0.)]
        .map(|(x, y)| PoseSample {
            tip: Point3::new(x, y, 0.1),
            ..samples[0].clone()
        })
        .to_vec();
    let pattern = Rows(vec![pass]);
    let base = job(&chart, &pattern);
    let clamp = |name: &str, x: f64| Selection {
        avoid: vec![Avoid {
            name: name.into(),
            geometry: AvoidGeometry::Volume(box_mesh(
                Point3::new(x - 0.2, -0.2, 0.4),
                Point3::new(x + 0.2, 0.2, 0.9),
            )),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let (a, b) = (clamp("detour", -2.), clamp("tail", 2.));
    let (a, b) = (base.with_selection(&a), base.with_selection(&b));
    let (a, b) = (a.as_input(), b.as_input());
    let standard = StandardLinker::new(LinkOptions::default(), None);
    for linker in [&DirectRetractLinker as &dyn Linker, &standard] {
        let (mut passes, mut raw) = CheckedPasses::resolve(&a, &env, &Default::default()).unwrap();
        assert_eq!(passes.as_slice()[0].samples.len(), 4);
        passes.keep_samples(0, &[0, 2, 3]);
        raw.passes = passes.as_slice().to_vec();
        // B blocks only the unedited tail. A blocks only the new chord.
        for job in [&b, &a, &b] {
            let expected = link_resolved(job, &mut env, linker, &raw).unwrap_err();
            let actual = passes
                .link(job, &mut env, linker, raw.tolerance)
                .unwrap_err();
            assert_eq!(actual.kind, PlanErrorKind::CollisionUnresolved);
            assert_eq!(actual.location, expected.location);
            assert_eq!(actual.message, expected.message);
        }
    }
}
