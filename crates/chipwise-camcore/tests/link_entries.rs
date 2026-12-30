use chipwise_camcore::{
    axis::{Admissible, Fixed, SolverAxes},
    chart::PlaneChart,
    link::{
        ClearanceChoice, EntrySelection, EntryStyle, LeadBlock, LeadLog, LeadObstacle,
        LeadSelection, LeadShape, LeadSide, LeadStyle, LinkOptions, LinkReport, StandardLinker,
        StockLinking,
    },
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, LinkRefusal, MoveFeeds, Omission, OmittedCut, OpInput, PathCollision,
        PlanEnv, PlanError, PlanErrorKind, PlanOptions, Projection, Stage, preview_linked_cuts,
        resolve,
    },
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Curve3, FaceId, FaceInfo, Point2, Point3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    glam::DQuat, plane2d::Seg2, tolerance::ToleranceBudget,
};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{
    Clearance, Feed, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath, ValidateOptions,
};

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const START: Point3 = Point3::ZERO;
const END: Point3 = Point3::new(6.0, 0.0, 0.0);

#[path = "link/ramps.rs"]
mod ramps;
#[path = "link/seams.rs"]
mod seams;
#[path = "link/sweeps.rs"]
mod sweeps;

struct Row(Vec<PoseSample>);

impl Row {
    fn new(tips: impl IntoIterator<Item = Point3>, axis: Unit3) -> Self {
        Self(
            tips.into_iter()
                .map(|tip| PoseSample {
                    tip,
                    axis,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(120.0),
                    contact: None,
                    tag: Default::default(),
                })
                .collect(),
        )
    }
}

impl Pattern for Row {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(vec![Pass::Poses {
            info: PassInfo::cut(1, 0.0),
            samples: self.0.clone(),
        }])
    }
}

/// Rows cut one after another, each its own pass.
struct Rows(Vec<Row>);

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self
            .0
            .iter()
            .zip(1..)
            .map(|(row, id)| Pass::Poses {
                info: PassInfo::cut(id, 0.0),
                samples: row.0.clone(),
            })
            .collect())
    }
}

/// Passes that each carry their own way down: the linker only has to
/// reach where each one starts.
struct Levels(Vec<Row>);

impl Pattern for Levels {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self
            .0
            .iter()
            .zip(1..)
            .map(|(row, id)| Pass::Poses {
                info: PassInfo {
                    prepared_entry: true,
                    ..PassInfo::cut(id, 0.0)
                },
                samples: row.0.clone(),
            })
            .collect())
    }
}

fn tool(shape: CutterShape) -> Assembly {
    let diameter = match shape {
        CutterShape::Flat { diameter }
        | CutterShape::Ball { diameter }
        | CutterShape::Drill { diameter, .. } => diameter,
        _ => unreachable!("These coupons use a flat or ball end mill or a drill"),
    };
    Assembly::new(
        Cutter::new(shape, 2.5).unwrap(),
        AssemblyGeometry {
            stickout: 4.0,
            shank_diameter: diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn bounds(min: [f64; 3], max: [f64; 3]) -> Aabb3 {
    Aabb3 {
        min: Point3::from_array(min),
        max: Point3::from_array(max),
    }
}

fn box_mesh(bounds: Aabb3, tilt: DQuat) -> TriMesh {
    boxes_mesh(&[bounds], tilt)
}

/// One mesh of several boxes.
fn boxes_mesh(boxes: &[Aabb3], tilt: DQuat) -> TriMesh {
    const BOX: [[u32; 3]; 12] = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for &Aabb3 { min, max } in boxes {
        let offset = vertices.len() as u32;
        vertices.extend(
            [
                min,
                Point3::new(max.x, min.y, min.z),
                Point3::new(max.x, max.y, min.z),
                Point3::new(min.x, max.y, min.z),
                Point3::new(min.x, min.y, max.z),
                Point3::new(max.x, min.y, max.z),
                max,
                Point3::new(min.x, max.y, max.z),
            ]
            .map(|v| tilt * v),
        );
        triangles.extend(BOX.map(|triangle| triangle.map(|index| index + offset)));
    }
    TriMesh::new(
        vertices,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

fn linked(
    assembly: &Assembly,
    stock: Option<&dyn StockView>,
    fixtures: &[Aabb3],
    tilt: DQuat,
    options: LinkOptions,
) -> Result<(Toolpath, LinkReport), PlanError> {
    linked_with_bound(assembly, stock, fixtures, tilt, options, None)
}

fn linked_with_bound(
    assembly: &Assembly,
    stock: Option<&dyn StockView>,
    fixtures: &[Aabb3],
    tilt: DQuat,
    options: LinkOptions,
    incoming_stock: Option<&dyn StockView>,
) -> Result<(Toolpath, LinkReport), PlanError> {
    let row = Row::new(
        [tilt * START, tilt * END],
        Unit3::new(tilt * Vec3::Z).unwrap(),
    );
    linked_pattern(
        assembly,
        stock,
        fixtures,
        tilt,
        options,
        incoming_stock,
        &row,
    )
}

fn linked_pattern(
    assembly: &Assembly,
    stock: Option<&dyn StockView>,
    fixtures: &[Aabb3],
    tilt: DQuat,
    options: LinkOptions,
    incoming_stock: Option<&dyn StockView>,
    pattern: &dyn Pattern,
) -> Result<(Toolpath, LinkReport), PlanError> {
    let part = box_mesh(bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]), tilt);
    linked_on_part(
        assembly,
        stock,
        fixtures,
        tilt,
        options,
        incoming_stock,
        pattern,
        part,
        BUDGET,
    )
}

#[allow(clippy::too_many_arguments)]
fn linked_on_part(
    assembly: &Assembly,
    stock: Option<&dyn StockView>,
    fixtures: &[Aabb3],
    tilt: DQuat,
    options: LinkOptions,
    incoming_stock: Option<&dyn StockView>,
    pattern: &dyn Pattern,
    part: TriMesh,
    budget: ToleranceBudget,
) -> Result<(Toolpath, LinkReport), PlanError> {
    on_coupon(
        assembly,
        fixtures,
        tilt,
        incoming_stock,
        pattern,
        &part,
        budget,
        |job, env| {
            let resolved = resolve(job, env)?;
            // Every coupon starts at the origin or straight above it.
            let start = resolved.passes[0].samples[0].tip - tilt * START;
            assert!(start.cross(tilt * Vec3::Z).length() < 1e-9);
            let (spans, report) =
                StandardLinker::new(options, stock).link_with_report(&resolved.passes, job, env)?;
            let path = Toolpath {
                op: job.op.clone(),
                tool: job.tool.clone(),
                spans,
                tolerance: resolved.tolerance,
            };
            path.validate(&ValidateOptions {
                budget,
                axis_lever: assembly.reach(),
                ..ValidateOptions::default()
            })
            .unwrap();
            Ok((path, report))
        },
    )
}

/// Run `link` on the coupon's job and planning environment.
#[allow(clippy::too_many_arguments)]
fn on_coupon<T>(
    assembly: &Assembly,
    fixtures: &[Aabb3],
    tilt: DQuat,
    incoming_stock: Option<&dyn StockView>,
    pattern: &dyn Pattern,
    part: &TriMesh,
    budget: ToleranceBudget,
    link: impl FnOnce(&OpInput<'_>, &PlanEnv<'_>) -> T,
) -> T {
    let fixture_meshes: Vec<_> = fixtures.iter().map(|b| box_mesh(*b, tilt)).collect();
    let mut scene = ClearanceScene::new();
    scene.add_part("finished floor", part, 0.0, 0.0).unwrap();
    for (index, fixture) in fixture_meshes.iter().enumerate() {
        scene
            .add_mesh(format!("wall {index}"), ObstacleKind::Fixture, fixture, 0.0)
            .unwrap();
    }
    let bvh = Bvh::new(part);
    let chart = PlaneChart::new(Rigid::from_rotation_translation(tilt, Vec3::ZERO).unwrap());
    let job = OpInput {
        op: OpId("entry coupon".into()),
        tool: ToolId("entry tool".into()),
        chart: &chart,
        region: None,
        pattern,
        policy: &SolverAxes,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        clearance_margin: 0.5,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 100.0,
            plunge: 50.0,
            ramp: 65.0,
            link: 180.0,
            retract: 200.0,
            rapid: None,
        },
        parameters: Default::default(),
    };
    let env = PlanEnv {
        part,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly,
        admissible: &Admissible::All,
        tolerance: budget,
        stock: incoming_stock,
        cancellation: Default::default(),
        progress: None,
    };
    link(&job, &env)
}

fn fixed_moves(path: &Toolpath) -> impl Iterator<Item = &Move> {
    path.spans.iter().flat_map(|span| match span {
        Span::ConstantAxis { moves, .. } => moves.as_slice(),
        _ => panic!("A fixed-axis single-piece coupon needs only fixed-axis spans"),
    })
}

#[test]
fn axial_withdrawal_rapids_from_the_cut_in_a_proven_clear_column() {
    // The row exits the blank at X3. At X6 the entire tool clears
    // the stock even though the tip is below its top.
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-1., -1., -0.2], [3., 1., 0.2])),
        BUDGET.total(),
    )
    .unwrap();
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let (path, _) = linked(
        &milling,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        LinkOptions::default(),
    )
    .unwrap();
    let lift = fixed_moves(&path)
        .skip_while(|m| m.kind != MoveKind::Cut)
        .nth(1)
        .unwrap();
    assert_eq!(lift.curve.start(), END);
    assert_eq!(lift.kind, MoveKind::Rapid);
    assert_eq!(lift.feed, Feed::Rapid);
    assert!(lift.curve.end().z > 0.2);
}

#[test]
fn axial_withdrawal_feeds_beside_stock_and_rapids_once_above_it() {
    let diameter = 0.5;
    let milling = tool(CutterShape::Flat { diameter });
    for gap in [0.0025, 0.02] {
        let stock = AnalyticStock::new(
            StockBlank::Box(bounds(
                [END.x + diameter / 2.0 + gap, -0.3, -0.2],
                [7.0, 0.3, 0.2],
            )),
            BUDGET.total(),
        )
        .unwrap();
        let (path, _) = linked(
            &milling,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            LinkOptions::default(),
        )
        .unwrap();
        let withdrawal = fixed_moves(&path)
            .skip_while(|movement| movement.kind != MoveKind::Cut)
            .nth(1)
            .unwrap();
        assert_eq!(withdrawal.curve.start(), END);
        assert_eq!(withdrawal.kind, MoveKind::Lead, "stock gap {gap} mm");
        // The stock stands 0.2 mm above the cut.
        let fed = withdrawal.curve.length();
        assert!((0.2..2.0).contains(&fed), "fed {fed} mm");
        // Clear of the stock, the rest of the withdrawal is a rapid.
        assert_eq!(fixed_moves(&path).last().unwrap().kind, MoveKind::Rapid);
    }
}

#[test]
fn axial_access_rapids_only_over_the_certified_air_segment() {
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-1.0, 0.45, -0.2], [7.0, 1.0, 0.2])),
        BUDGET.total(),
    )
    .unwrap();
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let (path, _) = linked(
        &milling,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                allow_rapids_inside_stock_bound: true,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    let moves: Vec<_> = fixed_moves(&path).collect();
    let [rapid_in, plunge, cut, lead, rapid_out] = moves.as_slice() else {
        panic!("Expected two axial access segments on each side of the cut: {moves:?}");
    };
    assert_eq!(cut.kind, MoveKind::Cut);
    assert_eq!(plunge.kind, MoveKind::Plunge);
    assert_eq!(lead.kind, MoveKind::Lead);
    assert_eq!(plunge.curve.end(), START);
    assert_eq!(lead.curve.start(), END);
    for rapid in [rapid_in, rapid_out] {
        assert_eq!(rapid.kind, MoveKind::Rapid);
        assert_eq!(rapid.feed, Feed::Rapid);
    }
    assert_eq!(rapid_in.curve.end(), plunge.curve.start());
    assert_eq!(rapid_out.curve.start(), lead.curve.end());
    for height in [plunge.curve.start().z, lead.curve.end().z] {
        assert!((0.2..=0.65).contains(&height), "split height {height} mm");
    }
}

#[test]
fn a_fed_axial_approach_keeps_plunge_feed_near_the_stock_boundary() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_x(90_f64.to_radians())] {
        let axis = tilt * Vec3::Z;
        for (gap, margin) in [(0.001, 0.0), (0.001, 0.0005), (0.3, 0.0)] {
            let local = bounds([-1., -1., -1.], [7., 1., -gap]);
            // Both orientations align the coupon with the stock axes.
            let stock = AnalyticStock::new(
                StockBlank::Box(Aabb3::from_points([tilt * local.min, tilt * local.max])),
                BUDGET.total(),
            )
            .unwrap();
            let (path, _) = linked(
                &milling,
                Some(&stock),
                &[],
                tilt,
                LinkOptions {
                    stock: chipwise_camcore::link::StockOptions {
                        margin,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )
            .unwrap();
            let entry = fixed_moves(&path)
                .take_while(|move_| move_.kind != MoveKind::Cut)
                .last()
                .unwrap();
            assert!(entry.curve.end().length() < 1e-9);
            if gap == 0.001 {
                assert_eq!(entry.kind, MoveKind::Plunge, "{entry:?}");
                assert_eq!(entry.feed, Feed::PerMinute(50.0));
                use chipwise_geom::tolerance::ToleranceStage::{Orientation, Post};
                let execution_error = BUDGET.share(Orientation) + BUDGET.share(Post);
                assert!(entry.curve.start().dot(axis) + gap >= execution_error);
            } else {
                assert_eq!(entry.kind, MoveKind::Link, "{entry:?}");
                assert_eq!(entry.feed, Feed::PerMinute(180.0));
            }
        }
    }
}

#[test]
fn inclined_entry_starts_just_above_the_stock_under_it() {
    // The blank stands 18 mm high beside the entry. A ramp down from its
    // top would be over 20 mm long.
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-0.25, -1.0, -0.2], [0.25, 1.0, 18.0])),
        BUDGET.total(),
    )
    .unwrap();
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let tilt = DQuat::from_rotation_y(0.75);
    for allow_rapids_inside_stock_bound in [true, false] {
        let (path, _) = linked(
            &milling,
            Some(&stock),
            &[],
            tilt,
            LinkOptions {
                stock: chipwise_camcore::link::StockOptions {
                    allow_rapids_inside_stock_bound,
                    ..Default::default()
                },
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![EntryStyle::RampZigzag {
                        ramp_angle: 35.0_f64.to_radians(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let ramp = fixed_moves(&path)
            .filter(|movement| movement.kind == MoveKind::Ramp)
            .map(|movement| movement.curve.length())
            .sum::<f64>();
        assert!((0.0..5.0).contains(&ramp), "ramp {ramp} mm");
    }
}

fn lead_options() -> LinkOptions {
    LinkOptions {
        leads: chipwise_camcore::link::LeadOptions {
            inbound: vec![
                LeadStyle::TangentArc {
                    radius: 3.0,
                    vertical: false,
                },
                LeadStyle::TangentLine { length: 3.0 },
            ],
            side: LeadSide::Left,
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.1,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn lateral_arc_shrinks_in_the_pass_frame_and_falls_back_to_line() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let tilt = DQuat::from_rotation_y(0.47) * DQuat::from_rotation_x(-0.29);

    let check_shrink = |rotation| {
        let wall = bounds([-5.0, 1.3, -0.5], [1.0, 4.0, 1.0]);
        let (path, report) = linked(&milling, None, &[wall], rotation, lead_options()).unwrap();
        let LeadSelection::Style { index: 0, scale } = &report.pieces[0].lead_in else {
            panic!(
                "Expected the shorter first lead: {:?}",
                report.pieces[0].lead_in
            );
        };
        assert!(*scale > 0.0 && *scale < 1.0);
        let lead = fixed_moves(&path)
            .find(|m| m.kind == MoveKind::Lead && m.curve.end() == rotation * START)
            .unwrap();
        assert!((lead.curve.radius().unwrap() - 3.0 * scale).abs() < 1e-8);
        assert_eq!(lead.curve.end(), rotation * START);
        assert!(
            (lead.curve.tangent_at(lead.curve.length()).get() - rotation * Vec3::X).length() < 1e-8
        );
        (*scale, rotation.conjugate() * lead.curve.start())
    };

    let (baseline_scale, baseline_tip) = check_shrink(DQuat::IDENTITY);
    let (tilted_scale, tilted_tip) = check_shrink(tilt);
    assert_eq!(baseline_scale, tilted_scale);
    assert!(baseline_tip.distance(tilted_tip) < 1e-8);

    let near_wall = bounds([-5.0, 0.32, -0.5], [1.0, 4.0, 1.0]);
    let (path, report) = linked(
        &milling,
        None,
        &[near_wall],
        DQuat::IDENTITY,
        lead_options(),
    )
    .unwrap();
    assert!(matches!(
        report.pieces[0].lead_in,
        LeadSelection::Style { index: 1, .. }
    ));
    let lead = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Lead && m.curve.end() == START)
        .unwrap();
    assert!(matches!(lead.curve, Curve3::Line { from, to } if from.x < 0.0 && to == START));
}

#[test]
fn all_lateral_leads_fall_back_axially_or_report_the_blocked_cut_pose() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let side_wall = bounds([-5.0, 0.32, -0.5], [1.0, 4.0, 1.0]);
    let end_wall = bounds([-4.0, -0.2, -0.5], [-0.4, 0.2, 1.0]);
    let (path, report) = linked(
        &milling,
        None,
        &[side_wall, end_wall],
        DQuat::IDENTITY,
        lead_options(),
    )
    .unwrap();
    assert_eq!(report.pieces[0].lead_in, LeadSelection::Axial);
    assert!(fixed_moves(&path).any(|m| {
        m.curve.end() == START && m.curve.start().z > 0.0 && m.curve.start().x == 0.0
    }));

    let roof = bounds([-0.6, -0.6, 4.2], [0.6, 0.6, 6.5]);
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_x(1.1)] {
        let axis = tilt * Vec3::Z;
        let mut policy = lead_options();
        policy.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
            point: axis * 10.0,
            normal: Unit3::new(axis).unwrap(),
        });
        policy.entry.styles = vec![];
        // Use a real blank here. In its absence the rotated coupon's
        // enclosing box can itself block the start before a move is tried.
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: -axis * 9.0 - Vec3::X * 10.0,
                end: -axis * 9.0 + Vec3::X * 12.0,
                radius: 8.35,
            },
            BUDGET.total(),
        )
        .unwrap();
        let err = linked(
            &milling,
            Some(&stock),
            &[side_wall, end_wall, roof],
            tilt,
            policy,
        )
        .expect_err("the roof blocks the axial approach");
        assert_entry_failure(&err);
        let attempt = err.entry_attempt.as_deref().expect("rejected approach");
        let [from, to] = attempt.descent.expect("axial descent was attempted");
        assert!(from.cross(axis).length() < 1e-9);
        assert!(from.dot(axis) >= 10.0 - 1e-9);
        assert_eq!(to, START);
        assert!(attempt.pose.axis.get().distance(axis) < 1e-9);
        assert!(attempt.pose.tip.cross(axis).length() < 1e-9);
        assert!((0.0..from.dot(axis)).contains(&attempt.pose.tip.dot(axis)));
        assert_eq!(attempt.assembly, milling);
        assert_eq!(attempt.obstacle, Some(LeadObstacle::Workholding));
        let hit = err.assembly_contact.as_deref().expect("fixture witness");
        assert_eq!(hit.obstacle_kind, ObstacleKind::Fixture);
        assert_eq!(hit.obstacle_name, "wall 2");
        let contact_height = hit.witness_part_point.dot(axis);
        assert!((4.2 - 1e-9..=6.5 + 1e-9).contains(&contact_height));
        let along_tool = contact_height - attempt.pose.tip.dot(axis);
        assert!((-1e-9..=milling.reach() + 1e-9).contains(&along_tool));
    }
}

fn assert_entry_failure(err: &PlanError) {
    assert_eq!(err.op, OpId("entry coupon".into()));
    assert_eq!(err.stage, Stage::Linking);
    assert_eq!(err.location, Some(START));
    assert!(
        matches!(err.kind, PlanErrorKind::NoAdmissibleEntry),
        "{err}"
    );
    let message = err.message.to_ascii_lowercase();
    assert!(
        message.contains("entry") || message.contains("lead") || message.contains("approach"),
        "{err}"
    );
}

fn blank(x_min: f64) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(bounds([x_min, -3.0, -1.5], [8.0, 3.0, 0.6])),
        DexelSettings {
            spacing: Some(0.15),
            ..DexelSettings::default()
        },
    )
    .unwrap()
}

fn replay(path: &Toolpath, assembly: &Assembly, stock: &DexelStock) {
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), assembly.clone());
    let next = stock
        .commit(
            path,
            &tools,
            CommitOptions {
                budget: BUDGET,
                ..CommitOptions::default()
            },
        )
        .unwrap();
    let record = next.last_commit().unwrap();
    assert!(record.removed_mm3 > 0.0);
    assert!(record.collisions.is_empty(), "{:?}", record.collisions);
}

fn entry_options(entry: Vec<EntryStyle>) -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: entry,
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.12,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn supplied_link_can_retrace_a_cut_but_cannot_cross_uncut_stock() {
    let stock = blank(1.0);
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let pass = |tips, link_at: usize| {
        let mut row = Row::new(tips, Unit3::Z);
        row.0[link_at].kind = MoveKind::Link;
        linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            {
                let mut policy = entry_options(Vec::new());
                policy.transfers.air_feed_mm_min = Some(3500.0);
                policy
            },
            None,
            &row,
        )
    };
    let (path, report) = pass([START, END, START], 2).unwrap();
    assert_eq!(report.stock_commits, 1);
    assert!(fixed_moves(&path).any(|movement| {
        movement.kind == MoveKind::Link
            && movement.feed == Feed::PerMinute(120.0)
            && movement.curve
                == Curve3::Line {
                    from: END,
                    to: START,
                }
    }));
    replay(&path, &assembly, &stock);
    for (tips, link_at) in [
        ([START, END, START + 2.0 * Vec3::Y], 2),
        ([START, END, START], 1),
    ] {
        let error = pass(tips, link_at).unwrap_err();
        assert_eq!(error.stage, Stage::Linking);
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
        assert!(error.message.contains("supplied non-cutting move"));
    }
}

#[test]
fn supplied_flat_shortcut_requires_the_whole_strip_to_be_cut_first() {
    let stock = blank(1.0);
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let a = Point3::new(1.5, 0.0, 0.0);
    let b = Point3::new(3.5, 0.0, 0.0);
    let rail = Vec3::Y * 0.2;
    let plan = |tips: &[Point3], link_at: usize| {
        let mut row = Row::new(tips.iter().copied(), Unit3::Z);
        row.0[link_at].kind = MoveKind::Link;
        linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            LinkOptions {
                entry: chipwise_camcore::link::EntryOptions {
                    styles: Vec::new(),
                    ..Default::default()
                },
                stock: chipwise_camcore::link::StockOptions {
                    margin: 0.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            &row,
        )
    };
    let (path, _) = plan(
        &[
            START,
            a,
            a - rail,
            b - rail,
            b + rail,
            a + rail,
            b + rail,
            b,
            a,
            START,
        ],
        8,
    )
    .unwrap();
    assert!(
        fixed_moves(&path).any(|movement| movement.kind == MoveKind::Link
            && movement.curve == Curve3::Line { from: b, to: a })
    );
    replay(&path, &assembly, &stock);

    let detour = 4.0 * rail;
    let error = plan(&[START, a, a + detour, b + detour, b, a, START], 5).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert!(error.message.contains("supplied non-cutting move"));
}

#[test]
fn tilted_cylinder_retract_uses_stock_height_along_the_tool_axis() {
    let tilt = DQuat::from_rotation_x(0.75);
    let blank = StockBlank::Cylinder {
        start: tilt * Point3::new(4.0, 0.0, -1.5),
        end: tilt * Point3::new(4.0, 0.0, 0.6),
        radius: 3.1,
    };
    let stock = chipwise_stockview::AnalyticStock::new(blank, 0.005).unwrap();
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let (path, _) = linked(
        &assembly,
        Some(&stock),
        &[],
        tilt,
        entry_options(Vec::new()),
    )
    .unwrap();
    // The withdrawal feeds through possible cutter engagement and rapids
    // the rest. It reads the cylinder's own top along the tool axis, not the
    // tilted cylinder's much taller part-frame box.
    let lead = fixed_moves(&path)
        .find(|movement| movement.kind == MoveKind::Lead && movement.curve.start() == tilt * END)
        .unwrap();
    let rise = (tilt.conjugate() * (lead.curve.end() - lead.curve.start())).z;
    assert!((0.6..1.3).contains(&rise), "{rise}");
    assert!(fixed_moves(&path).any(|movement| {
        movement.kind == MoveKind::Rapid && movement.curve.start() == lead.curve.end()
    }));
    let dexels = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(0.15),
            ..DexelSettings::default()
        },
    )
    .unwrap();
    replay(&path, &assembly, &dexels);

    // Starting the same operation from an already sampled cylinder still
    // needs an axial retract just beyond its cap, not a trip to a box corner.
    let (path, _) = linked(
        &assembly,
        Some(&dexels),
        &[],
        tilt,
        entry_options(Vec::new()),
    )
    .unwrap();
    let lead = fixed_moves(&path)
        .find(|movement| movement.kind == MoveKind::Lead && movement.curve.start() == tilt * END)
        .unwrap();
    let rise = (tilt.conjugate() * (lead.curve.end() - lead.curve.start())).z;
    let cap = dexels
        .enclosing_blank()
        .unwrap()
        .support_height(Unit3::new(tilt * Vec3::Z).unwrap());
    assert!((cap..1.3).contains(&rise), "{rise} vs {cap}");
    replay(&path, &assembly, &dexels);
}

#[test]
fn solid_stock_helix_uses_tool_scaled_radius_and_bounded_ramp_angle() {
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let ramp_angle = 0.20_f64;
    let radius_fraction = 0.6;
    let options = entry_options(vec![EntryStyle::Helix {
        radius_fraction,
        ramp_angle,
    }]);
    let (path, report) = linked(&tool, Some(&stock), &[], DQuat::IDENTITY, options).unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 0, .. })
    ));

    let helix = fixed_moves(&path)
        .find(|movement| matches!(movement.curve, Curve3::Helix { .. }))
        .expect("the entry remains an analytic helix");
    assert_eq!(helix.kind, MoveKind::Ramp);
    let radius = helix.curve.radius().unwrap();
    assert!((radius - radius_fraction * 0.8).abs() < 1e-8);
    let rise = helix.curve.start().z - helix.curve.end().z;
    let actual_angle = rise.atan2(radius * helix.curve.sweep().unwrap());
    assert!(rise > 0.0);
    assert!(actual_angle <= ramp_angle + 1e-8);
    assert_eq!(helix.curve.end(), START);
    replay(&path, &tool, &stock);

    let mut no_plunge = path.clone();
    for span in &mut no_plunge.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            for movement in moves.iter_mut().filter(|m| m.kind == MoveKind::Plunge) {
                movement.kind = MoveKind::Rapid;
                movement.feed = Feed::Rapid;
            }
        }
    }
    replay(&no_plunge, &tool, &stock);
}

#[test]
fn a_helix_turns_only_as_far_as_its_rise_after_a_fed_drop_through_air() {
    // The blank's top stands 0.6 mm over the start. At this angle a whole
    // turn of the helix would descend 1.65 mm.
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let ramp_angle = 0.5_f64;
    let options = LinkOptions {
        transfers: chipwise_camcore::link::TransferOptions {
            air_feed_mm_min: Some(3500.0),
            ..Default::default()
        },
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![EntryStyle::Helix {
                radius_fraction: 0.6,
                ramp_angle,
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    let (path, _) = linked(&tool, Some(&stock), &[], DQuat::IDENTITY, options).unwrap();
    let moves: Vec<_> = fixed_moves(&path).collect();
    let [rapid, drop, helix, cut, ..] = moves.as_slice() else {
        panic!("Expected a rapid, a drop and a helix onto the cut: {moves:?}");
    };
    assert_eq!(rapid.kind, MoveKind::Rapid);
    // Below where a rapid is proved, the drop to the top of the helix is
    // in air over the stock and fed as a link, not as a plunge.
    assert_eq!(drop.kind, MoveKind::Link);
    assert_eq!(drop.feed, Feed::PerMinute(3500.0));
    assert_eq!(helix.feed, Feed::PerMinute(65.0));
    assert_eq!(cut.feed, Feed::PerMinute(120.0));
    assert_eq!(drop.curve.end(), helix.curve.start());
    assert!(drop.curve.end().z >= 0.6 + 0.4 - 1e-6, "{drop:?}");
    assert_eq!(helix.kind, MoveKind::Ramp);
    assert_eq!(helix.curve.end(), START);
    assert_eq!(cut.kind, MoveKind::Cut);
    let sweep = helix.curve.sweep().unwrap();
    assert!(sweep < std::f64::consts::TAU, "{sweep} rad");
    let rise = helix.curve.start().z - START.z;
    let angle = rise.atan2(helix.curve.radius().unwrap() * sweep);
    assert!((angle - ramp_angle).abs() < 1e-6, "{angle} rad");
    // Nothing fed as a link touches the stock.
    replay(&path, &tool, &stock);
}

#[test]
fn solid_bound_without_linker_stock_allows_cutting_entry() {
    let stock = blank(-3.0);
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let options = entry_options(vec![EntryStyle::RampAlongPass { ramp_angle: 0.30 }]);
    let (path, report) =
        linked_with_bound(&assembly, None, &[], DQuat::IDENTITY, options, Some(&stock)).unwrap();
    assert_eq!(report.stock_commits, 0);
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::Style { index: 0 })
    );
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .expect("the cutter must ramp into the supplied solid bound");
    assert!(ramp.curve.start().z > 0.6);
    assert_eq!(ramp.curve.end(), START);
    replay(&path, &assembly, &stock);
}

#[test]
fn solid_bound_without_linker_stock_blocks_shank_contact() {
    let stock = blank(-3.0);
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.8 }, 0.25).unwrap(),
        AssemblyGeometry {
            stickout: 3.0,
            shank_diameter: 0.8,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let options = entry_options(vec![EntryStyle::RampAlongPass { ramp_angle: 0.30 }]);
    let failure = linked_with_bound(&assembly, None, &[], DQuat::IDENTITY, options, Some(&stock))
        .expect_err("the shank would enter the uncut stock enclosure");
    assert_entry_failure(&failure);
}

#[test]
fn narrow_entry_uses_straight_ramp_when_the_helix_hits_the_walls() {
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let walls = [
        bounds([-2.0, -1.5, -0.5], [7.5, -0.57, 1.3]),
        bounds([-2.0, 0.57, -0.5], [7.5, 1.5, 1.3]),
    ];
    let ramp_angle = 0.30;
    let options = entry_options(vec![
        EntryStyle::Helix {
            radius_fraction: 0.65,
            ramp_angle,
        },
        EntryStyle::RampAlongPass { ramp_angle },
    ]);
    let (path, report) = linked(&tool, Some(&stock), &walls, DQuat::IDENTITY, options).unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 1, .. })
    ));
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .unwrap();
    let Curve3::Line { from, to } = ramp.curve else {
        panic!("Expected a straight ramp")
    };
    let delta = to - from;
    assert!(delta.z < 0.0);
    assert!((-delta.z).atan2(delta.x.hypot(delta.y)) <= ramp_angle + 1e-8);
    replay(&path, &tool, &stock);
}

#[test]
fn forward_entry_uses_a_runway_before_the_row_or_refuses() {
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let ramp_angle = 0.30;
    let options = entry_options(vec![EntryStyle::RampBeforePass { ramp_angle }]);
    let (path, _) = linked(&tool, Some(&stock), &[], DQuat::IDENTITY, options.clone()).unwrap();
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .unwrap();
    let Curve3::Line { from, to } = ramp.curve else {
        panic!("Expected a straight ramp");
    };
    assert_eq!(to, START);
    assert!(from.x < START.x && from.y == START.y);
    assert!(from.z > START.z && from.z.atan2(-from.x) <= ramp_angle + 1e-8);
    replay(&path, &tool, &stock);

    let wall = bounds([-4.0, -2.0, -0.5], [-0.43, 2.0, 2.0]);
    let error = linked(&tool, Some(&stock), &[wall], DQuat::IDENTITY, options)
        .expect_err("the upstream wall blocks the forward ramp runway");
    assert_entry_failure(&error);
}

#[test]
fn open_side_entry_starts_outside_the_blank_at_cut_depth() {
    let x_min = -0.45;
    let stock = blank(x_min);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let options = entry_options(vec![EntryStyle::FromOutsideStock { max_distance: 4.0 }]);
    let (path, report) = linked(&tool, Some(&stock), &[], DQuat::IDENTITY, options).unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 0, .. })
    ));
    assert!(fixed_moves(&path).any(|m| {
        m.curve.end() == START
            && m.curve.start().z.abs() < 1e-8
            && m.curve.start().x + 0.4 < x_min
            && !matches!(m.kind, MoveKind::Rapid | MoveKind::Link)
    }));
    replay(&path, &tool, &stock);
}

#[test]
fn solid_stock_plunge_requires_a_plunge_capable_shape() {
    let stock = blank(-3.0);
    let flute = tool(CutterShape::Flat { diameter: 0.8 });
    let drill = tool(CutterShape::Drill {
        diameter: 0.8,
        point_angle: 2.05,
    });
    let options = entry_options(vec![EntryStyle::Plunge]);
    assert_entry_failure(
        &linked(&flute, Some(&stock), &[], DQuat::IDENTITY, options.clone())
            .expect_err("a flat profile carries no centre-cut capability"),
    );

    let (path, report) = linked(&drill, Some(&stock), &[], DQuat::IDENTITY, options).unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 0, .. })
    ));
    assert!(fixed_moves(&path).any(|m| {
        m.kind == MoveKind::Plunge && m.curve.end() == START && m.curve.start().z > 0.6
    }));
    replay(&path, &drill, &stock);
}

#[test]
fn vertical_lead_out_is_tangent_and_rises_along_the_local_axis() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let tilt = DQuat::from_rotation_y(0.41) * DQuat::from_rotation_x(-0.28);
    let options = LinkOptions {
        leads: chipwise_camcore::link::LeadOptions {
            outbound: vec![LeadStyle::TangentArc {
                radius: 1.5,
                vertical: true,
            }],
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.1,
            ..Default::default()
        },
        ..Default::default()
    };
    let (path, report) = linked(&milling, None, &[], tilt, options).unwrap();
    assert!(matches!(
        report.pieces[0].lead_out,
        LeadSelection::Style {
            index: 0,
            scale: 1.0,
        }
    ));
    let arc = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Lead && m.curve.start() == tilt * END)
        .unwrap()
        .curve;
    assert!((arc.tangent_at(0.0).get() - tilt * Vec3::X).length() < 1e-8);
    let local_tip = tilt.conjugate() * arc.end();
    assert!(local_tip.distance(END + Vec3::new(1.5, 0.0, 1.5)) < 1e-8);
}

#[test]
fn options_round_trip_and_reject_unknown_fields() {
    let defaults = LinkOptions::default();
    let from_empty = serde_json::from_str::<LinkOptions>("{}").unwrap();
    assert_eq!(from_empty, defaults);
    let sample = lead_options();
    let value = serde_json::to_value(&sample).unwrap();
    assert_eq!(
        serde_json::from_value::<LinkOptions>(value).unwrap(),
        sample
    );
    assert!(serde_json::from_value::<LinkOptions>(serde_json::json!({"unknown_key": 2})).is_err());
}

#[test]
fn short_pass_uses_zigzag_ramp_when_one_leg_cannot_reach_depth() {
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let ramp_angle = 0.07;
    let options = entry_options(vec![
        EntryStyle::RampAlongPass { ramp_angle },
        EntryStyle::RampZigzag { ramp_angle },
    ]);
    let (path, report) = linked(&tool, Some(&stock), &[], DQuat::IDENTITY, options).unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 1, .. })
    ));
    let ramps: Vec<_> = fixed_moves(&path)
        .filter(|m| m.kind == MoveKind::Ramp)
        .collect();
    assert!(ramps.len() >= 2);
    assert!(ramps.iter().all(|m| {
        let delta = m.curve.end() - m.curve.start();
        delta.z < 0.0 && (-delta.z).atan2(delta.x.abs()) <= ramp_angle + 1e-8
    }));
    assert!(ramps.windows(2).all(|pair| {
        let a = pair[0].curve;
        let b = pair[1].curve;
        (a.end().x - a.start().x) * (b.end().x - b.start().x) < 0.0
    }));
    assert_eq!(ramps.last().unwrap().curve.end(), START);
    replay(&path, &tool, &stock);
}

#[test]
fn ramps_stay_off_a_tab_the_pass_climbs_over() {
    // The pass runs level for 2 mm, climbs 0.4 mm over a holding tab and
    // comes back down. What it leaves under the climb is stock, so a ramp
    // that dipped under the pass there would cut the tab away.
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let ramp_angle = 0.07;
    let tab = |x: f64, z: f64| Point3::new(x, 0.0, z);
    let row = Row::new(
        [
            START,
            tab(2.0, 0.0),
            tab(3.0, 0.4),
            tab(4.0, 0.4),
            tab(5.0, 0.0),
            END,
        ],
        Unit3::Z,
    );
    let options = entry_options(vec![
        EntryStyle::RampAlongPass { ramp_angle },
        EntryStyle::RampZigzag { ramp_angle },
    ]);
    let (path, report) = linked_pattern(
        &tool,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        options,
        None,
        &row,
    )
    .unwrap();
    assert!(matches!(
        report.pieces[0].entry.as_ref(),
        Some(EntrySelection::Style { index: 1, .. })
    ));
    let ramps: Vec<_> = fixed_moves(&path)
        .filter(|m| m.kind == MoveKind::Ramp)
        .collect();
    assert!(ramps.len() >= 2);
    for ramp in &ramps {
        for point in [ramp.curve.start(), ramp.curve.end()] {
            assert!(
                (-1e-9..=2.0 + 1e-9).contains(&point.x),
                "ramp reaches x {} over the tab",
                point.x
            );
        }
    }
    assert_eq!(ramps.last().unwrap().curve.end(), START);
}

#[test]
fn a_helix_that_would_sit_in_the_part_is_passed_over() {
    // Under this budget a cut may sit 0.1 mm in the part. An entry may not.
    let coarse = ToleranceBudget::new(0.1, [0.03, 0.03, 0.02, 0.01, 0.01]).unwrap();
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let row = Row::new([START, END], Unit3::Z);
    // The helix of the entry: the side its centre is on, the height it
    // starts at and the angle it turns through.
    let helix_on = |ribs: &[Aabb3]| {
        let mut boxes = vec![bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65])];
        boxes.extend_from_slice(ribs);
        let (path, report) = linked_on_part(
            &tool,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            entry_options(vec![EntryStyle::Helix {
                radius_fraction: 0.6,
                ramp_angle: 0.20,
            }]),
            None,
            &row,
            boxes_mesh(&boxes, DQuat::IDENTITY),
            coarse,
        )
        .unwrap();
        assert!(matches!(
            report.pieces[0].entry.as_ref(),
            Some(EntrySelection::Style { index: 0, .. })
        ));
        fixed_moves(&path)
            .find_map(|movement| match movement.curve {
                Curve3::Helix { center, .. } => Some((
                    center.y,
                    movement.curve.start().z,
                    movement.curve.sweep().unwrap(),
                )),
                _ => None,
            })
            .expect("the entry is a helix")
    };
    // With nothing in the way the helix takes its first side.
    let (side, rise, sweep) = helix_on(&[]);
    assert!(side > 0.0);
    // Ribs of the part beside the start on that side, just outside the
    // cutter's footprint on the row itself. They stand 0.05 mm above where
    // the cutter is a sixth of a turn before it arrives, so a helix on
    // that side would sit about that deep in a rib.
    let top = rise * (std::f64::consts::TAU / 6.0) / sweep + 0.05;
    let ribs = [
        bounds([-1.3, 0.45, -0.66], [-0.75, 0.9, top]),
        bounds([0.75, 0.45, -0.66], [1.3, 0.9, top]),
    ];
    let (side, ..) = helix_on(&ribs);
    assert!(side < 0.0, "the helix still turns over a rib");
}

#[test]
fn a_link_that_would_sit_in_the_part_goes_over_it() {
    // Two rows 1 mm apart, cut there and back with a 0.8 mm cutter, leave
    // a strip 0.2 mm wide between them that neither row touches. Under
    // this budget a cut may sit 0.1 mm in the part. A link may not.
    let coarse = ToleranceBudget::new(0.1, [0.03, 0.03, 0.02, 0.01, 0.01]).unwrap();
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let across = Vec3::Y;
    let rows = Rows(vec![
        Row::new([START, END], Unit3::Z),
        Row::new([END + across, START + across], Unit3::Z),
    ]);
    // The lowest the tool is while a move that is not a cut carries it
    // over the middle of the strip.
    let crossing = |ribs: &[Aabb3]| {
        let mut boxes = vec![bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.01])];
        boxes.extend_from_slice(ribs);
        let (path, _) = linked_on_part(
            &tool,
            None,
            &[],
            DQuat::IDENTITY,
            LinkOptions {
                transfers: chipwise_camcore::link::TransferOptions {
                    cutting_step_max_length: 2.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            &rows,
            boxes_mesh(&boxes, DQuat::IDENTITY),
            coarse,
        )
        .unwrap();
        fixed_moves(&path)
            .filter(|movement| movement.kind != MoveKind::Cut)
            .filter_map(|movement| {
                let (from, to) = (movement.curve.start(), movement.curve.end());
                ((from.y - 0.5) * (to.y - 0.5) < 0.0).then(|| from.z.min(to.z))
            })
            .fold(f64::INFINITY, f64::min)
    };
    // Over a bare floor the tool steps straight across at the rows' height.
    assert_eq!(crossing(&[]), 0.0);
    // A rib of the part in the strip stands 0.05 mm above the cutter's
    // end, so the same step would sit that deep in it.
    let rib = bounds([5.7, 0.45, -0.02], [6.3, 0.55, 0.05]);
    assert!(crossing(&[rib]) >= 0.05, "the link still crosses the rib");
}

#[test]
fn travel_reserve_catches_a_corner_graze_between_the_planning_rays() {
    use chipwise_stockview::{Presence, Region};
    let blank = StockBlank::Box(bounds([0.0; 3], [4.0; 3]));
    let sampled = |pitch| {
        DexelStock::new(
            blank,
            DexelSettings {
                spacing: Some(pitch),
                ..Default::default()
            },
        )
        .unwrap()
    };
    // R1 crosses the corner by 1 - sqrt(2)*0.65 mm. The closest X and
    // Y ray lines are 1.15 mm from the axis on a 1 mm grid. The nearest
    // Z ray is farther still. A finer replay grid sees the crescent.
    let check = |stock: &dyn StockView, margin: f64| {
        stock
            .probe(
                &Region::FlatCutterSweep {
                    from: Point3::new(-0.65, -0.65, 1.0 - margin),
                    to: Point3::new(-0.65, -0.65, 2.0 - margin),
                    axis: Unit3::Z,
                    radius: 1.0 + margin,
                    flute: 2.0 + 2.0 * margin,
                },
                1e-6,
            )
            .presence
    };
    let planning = sampled(1.0);
    let replay = sampled(0.05);
    let reserve = chipwise_camcore::link::travel_clearance(Some(&planning), BUDGET.total());
    assert!(matches!(check(&replay, 0.0), Presence::Material { .. }));
    assert!(matches!(
        check(&planning, reserve),
        Presence::Material { .. }
    ));
}

#[test]
fn travel_over_uncut_stock_clears_the_stock_models_sampling_error() {
    // Two rows cut 0.1 mm into a blank, both from x = 0 to 6, with uncut
    // stock between them. The tool leaves the first row's end in air and
    // crosses over the blank to the second row's start. With a 0.05 mm
    // stock margin a 0.2 mm local lift crosses 0.1 mm above the blank top.
    // A coarse sampled model cannot see stock thinner than about its own
    // cell, so over it the crossing keeps that and the tolerance clear.
    // The second blank stands elsewhere, with its top off the origin, and
    // still fills whole cells, so neither model reaches past the other.
    for blank in [
        bounds([1.0, -3.0, -1.5], [5.0, 4.5, 0.0]),
        bounds([1.5, -2.5, -1.125], [5.5, 4.0, 0.375]),
    ] {
        sampled_crossing_over(blank, blank);
    }
    // The dexel endpoint rounds outward for this top. Compare against
    // the same physical envelope while keeping the programmed depth.
    let blank = bounds([1.5, -2.5, -1.13], [5.5, 4.0, 0.37]);
    let mut envelope = blank;
    envelope.max.z = f64::from(blank.max.z as f32);
    assert!(envelope.max.z > blank.max.z);
    sampled_crossing_over(blank, envelope);
}

fn sampled_crossing_over(blank: Aabb3, envelope: Aabb3) {
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let coarse = DexelStock::new(
        StockBlank::Box(blank),
        DexelSettings {
            spacing: Some(0.5),
            ..DexelSettings::default()
        },
    )
    .unwrap();
    let exact = AnalyticStock::new(StockBlank::Box(envelope), BUDGET.total()).unwrap();
    let depth = blank.max.z - 0.1;
    let at = |y: f64| [Point3::new(0.0, y, depth), Point3::new(6.0, y, depth)];
    let rows = Rows(vec![
        Row::new(at(0.0), Unit3::Z),
        Row::new(at(1.5), Unit3::Z),
    ]);
    // The lowest the tool is above the blank top while a move that is not
    // a cut carries it across the middle of the uncut strip.
    let crossing = |stock: &dyn StockView, stock_margin: f64| {
        let (path, _) = linked_pattern(
            &tool,
            Some(stock),
            &[],
            DQuat::IDENTITY,
            LinkOptions {
                stock: chipwise_camcore::link::StockOptions {
                    margin: stock_margin,
                    ..Default::default()
                },
                transfers: chipwise_camcore::link::TransferOptions {
                    min_lift_height: 0.2,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
            &rows,
        )
        .unwrap();
        fixed_moves(&path)
            .filter(|movement| movement.kind != MoveKind::Cut)
            .filter_map(|movement| {
                let (from, to) = (movement.curve.start(), movement.curve.end());
                ((from.y - 0.75) * (to.y - 0.75) < 0.0).then(|| from.z.min(to.z))
            })
            .fold(f64::INFINITY, f64::min)
            - blank.max.z
    };
    let pitch = coarse.spacing().into_iter().fold(0.0, f64::max);
    let required = 0.5 * 3.0_f64.sqrt() * pitch + BUDGET.total();
    assert!(
        required > 0.4,
        "the coupon needs a pitch coarser than 0.4 mm"
    );
    // Exact stock has no sampling error: the lift is as low as the margin
    // lets it be.
    assert!((crossing(&exact, 0.05) - 0.1).abs() < 1e-9);
    let low = crossing(&coarse, 0.05);
    assert!(
        low >= required - 1e-9,
        "the crossing is {low} mm above uncut stock, under the {required} mm the model can miss"
    );
    // A margin already wider than that is kept as it was.
    let wide = required + 0.1;
    assert_eq!(crossing(&coarse, wide), crossing(&exact, wide));
}

#[test]
fn a_level_starts_low_in_the_slot_the_level_above_cut() {
    // Two levels of one slot through solid stock, each with its own ramp.
    // The first starts above the stock. The second starts 0.3 mm above the
    // floor the first left, inside a slot exactly as wide as the cutter:
    // the stock from before the operation is solid there, and no stock
    // model could prove air between walls that touch the cutter. The tool
    // was there itself, which is the proof.
    let stock = blank(-3.0);
    let tool = tool(CutterShape::Flat { diameter: 0.8 });
    let at = |x: f64, z: f64| Point3::new(x, 0.0, z);
    let level = |tips: [Point3; 3]| {
        let mut row = Row::new(tips, Unit3::Z);
        row.0[1].kind = MoveKind::Ramp;
        row
    };
    let low_start = at(3.0, 0.3);
    let levels = |second_start: Point3| {
        linked_pattern(
            &tool,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            entry_options(Vec::new()),
            None,
            &Levels(vec![
                level([at(0.0, 1.2), at(2.0, 0.0), at(6.0, 0.0)]),
                level([second_start, at(5.0, -0.5), at(6.0, -0.5)]),
            ]),
        )
    };
    let (path, _) = levels(low_start).unwrap();
    let moves: Vec<_> = fixed_moves(&path).collect();
    // The tool comes straight down the slot to the start at the lead
    // feed, not as a plunge.
    let down = moves
        .iter()
        .find(|m| m.curve.end() == low_start)
        .expect("a move ends on the second level's start");
    assert_eq!(down.kind, MoveKind::Lead);
    assert_eq!(down.curve.start().truncate(), low_start.truncate());
    // A start the first level never passed under has no such proof.
    // The same height 0.2 mm to the side of the slot, and where the first
    // level was still on its way down.
    for elsewhere in [low_start + Vec3::Y * 0.2, at(1.0, 0.3)] {
        let error = levels(elsewhere).unwrap_err();
        assert_eq!(error.stage, Stage::Linking);
        assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry, "{error}");
    }
}

#[test]
fn a_start_under_the_operations_own_slot_is_entered_down_that_column() {
    // A slot 1.5 mm up through solid stock, then a piece too short to ramp
    // on, straight under the slot's path, linked against the stock from
    // before the operation. That opens nothing at the start and is solid
    // beside it, so a drop beside stock finds nothing. The column down to
    // the slot's floor is the tool's own, so it comes down that and plunges
    // the rest.
    let stock = DexelStock::new(
        StockBlank::Box(bounds([-3.0, -3.0, -1.5], [8.0, 3.0, 2.0])),
        DexelSettings {
            spacing: Some(0.15),
            ..DexelSettings::default()
        },
    )
    .unwrap();
    let tool = tool(CutterShape::Flat { diameter: 2.0 });
    let at = |x: f64, z: f64| Point3::new(x, 0.0, z);
    let floor = 1.5;
    let mut slot = Row::new([at(0.0, 2.3), at(3.0, floor), at(6.0, floor)], Unit3::Z);
    slot.0[1].kind = MoveKind::Ramp;
    let start = at(4.0, 0.0);
    let piece = Row::new([start, at(4.2, 0.0)], Unit3::Z);
    let levels = Levels(vec![slot, piece]);
    let plan = |drop_beside_stock_rim: f64| {
        linked_pattern(
            &tool,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            {
                let mut policy = entry_options(Vec::new());
                policy.transfers.drop_beside_stock_rim = drop_beside_stock_rim;
                policy.stock.linking = StockLinking::Incoming;
                policy
            },
            None,
            &levels,
        )
    };
    let error = plan(0.0).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry, "{error}");

    let (path, report) = plan(1.0).unwrap();
    assert_eq!(
        report.pieces[1].entry,
        Some(EntrySelection::DropDownOwnColumn)
    );
    let moves: Vec<_> = fixed_moves(&path).collect();
    let plunge = moves
        .iter()
        .position(|m| m.curve.end() == start)
        .expect("a move ends on the piece's start");
    let (down, plunge) = (moves[plunge - 1], moves[plunge]);
    assert_eq!(plunge.kind, MoveKind::Plunge);
    assert!(
        (plunge.curve.length() - floor).abs() < 0.01,
        "{}",
        plunge.curve.length()
    );
    // Fed straight down the slot onto the top of the plunge.
    assert!(
        !matches!(down.kind, MoveKind::Rapid | MoveKind::Cut),
        "{down:?}"
    );
    assert_eq!(down.curve.end(), plunge.curve.start());
    assert_eq!(down.curve.start().truncate(), start.truncate());
    assert!(down.curve.start().z > down.curve.end().z);
    replay(&path, &tool, &stock);
}

#[test]
fn a_start_beside_a_wall_is_entered_by_a_fed_drop() {
    // The blank's side stands 0.1 mm inside the cutter's rim at the start
    // of the row and 0.6 mm above it, so no station at the start is open
    // air below the top of the blank. With no other entry offered the row
    // cannot be entered; with a rim allowance it is dropped onto.
    let stock = blank(0.9);
    let tool = tool(CutterShape::Flat { diameter: 2.0 });
    let plan = |drop_beside_stock_rim: f64| {
        linked(&tool, Some(&stock), &[], DQuat::IDENTITY, {
            let mut policy = entry_options(Vec::new());
            policy.transfers.drop_beside_stock_rim = drop_beside_stock_rim;
            policy
        })
    };
    let refusal = plan(0.0).unwrap_err();
    assert_entry_failure(&refusal);
    // The station failed its air test. No descent was attempted.
    let station = refusal.entry_attempt.as_deref().unwrap();
    assert_eq!(station.obstacle, Some(LeadObstacle::Stock));
    assert_eq!(station.pose.tip, START);
    assert!(station.descent.is_none());
    assert!(refusal.assembly_contact.is_none());
    assert!(
        refusal
            .message
            .contains("Could not verify a clear approach"),
        "{refusal}"
    );

    let (path, report) = plan(0.2).unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::DropBesideStock)
    );
    // The approach from the clearance height comes first, then the drop.
    let entry: Vec<_> = fixed_moves(&path)
        .take_while(|m| m.kind != MoveKind::Cut)
        .collect();
    let [.., fast, slow] = entry.as_slice() else {
        panic!("expected a fast drop and a plunge through the skin: {entry:?}");
    };
    assert_eq!(fast.kind, MoveKind::Plunge);
    assert_eq!(slow.kind, MoveKind::Plunge);
    assert_eq!(fast.feed, Feed::PerMinute(65.0));
    assert_eq!(slow.feed, Feed::PerMinute(50.0));
    // It starts above the blank and comes straight down onto the start.
    assert!(fast.curve.start().z > 0.6);
    assert_eq!(fast.curve.start().truncate(), START.truncate());
    assert_eq!(slow.curve.end(), START);
    assert!(slow.curve.length() < 0.5, "{}", slow.curve.length());
    replay(&path, &tool, &stock);
}

/// An end mill of `diameter` whose flutes are `flutes` long, on a shank
/// `shank` across standing 4 mm out of the holder.
fn fluted(diameter: f64, flutes: f64, shank: f64) -> Assembly {
    flat_with_shank(diameter, flutes, shank, 4.0)
}

fn flat_with_shank(diameter: f64, flutes: f64, shank: f64, stickout: f64) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter }, flutes).unwrap(),
        AssemblyGeometry {
            stickout,
            shank_diameter: shank,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

/// A 0.25 mm radius head under a lip that starts 0.20 mm from the
/// tool axis. The 0.125 mm radius neck clears it, but retracting here
/// sweeps the head through 0.05 mm of material the cut did not reach.
fn undercut_tool() -> Assembly {
    fluted(0.5, 0.1, 0.25)
}

fn projecting_lip(top: f64) -> StockBlank {
    StockBlank::Box(bounds([END.x + 0.2, -0.3, top - 0.8], [7.0, 0.3, top]))
}

#[test]
fn a_piece_the_tool_cannot_lift_out_of_the_last_one_to_reach_says_so() {
    let stock = AnalyticStock::new(projecting_lip(1.0), BUDGET.total()).unwrap();
    let tool = undercut_tool();
    let far = Point3::new(-3.0, 0.0, 0.0);
    let error = linked_pattern(
        &tool,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        {
            let mut policy = entry_options(Vec::new());
            policy.stock.local_clearance = true;
            policy
        },
        None,
        &Rows(vec![
            Row::new([START, END], Unit3::Z),
            Row::new([far, far + Vec3::Y * 4.0], Unit3::Z),
        ]),
    )
    .unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry, "{error}");
    assert_eq!(
        error.finding().limit,
        Some(entry_options(Vec::new()).stock.margin)
    );
    // The withdrawal witness belongs to the preceding pass, while the
    // rejected cut is on a different row.
    assert_eq!(error.location, Some(END), "{error}");
    let trace = &error.omitted.as_deref().unwrap().traces[0];
    assert_eq!(trace.code.as_str(), "plan.entry_withdrawal");
    assert_eq!(trace.tips[0], far.to_array());
    assert!(error.left_out.is_empty());
    assert_eq!(
        error.message,
        "No admissible entry, lead-in or link reaches this piece. Could not verify clearance above the flutes while lifting out of the previous pass. Try longer flutes or rough the wall first."
    );
}

#[test]
fn a_fatal_final_retract_locates_the_last_cut_without_making_it_skippable() {
    let stock = AnalyticStock::new(projecting_lip(1.0), BUDGET.total()).unwrap();
    let mut policy = entry_options(Vec::new());
    policy.stock.local_clearance = true;
    let error = linked_pattern(
        &undercut_tool(),
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        policy,
        None,
        &Row::new([START, END], Unit3::Z),
    )
    .unwrap_err();
    assert_eq!(error.link_refusal, Some(LinkRefusal::FinalRetract));
    assert!(error.left_out.is_empty());
    let cut = error.omitted.unwrap();
    assert_eq!(cut.traces[0].tips.last(), Some(&END.to_array()));
}

/// Rows linked with `skip_unlinkable` under the lip at `END`.
fn linked_beside_block(rows: Vec<Row>, options: LinkOptions) -> (Toolpath, LinkReport) {
    linked_beside(1.0, rows, options)
}

/// [linked_beside_block] with the block's top at `top`.
fn linked_beside(top: f64, rows: Vec<Row>, options: LinkOptions) -> (Toolpath, LinkReport) {
    let stock = AnalyticStock::new(projecting_lip(top), BUDGET.total()).unwrap();
    linked_pattern(
        &undercut_tool(),
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        {
            let mut policy = options;
            policy.stock.local_clearance = true;
            policy.schedule.skip_unlinkable = true;
            policy
        },
        None,
        &Rows(rows),
    )
    .unwrap()
}

/// The pieces a report says were left out, and the band it says passed
/// some over, if any. The path itself carries no note of them.
fn omissions(path: &Toolpath, report: &LinkReport) -> (Vec<OmittedCut>, Option<OmittedCut>) {
    assert!(
        !path.spans.iter().any(|span| matches!(
            span,
            Span::Event(chipwise_toolpath::MachineEvent::Comment(_))
        )),
        "{:?}",
        path.spans
    );
    let (bands, pieces): (Vec<_>, Vec<_>) = report
        .omitted
        .iter()
        .cloned()
        .partition(|cut| matches!(cut.scope, Omission::Band { .. }));
    assert!(bands.len() <= 1, "{bands:?}");
    (pieces, bands.into_iter().next())
}

fn code(cut: &OmittedCut) -> &str {
    cut.finding.code.as_str()
}

#[test]
fn a_last_piece_with_no_way_in_is_not_what_is_taken_back() {
    // The open row retracts. The next ends beside the block and cannot
    // lift out. The last starts inside the block, where no entry is
    // offered, so partial coverage passes over it and it adds nothing.
    // The row before it is the one taken back.
    let open = Point3::new(0.0, -4.0, 0.0);
    let inside = Point3::new(6.5, 0.0, 0.5);
    let (path, report) = linked_beside_block(
        vec![
            Row::new([START, open], Unit3::Z),
            Row::new([START + Vec3::X, END], Unit3::Z),
            Row::new([inside, inside + Vec3::X * 0.3], Unit3::Z),
        ],
        {
            let mut policy = entry_options(Vec::new());
            policy.schedule.allow_partial_coverage = true;
            policy.stock.linking = StockLinking::Incoming;
            policy
        },
    );
    let ids: Vec<_> = report.pieces.iter().map(|piece| piece.pass_id).collect();
    let (pieces, band) = omissions(&path, &report);
    assert_eq!(ids, [1], "{pieces:?}");
    // The row taken back is left out where it ends, for its final retract.
    let [piece] = pieces.as_slice() else {
        panic!("{pieces:?}")
    };
    assert_eq!(code(piece), "plan.final_retract");
    assert_eq!(piece.at(), Some(END));
    assert!(piece.finding.op.is_some(), "{piece:?}");
    assert_eq!(piece.finding.severity, chipwise_finding::Severity::Note);
    assert_eq!(piece.finding.class, chipwise_finding::Class::Skipped);
    // The band counts the row passed over and the row taken back, of the
    // three scheduled, and names the first refusal as no cause is shared.
    let band = band.expect("partial coverage");
    assert_eq!(band.scope, Omission::Band { left: 2, of: 3 });
    assert!(code(&band).starts_with("plan.entry_"), "{band:?}");
    assert!(band.at().is_some(), "{band:?}");
    assert_eq!(report.omitted[0], band);
    assert!(piece.counted_in_band);
    assert_eq!(
        band.causes,
        [
            (band.finding.code.clone(), 1),
            (piece.finding.code.clone(), 1)
        ]
    );
    assert_eq!(band.traces.len(), 2);
    let entry = &band.traces[0];
    assert_eq!(entry.tips[0], inside.to_array());
    assert_eq!(
        entry.tips.last(),
        Some(&(inside + Vec3::X * 0.3).to_array())
    );
    let exit = &band.traces[1];
    assert_eq!(exit.code.as_str(), "plan.final_retract");
    assert_eq!(exit.tips.last(), Some(&END.to_array()));
}

#[test]
fn taking_back_a_trapped_row_reopens_later_independent_cuts() {
    let open = Point3::new(0.0, -4.0, 0.0);
    let far = Point3::new(-3.0, 0.0, 0.0);
    let inside = Point3::new(6.5, 0.0, 0.5);
    for (linking, partial) in [
        (StockLinking::Incoming, false),
        (StockLinking::Incoming, true),
        // An analytic blank switches from rolling to incoming after
        // the failed entry at row 3 asks for a private stock commit.
        (StockLinking::Rolling, false),
    ] {
        let mut options = entry_options(Vec::new());
        options.stock.linking = linking;
        options.schedule.allow_partial_coverage = partial;
        let (path, report) = linked_beside_block(
            vec![
                Row::new([START, open], Unit3::Z),
                Row::new([START + Vec3::X, END], Unit3::Z),
                Row::new([inside, inside + Vec3::X * 0.3], Unit3::Z),
                Row::new([far, far + Vec3::Y * 4.0], Unit3::Z),
                Row::new([far + Vec3::X, far + Vec3::X + Vec3::Y * 4.0], Unit3::Z),
            ],
            options,
        );
        // Row 2 cannot retract, and row 3 has no way in. Rows 4 and 5
        // need only a fresh approach from the previous surviving cut.
        let ids: Vec<_> = report.pieces.iter().map(|p| p.pass_id).collect();
        assert_eq!(ids, [1, 4, 5]);
        let (pieces, band) = omissions(&path, &report);
        assert_eq!(
            pieces
                .iter()
                .filter(|p| code(p) == "plan.final_retract")
                .count(),
            1
        );
        if partial {
            assert_eq!(pieces.len(), 1);
            assert_eq!(band.unwrap().scope, Omission::Band { left: 2, of: 5 });
        } else {
            assert_eq!(pieces.len(), 2);
            assert!(pieces.iter().any(|p| p.at() == Some(inside)));
            assert!(band.is_none());
        }
        let ends: Vec<_> = fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .map(|m| m.curve.end())
            .collect();
        assert_eq!(
            ends,
            [open, far + Vec3::Y * 4.0, far + Vec3::X + Vec3::Y * 4.0]
        );
    }
}

#[test]
fn a_trapped_row_from_a_previous_stock_batch_must_be_rolled_back_too() {
    let stock = DexelStock::new(
        projecting_lip(1.0),
        DexelSettings {
            spacing: Some(0.02),
            ..DexelSettings::default()
        },
    )
    .unwrap();
    let open = Point3::new(0.0, -4.0, 0.0);
    let far = Point3::new(-3.0, 0.0, 0.0);
    let mut options = entry_options(Vec::new());
    options.stock.local_clearance = true;
    options.schedule.skip_unlinkable = true;
    let (path, report) = linked_pattern(
        &undercut_tool(),
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        options,
        None,
        &Rows(vec![
            Row::new([START, open], Unit3::Z),
            Row::new([START + Vec3::X, END], Unit3::Z),
            Row::new([far, far + Vec3::Y * 4.0], Unit3::Z),
        ]),
    )
    .unwrap();
    let ids: Vec<_> = report.pieces.iter().map(|piece| piece.pass_id).collect();
    assert_eq!(ids, [1, 3]);
    let (pieces, band) = omissions(&path, &report);
    assert_eq!(pieces.len(), 1);
    assert_eq!(code(&pieces[0]), "plan.final_retract");
    assert_eq!(pieces[0].at(), Some(END));
    assert!(band.is_none());
}

#[test]
fn finishing_drop_needs_a_proven_skin_and_permission_to_drop() {
    let assembly = tool(CutterShape::Flat { diameter: 2.0 });
    let plan = |tilt: DQuat, top: f64, rim: f64, styles| {
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3::from_points([
                tilt * Point3::new(-3.0, -3.0, -1.0),
                tilt * Point3::new(9.0, 3.0, top),
            ])),
            BUDGET.total(),
        )
        .unwrap();
        let mut policy = entry_options(styles);
        policy.transfers.drop_beside_stock_rim = rim;
        policy.stock.linking = StockLinking::Incoming;
        policy.stock.finish = Some(chipwise_camcore::link::FinishStockLimits {
            skin_mm: 0.15,
            max_depth_mm: 0.6,
            max_width_mm: 2.0,
        });
        linked(&assembly, Some(&stock), &[], tilt, policy)
    };
    for tilt in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let (path, report) = plan(tilt, 0.08, 0.5, vec![]).unwrap();
        assert_eq!(
            report.pieces[0].entry,
            Some(EntrySelection::DropThroughSkin)
        );
        let plunge = fixed_moves(&path).find(|m| m.curve.end() == START).unwrap();
        assert_eq!(plunge.kind, MoveKind::Plunge);
        assert!(plunge.curve.length() <= 0.15 + BUDGET.total() + 1e-9);
        assert!(plunge.curve.start().dot(tilt * Vec3::Z) > 0.08);
        // No implicit drop when disabled, or into material whose depth
        // would be legal for side cutting but exceeds the skin.
        for (top, rim) in [(0.08, 0.0), (0.35, 0.5)] {
            let err = plan(tilt, top, rim, vec![]).unwrap_err();
            assert_eq!(err.kind, PlanErrorKind::NoAdmissibleEntry, "{err}");
        }
        let (_, ramp) = plan(
            tilt,
            0.08,
            0.5,
            vec![EntryStyle::RampBeforePass {
                ramp_angle: 10_f64.to_radians(),
            }],
        )
        .unwrap();
        assert_eq!(
            ramp.pieces[0].entry,
            Some(EntrySelection::Style { index: 0 })
        );
    }
}

#[test]
fn continuing_a_cut_can_escape_without_retracting_at_the_join() {
    let away = END - 4.0 * Vec3::Y;
    let (path, report) = linked_beside_block(
        vec![
            Row::new([START, END], Unit3::Z),
            Row::new([END, away], Unit3::Z),
        ],
        entry_options(Vec::new()),
    );
    assert_eq!(report.pieces.len(), 2);
    assert_eq!(omissions(&path, &report), (Vec::new(), None));
    let moves: Vec<_> = fixed_moves(&path).collect();
    assert!(moves.windows(2).any(|pair| {
        pair[0].kind == MoveKind::Cut
            && pair[0].curve.end() == END
            && pair[1].kind == MoveKind::Cut
            && pair[1].curve.end() == away
    }));
}

#[test]
fn a_blocked_exit_can_shorten_only_an_obstacle_clipped_end() {
    use chipwise_camcore::pipeline::SplitReason;
    let stock = AnalyticStock::new(projecting_lip(1.0), BUDGET.total()).unwrap();
    let far = Point3::new(-3.0, 0.0, 0.0);
    let rows = Rows(vec![
        Row::new([START, END], Unit3::Z),
        Row::new([far, far + 4.0 * Vec3::Y], Unit3::Z),
    ]);
    let target = box_mesh(
        bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    let plan = |split| {
        on_coupon(
            &undercut_tool(),
            &[],
            DQuat::IDENTITY,
            None,
            &rows,
            &target,
            BUDGET,
            |job, env| {
                let mut passes = resolve(job, env)?.passes;
                // The same pass runs on both sides of the split. The first
                // piece has a proven entry and only its exit is trapped.
                passes[0].split_before = Some(SplitReason::PoseCollision);
                passes[0].split_after = split;
                passes[1].info.id = passes[0].info.id;
                passes[1].split_before = split;
                let mut options = entry_options(Vec::new());
                options.stock.local_clearance = true;
                options.stock.linking = StockLinking::Incoming;
                options.schedule.skip_unlinkable = true;
                StandardLinker::new(options, Some(&stock)).link_with_report(&passes, job, env)
            },
        )
    };
    for split in [None, Some(SplitReason::OffTarget)] {
        let (_, report) = plan(split).unwrap();
        assert_eq!(report.pieces.len(), 1);
        assert_eq!(report.pieces[0].piece_index, 1);
        assert_eq!(report.omitted.len(), 1);
        assert_eq!(code(&report.omitted[0]), "plan.final_retract");
    }
    let (spans, report) = plan(Some(SplitReason::SweepCollision)).unwrap();
    assert_eq!(report.pieces.len(), 2);
    let [tail] = report.omitted.as_slice() else {
        panic!("expected the omitted tail, found {:?}", report.omitted);
    };
    assert_eq!(code(tail), "plan.final_retract");
    let cut = spans
        .iter()
        .find_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().find(|m| m.kind == MoveKind::Cut),
            _ => None,
        })
        .unwrap();
    assert_eq!(cut.curve.start(), START);
    let end = cut.curve.end();
    assert!(end.x < END.x && end.x > END.x - 0.5, "{end:?}");
    let source = tail.interval.expect("directed source interval");
    assert_eq!(source.piece_index, 0);
    assert!(!source.reversed);
    assert_eq!(source.start.0, 0);
    assert!((START.lerp(END, source.start.1).distance(end)) < 1e-9);
    assert_eq!(source.end, (1, 0.0));
    let [trace] = tail.traces.as_slice() else {
        panic!("expected one trace from the shortened end to the original end");
    };
    assert!((Point3::from_array(trace.tips[0]).distance(end)) < 1e-9);
    assert_eq!(trace.tips.last(), Some(&END.to_array()));
}

#[test]
fn shortened_run_can_reach_a_clear_column_with_its_deferred_lead() {
    use chipwise_camcore::pipeline::SplitReason;

    let stock = AnalyticStock::new(projecting_lip(1.0), BUDGET.total()).unwrap();
    let target = box_mesh(
        bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    // The last 0.02 mm heads into the lip. Backing up 0.125 mm
    // exposes the preceding wall-parallel tangent, still under the lip.
    let beside = Point3::new(5.98, -1.0, 0.0);
    let corner = Point3::new(beside.x, 0.0, 0.0);
    let retained = beside.lerp(corner, 1.0 - (0.125 - corner.distance(END)));
    let plan = |stock: &AnalyticStock, tail: &[Point3], lead, skip, continue_run| {
        let mut rows = vec![Row::new(
            [START, beside].into_iter().chain(tail.iter().copied()),
            Unit3::Z,
        )];
        if continue_run {
            rows.push(Row::new([retained, retained + Vec3::Y], Unit3::Z));
        }
        on_coupon(
            &undercut_tool(),
            &[],
            DQuat::IDENTITY,
            None,
            &Rows(rows),
            &target,
            BUDGET,
            |job, env| {
                let mut passes = resolve(job, env)?.passes;
                passes[0].split_after = Some(SplitReason::SweepCollision);
                let mut options = entry_options(Vec::new());
                options.stock.local_clearance = true;
                options.stock.margin = 0.02;
                options.stock.linking = StockLinking::Incoming;
                options.schedule.skip_unlinkable = skip;
                options.leads.at_run_ends = true;
                options.transfers.max_stay_down_distance = Some(0.01);
                options.transfers.direct_link_max_length = 0.01;
                if lead {
                    options.leads.outbound = vec![LeadStyle::TangentLine { length: 0.8 }];
                }
                StandardLinker::new(options, Some(stock)).link_with_report(&passes, job, env)
            },
        )
    };
    assert_eq!(
        plan(&stock, &[corner, END], true, false, false)
            .unwrap_err()
            .link_refusal,
        Some(LinkRefusal::FinalRetract)
    );
    assert_eq!(
        plan(&stock, &[retained], false, false, false)
            .unwrap_err()
            .link_refusal,
        Some(LinkRefusal::FinalRetract)
    );
    for continue_run in [false, true] {
        let (direct, direct_report) = plan(&stock, &[retained], true, false, continue_run).unwrap();
        let (recovered, report) = plan(&stock, &[corner, END], true, true, continue_run).unwrap();
        assert_eq!(recovered, direct);
        assert_eq!(report.pieces, direct_report.pieces);
        if continue_run {
            assert_eq!(report.pieces.len(), 2);
            assert_eq!(
                report.pieces[1].incoming,
                chipwise_camcore::link::LinkKind::Direct
            );
        } else {
            assert_eq!(
                report.pieces[0].lead_out,
                LeadSelection::Style {
                    index: 0,
                    scale: 1.0
                }
            );
        }
        let [omitted] = report.omitted.as_slice() else {
            panic!("expected only an omitted tail: {:?}", report.omitted);
        };
        assert_eq!(code(omitted), "plan.final_retract");
        assert_eq!(
            omitted.interval.unwrap().start,
            (1, 1.0 - (0.125 - corner.distance(END)))
        );
    }

    // The same tangent no longer escapes when the lip also overhangs
    // every offered lead endpoint. Recovery must try a different inset.
    let long_lip = AnalyticStock::new(
        StockBlank::Box(bounds([END.x + 0.2, -0.3, 0.2], [7.0, 1.5, 1.0])),
        BUDGET.total(),
    )
    .unwrap();
    assert_eq!(
        plan(&long_lip, &[retained], true, false, false)
            .unwrap_err()
            .link_refusal,
        Some(LinkRefusal::FinalRetract)
    );
    let fallback = beside.lerp(corner, 1.0 - (0.5 - corner.distance(END)));
    let (direct, direct_report) = plan(&long_lip, &[fallback], true, false, false).unwrap();
    let (recovered, report) = plan(&long_lip, &[corner, END], true, true, false).unwrap();
    assert_eq!(recovered, direct);
    assert_eq!(report.pieces, direct_report.pieces);
    assert_eq!(report.omitted.len(), 1);
}

#[test]
fn stock_in_the_middle_of_a_stroke_only_blocks_the_intersecting_part() {
    let assembly = fluted(0.5, 0.1, 0.5);
    let plan = |start: f64, skip: bool, linking, partial| {
        let stock = AnalyticStock::new(
            StockBlank::Box(bounds([start, -0.3, -0.2], [3.0, 0.3, 1.0])),
            BUDGET.total(),
        )
        .unwrap();
        let mut policy = entry_options(Vec::new());
        policy.stock.linking = linking;
        policy.stock.local_clearance = true;
        policy.schedule.skip_unlinkable = skip;
        policy.schedule.allow_partial_coverage = partial;
        linked(&assembly, Some(&stock), &[], DQuat::IDENTITY, policy)
    };
    assert_eq!(
        plan(2.0, false, StockLinking::Incoming, false)
            .unwrap_err()
            .link_refusal,
        Some(LinkRefusal::CutStockClearance),
    );
    for (linking, partial) in [
        (StockLinking::Incoming, false),
        (StockLinking::Incoming, true),
        (StockLinking::Rolling, false),
    ] {
        for start in [2.0, -1.0] {
            let (path, report) = plan(start, true, linking, partial).unwrap();
            let cuts: Vec<_> = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .collect();
            assert_eq!(cuts.len(), if start > 0.0 { 2 } else { 1 });
            assert_eq!(report.pieces.len(), cuts.len());
            assert!(
                report
                    .pieces
                    .iter()
                    .all(|p| p.piece_index == 0 && p.pass_id == 1)
            );
            if start > 0.0 {
                assert_eq!(cuts[0].curve.start(), START);
                assert!((1.25..1.75).contains(&cuts[0].curve.end().x));
            }
            let last = cuts.last().unwrap();
            assert!((3.25..3.75).contains(&last.curve.start().x));
            assert_eq!(last.curve.end(), END);
            let (pieces, band) = omissions(&path, &report);
            assert_eq!(
                band.map(|b| b.scope),
                partial.then_some(Omission::Band {
                    left: 1,
                    of: cuts.len() + 1,
                })
            );
            assert_eq!(pieces.len(), 1);
            let gap = &pieces[0];
            assert_eq!(code(gap), "plan.stock_clearance");
            // The witness is the tool centre at a refused sweep. The
            // shank reaches the block one radius before its centre does.
            let x = gap.at().unwrap().x;
            let contact = (start - 0.25).max(0.0);
            assert!((x - contact).abs() < 0.05, "{gap:?}");
        }
    }
}

#[test]
fn separate_stock_gaps_preserve_the_clear_turn_between_them() {
    let assembly = fluted(0.5, 0.1, 0.5);
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([2.0, -0.3, -0.2], [3.0, 2.3, 1.0])),
        BUDGET.total(),
    )
    .unwrap();
    let next = Vec3::Y * 2.0;
    let row = Row::new([START, END, END + next, START + next], Unit3::Z);
    let mut policy = entry_options(Vec::new());
    policy.stock.local_clearance = true;
    policy.stock.linking = StockLinking::Incoming;
    policy.schedule.skip_unlinkable = true;
    policy.schedule.allow_partial_coverage = true;
    let (path, report) = linked_pattern(
        &assembly,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        policy,
        None,
        &row,
    )
    .unwrap();
    let (pieces, band) = omissions(&path, &report);
    assert_eq!(band.unwrap().scope, Omission::Band { left: 2, of: 5 });
    assert_eq!(report.pieces.len(), 3);
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0].at().unwrap().y, 0.0);
    assert_eq!(pieces[1].at().unwrap().y, 2.0);
    let cuts: Vec<_> = fixed_moves(&path)
        .filter(|m| m.kind == MoveKind::Cut)
        .collect();
    assert_eq!(cuts.len(), 5);
    assert_eq!(cuts[0].curve.start(), START);
    assert_eq!(cuts[2].curve.start(), END);
    assert_eq!(cuts[2].curve.end(), END + next);
    assert_eq!(cuts[4].curve.end(), START + next);
}

fn bored_stock(hole: Point3, radius: f64, lip: f64) -> DexelStock {
    let bore = Toolpath {
        op: OpId("bore".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: hole + (lip + 1.0) * Vec3::Z,
                    to: hole - Vec3::Z,
                },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };

    let mut tools = ToolTable::new();
    tools.insert(
        bore.tool.clone(),
        flat_with_shank(2.0 * radius, lip + 2.0, 4.0, lip + 4.0),
    );
    fine_stock(bounds([-7.0, -7.0, -1.0], [10.0, 7.0, lip]))
        .commit(
            &bore,
            &tools,
            CommitOptions {
                budget: BUDGET,
                ..Default::default()
            },
        )
        .unwrap()
}

#[test]
fn a_shank_withdrawal_inside_a_bore_does_not_depend_on_the_length_in_air() {
    // Move radially out from the center of a 6 mm deep pocket. The shank
    // has 0.25 mm to the wall all the way up. Extra travel above the lip
    // cannot affect that clearance.
    let assembly = flat_with_shank(2.0, 1.0, 6.0, 16.0);
    let row = Row::new([START, 3.0 * Vec3::X], Unit3::Z);
    let stock = bored_stock(START, 6.25, 6.0);
    for height in [13., 20., 30., 48.] {
        let mut policy = entry_options(Vec::new());
        policy.stock.local_clearance = true;
        policy.stock.linking = StockLinking::Incoming;
        policy.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
            point: Point3::Z * height,
            normal: Unit3::Z,
        });
        let target = height + policy.clearance.retract_distance;
        let (path, report) = linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            policy,
            None,
            &row,
        )
        .unwrap_or_else(|err| panic!("plane {height}: {err:?}"));
        assert!(report.omitted.is_empty());
        let end = fixed_moves(&path).last().unwrap().curve.end();
        assert!(end.distance(Vec3::new(3., 0., target)) < 1e-7, "{end:?}");
    }
}

#[test]
fn a_shank_orbit_uses_the_previously_cut_bore_without_a_part_removal_permit() {
    // The outside of the shank sweeps radius 3 + 2. Shift the bore
    // away from the arc to catch the shank midway but clear both ends.
    let center = 3.0 * Vec3::X;
    let assembly = fluted(1.0, 0.5, 4.0);
    let part = box_mesh(
        bounds([-6.0, -6.0, -2.0], [12.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    let arc = Curve3::Arc {
        from: START,
        to: END,
        center,
        normal: Unit3::new(-Vec3::Z).unwrap(),
    };
    let link = |offset: f64| {
        let stock = bored_stock(center - offset * Vec3::Y, 5.3, 1.25);
        let row = Row::new([START, END], Unit3::Z);
        on_coupon(
            &assembly,
            &[],
            DQuat::IDENTITY,
            None,
            &row,
            &part,
            BUDGET,
            |job, env| {
                let mut passes = resolve(job, env).unwrap().passes;
                passes[0].curves = vec![arc];
                let mut policy = entry_options(Vec::new());
                policy.stock.local_clearance = true;
                policy.stock.linking = StockLinking::Incoming;
                StandardLinker::new(policy, Some(&stock)).link_with_report(&passes, job, env)
            },
        )
    };
    assert_eq!(
        link(0.55).unwrap_err().link_refusal,
        Some(LinkRefusal::CutStockClearance),
    );
    let (spans, report) = link(0.0).unwrap();
    assert!(report.omitted.is_empty());
    let cuts: Vec<_> = spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|m| m.kind == MoveKind::Cut)
        .map(|m| m.curve)
        .collect();
    assert_eq!(cuts, [arc]);
}

#[test]
fn a_stock_interruption_on_a_circular_cut_keeps_two_arcs() {
    let assembly = fluted(0.5, 0.1, 0.5);
    // An obstacle crosses the middle of a 3 mm radius semicircle. A
    // straight chord between the endpoints would miss it altogether.
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([2.0, 2.4, -0.2], [4.0, 3.5, 1.0])),
        BUDGET.total(),
    )
    .unwrap();
    let row = Row::new([START, END], Unit3::Z);
    let part = box_mesh(
        bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    let center = 3.0 * Vec3::X;
    let normal = Unit3::new(-Vec3::Z).unwrap();
    let (spans, report) = on_coupon(
        &assembly,
        &[],
        DQuat::IDENTITY,
        None,
        &row,
        &part,
        BUDGET,
        |job, env| {
            let mut passes = resolve(job, env).unwrap().passes;
            passes[0].curves = vec![Curve3::Arc {
                from: START,
                to: END,
                center,
                normal,
            }];
            let mut policy = entry_options(Vec::new());
            policy.stock.local_clearance = true;
            policy.stock.linking = StockLinking::Incoming;
            policy.schedule.skip_unlinkable = true;
            StandardLinker::new(policy, Some(&stock))
                .link_with_report(&passes, job, env)
                .unwrap()
        },
    );
    assert_eq!(report.omitted.len(), 1);
    assert_eq!(code(&report.omitted[0]), "plan.stock_clearance");
    let cuts: Vec<_> = spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().find(|m| m.kind == MoveKind::Cut),
            _ => None,
        })
        .collect();
    assert_eq!(cuts.len(), 2);
    assert_eq!(cuts[0].curve.start(), START);
    assert_eq!(cuts[1].curve.end(), END);
    assert!(cuts[0].curve.end().x < 1.75);
    assert!(cuts[1].curve.start().x > 4.25);
    let original = Curve3::Arc {
        from: START,
        to: END,
        center,
        normal,
    };
    let source = report.omitted[0].interval.expect("omitted arc interval");
    assert_eq!(source.piece_index, 0);
    assert!(!source.reversed);
    let (start, end) = (source.start, source.end);
    assert_eq!((start.0, end.0), (0, 0));
    assert!(start.1 > 0.0 && start.1 < end.1 && end.1 < 1.0);
    assert!(
        original
            .point_at(start.1 * original.length())
            .distance(cuts[0].curve.end())
            < 1e-9
    );
    assert!(
        original
            .point_at(end.1 * original.length())
            .distance(cuts[1].curve.start())
            < 1e-9
    );
    for m in cuts {
        let Curve3::Arc {
            center: actual,
            normal: axis,
            ..
        } = m.curve
        else {
            panic!("{m:?}")
        };
        assert_eq!(actual, center);
        assert_eq!(axis, normal);
        assert!(m.curve.length() > 2.0);
    }
}

#[test]
fn every_trailing_piece_that_cannot_lift_out_is_taken_back() {
    // The open row retracts. The next two both end beside the block, the
    // second carrying on along it from where the first ends, so neither
    // can lift out. Both are taken back and the open row finishes the path.
    let open = Point3::new(0.0, -4.0, 0.0);
    let (path, report) = linked_beside_block(
        vec![
            Row::new([START, open], Unit3::Z),
            Row::new([START + Vec3::X, END], Unit3::Z),
            Row::new([END, END + Vec3::Y * 0.2], Unit3::Z),
        ],
        entry_options(Vec::new()),
    );
    let ids: Vec<_> = report.pieces.iter().map(|piece| piece.pass_id).collect();
    let (pieces, band) = omissions(&path, &report);
    assert_eq!(ids, [1], "{pieces:?}");
    assert!(band.is_none(), "{band:?}");
    // Each piece keeps its own place: the later one, taken back first,
    // ends 0.2 mm along Y from where the earlier one ends.
    let codes: Vec<_> = pieces.iter().map(code).collect();
    assert_eq!(codes, ["plan.final_retract"; 2]);
    let mut places: Vec<_> = pieces.iter().map(|piece| piece.at().unwrap()).collect();
    places.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(places, [END, END + Vec3::Y * 0.2]);

    // With the block cut down below the rows, nothing stands above the
    // flutes: every row is linked and nothing is left out.
    let (path, report) = linked_beside(
        -0.1,
        vec![
            Row::new([START, open], Unit3::Z),
            Row::new([START + Vec3::X, END], Unit3::Z),
            Row::new([END, END + Vec3::Y * 0.2], Unit3::Z),
        ],
        entry_options(Vec::new()),
    );
    assert_eq!(report.pieces.len(), 3);
    assert_eq!(omissions(&path, &report), (Vec::new(), None));
}

#[test]
fn a_prefix_that_misses_the_next_row_cannot_clear_its_shank() {
    let stock = blank(1.5);
    // The first row skims 0.1 mm at Y0. Its removal cannot help
    // the next row at Y2, which enters 0.6 mm with 0.25 mm flutes.
    let high = Vec3::Z * 0.5;
    let low = Vec3::Y * 2.;
    let error = linked_pattern(
        &fluted(0.8, 0.25, 0.8),
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        entry_options(Vec::new()),
        None,
        &Rows(vec![
            Row::new([START + high, END + high], Unit3::Z),
            Row::new([START + low, END + low], Unit3::Z),
        ]),
    )
    .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved, "{error}");
    assert_eq!(
        error.link_refusal,
        Some(chipwise_camcore::pipeline::LinkRefusal::CutStockClearance)
    );
    let finding = error.finding();
    assert_eq!(finding.code.as_str(), "plan.stock_clearance");
    assert_eq!(finding.class, chipwise_finding::Class::Inconclusive);
    assert_eq!(finding.body, Some(chipwise_finding::Body::Stock));
    assert!(finding.observed.is_none());
}

/// One row from x 0 to x 6 at z 0 through a bar of stock spanning `bar` in
/// x and rising to `top`, cut with 0.25 mm flutes under a `shank` mm shank.
/// Returns the strict link and the preview of the same row.
fn row_through_bar(
    bar: [f64; 2],
    top: f64,
    shank: f64,
) -> (
    Result<(Toolpath, LinkReport), PlanError>,
    Result<(Toolpath, Vec<PathCollision>), PlanError>,
) {
    let stock = fine_stock(bounds([bar[0], -3.0, -1.5], [bar[1], 3.0, top]));
    let tool = fluted(0.8, 0.25, shank);
    let row = Row::new([START, END], Unit3::Z);
    let strict = linked_pattern(
        &tool,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        entry_options(Vec::new()),
        None,
        &row,
    );
    let part = box_mesh(
        bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    let linker = StandardLinker::new(entry_options(Vec::new()), Some(&stock));
    let preview = on_coupon(
        &tool,
        &[],
        DQuat::IDENTITY,
        None,
        &row,
        &part,
        BUDGET,
        |job, env| {
            preview_linked_cuts(job, env, &linker, &PlanOptions::default())
                .map(|(linked, hits)| (linked.path, hits))
        },
    );
    (strict, preview)
}

/// A box of stock sampled finely enough to place a contact within 0.3 mm.
fn fine_stock(blank: Aabb3) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(blank),
        DexelSettings {
            spacing: Some(0.15),
            ..DexelSettings::default()
        },
    )
    .unwrap()
}

#[test]
fn a_local_stock_sweep_requires_separation_at_the_faced_shank_shoulder() {
    let stock = fine_stock(bounds([2.0, -3.0, -1.5], [4.0, 3.0, 0.6]));
    let facing = tool(CutterShape::Flat { diameter: 3.0 });
    let finisher = fluted(0.8, 0.25, 0.8);
    let mut options = entry_options(Vec::new());
    options.stock.linking = StockLinking::Incoming;
    options.stock.local_clearance = true;

    // The facing run leaves a strip along Y = 0, with untouched material
    // elsewhere so the enclosing box cannot clear the shank by height.
    // The shank starts at 0.25. The facing sweep only guarantees the
    // interior after the displacement reserved for posting.
    let post = CommitOptions::default()
        .budget
        .share(chipwise_geom::tolerance::ToleranceStage::Post);
    assert!(post > 0.);
    for surface in [0.25 - 2. * post, 0.25, 0.30] {
        let height = Vec3::Z * surface;
        let (face, _) = linked_pattern(
            &facing,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            entry_options(Vec::new()),
            None,
            &Row::new([START + height, END + height], Unit3::Z),
        )
        .unwrap();
        let mut tools = ToolTable::new();
        tools.insert(face.tool.clone(), facing.clone());
        let faced = stock
            .commit(&face, &tools, CommitOptions::default())
            .unwrap();
        let finish = linked(
            &finisher,
            Some(&faced),
            &[],
            DQuat::IDENTITY,
            options.clone(),
        );

        if surface == 0.25 {
            let pose = |tip| chipwise_contact::ToolPose {
                tip,
                axis: Unit3::Z,
            };
            let stroke =
                chipwise_contact::LinearMove::new(pose(START), pose(END), &finisher).unwrap();
            assert!(
                !chipwise_stockview::swept_stock_clear(&faced, &stroke, &finisher, true, 0.0),
                "closed boxes include the boundary of the faced strip"
            );
            let error = finish.expect_err("the shoulder has no proved positive separation");
            assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
            assert!(error.message.contains("Shank"), "{error:?}");
        } else if surface < 0.25 {
            let (path, report) = finish.expect("a separated shoulder misses the faced material");
            assert!(report.omitted.is_empty());
            let cuts: Vec<_> = fixed_moves(&path)
                .filter(|motion| motion.kind == MoveKind::Cut)
                .collect();
            assert_eq!(cuts.first().unwrap().curve.start(), START);
            assert_eq!(cuts.last().unwrap().curve.end(), END);
            replay(&path, &finisher, &faced);
        } else {
            assert_eq!(
                finish.unwrap_err().link_refusal,
                Some(LinkRefusal::CutStockClearance),
                "raising the surface puts stock in the shank sweep"
            );
        }
    }
}

#[test]
fn a_preview_keeps_a_cut_whose_shank_meets_stock_and_locates_where() {
    // The shank first reaches the bar when its rim does, half its diameter
    // before the bar's near face; the flutes cut the bar below it.
    for (bar, shank) in [([2.0, 4.0], 0.8), ([3.5, 5.0], 1.6)] {
        let contact = bar[0] - shank / 2.0;
        let (strict, preview) = row_through_bar(bar, 0.6, shank);
        let error = strict.unwrap_err();
        assert_eq!(
            error.link_refusal,
            Some(LinkRefusal::CutStockClearance),
            "{error}"
        );
        let (path, hits) = preview.unwrap();
        // The whole row is kept, entered and left as the linker certified.
        let cut: f64 = fixed_moves(&path)
            .filter(|movement| movement.kind == MoveKind::Cut)
            .map(|movement| movement.curve.length())
            .sum();
        assert!((cut - END.x).abs() < 1e-9, "{cut}");
        let [hit] = hits.as_slice() else {
            panic!("one finding on the one cut, got {hits:?}");
        };
        assert!(hit.text.contains("shank and holder"), "{}", hit.text);
        // The kept finding has the cause of the strict refusal, at the
        // station the preview found.
        let (refused, kept) = (error.finding(), hit.finding());
        assert_eq!(kept.code, refused.code);
        assert_eq!(kept.class, chipwise_finding::Class::Inconclusive);
        assert_eq!(kept.body, Some(chipwise_finding::Body::Stock));
        assert_eq!(kept.at.unwrap().xyz, hit.at.to_array());
        assert_eq!(kept.move_fraction.unwrap().get(), hit.fraction);
        let Span::ConstantAxis { moves, .. } = &path.spans[hit.span] else {
            panic!("the finding is on a fixed-axis span");
        };
        let movement = &moves[hit.item];
        assert_eq!(movement.kind, MoveKind::Cut);
        let curve = movement.curve;
        assert!(
            curve
                .point_at(curve.length() * hit.fraction)
                .distance(hit.at)
                < 1e-9
        );
        // Within the stock's sampling of where the rim reaches the bar.
        assert!(
            (hit.at.x - contact).abs() <= 0.3,
            "the finding at x {} for contact at x {contact}",
            hit.at.x
        );
    }
    // A bar the flutes cut whole is no collision: the link is certified and
    // a preview of it finds nothing to show.
    let (strict, preview) = row_through_bar([2.0, 4.0], 0.2, 0.8);
    strict.unwrap();
    assert_eq!(
        preview.unwrap_err().kind,
        PlanErrorKind::CollisionUnresolved
    );
}

/// A cut at z 0 from the origin, right-handed about +Z round (3, 0) through
/// (3, -3): half a turn to (6, 0), or a whole turn back to the origin.
struct Turn {
    whole: bool,
}

impl Pattern for Turn {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let to = if self.whole {
            Point2::ZERO
        } else {
            Point2::new(6.0, 0.0)
        };
        Ok(vec![Pass::Chart {
            info: PassInfo::cut(1, 0.0),
            path: ChartPath::new(vec![Seg2::Arc {
                center: Point2::new(3.0, 0.0),
                from: Point2::ZERO,
                to,
                ccw: true,
            }]),
            projection: Some(Projection::CheckOnly),
        }])
    }
}

#[test]
fn a_preview_locates_where_a_shank_first_meets_stock_on_a_turn() {
    // A slab below y `edge` under the bottom of the turn. The 0.8 mm shank
    // first reaches it where the tip, on the circle of radius 3 about
    // (3, 0), is its 0.4 mm radius above the edge. Between the ends of any
    // stretch of the turn before that the straight chord runs inside the
    // circle, and on a whole turn the two ends of the move coincide.
    for (whole, edge) in [(false, -2.6), (true, -2.0)] {
        let stock = fine_stock(bounds([0.5, -6.0, -1.5], [5.5, edge, 0.6]));
        let tool = fluted(0.8, 0.25, 0.8);
        let part = box_mesh(
            bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
            DQuat::IDENTITY,
        );
        let linker = StandardLinker::new(entry_options(Vec::new()), Some(&stock));
        let upright = Fixed(Unit3::Z);
        let (strict, preview) = on_coupon(
            &tool,
            &[],
            DQuat::IDENTITY,
            None,
            &Turn { whole },
            &part,
            BUDGET,
            |job, env| {
                let job = OpInput {
                    policy: &upright,
                    ..job.clone()
                };
                let strict = resolve(&job, env)
                    .and_then(|resolved| linker.link_with_report(&resolved.passes, &job, env));
                let preview = preview_linked_cuts(&job, env, &linker, &PlanOptions::default());
                (strict, preview)
            },
        );
        let error = strict.unwrap_err();
        assert_eq!(
            error.link_refusal,
            Some(LinkRefusal::CutStockClearance),
            "{error}"
        );
        let (linked, hits) = preview.unwrap();
        let path = linked.path;
        // The whole turn is kept.
        let cut: f64 = fixed_moves(&path)
            .filter(|movement| movement.kind == MoveKind::Cut)
            .map(|movement| movement.curve.length())
            .sum();
        let turn = if whole { 6.0 } else { 3.0 } * std::f64::consts::PI;
        assert!((cut - turn).abs() < 1e-6, "{cut} for {turn}");
        assert!(
            hits.iter().all(|hit| hit.text.contains("shank and holder")),
            "{hits:?}"
        );
        let hit = &hits[0];
        let Span::ConstantAxis { moves, .. } = &path.spans[hit.span] else {
            panic!("the finding is on a fixed-axis span");
        };
        let curve = moves[hit.item].curve;
        assert!(matches!(curve, Curve3::Arc { .. }), "{curve:?}");
        assert!(
            curve
                .point_at(curve.length() * hit.fraction)
                .distance(hit.at)
                < 1e-9
        );
        let y = edge + 0.4;
        let contact = Point3::new(3.0 - (9.0 - y * y).sqrt(), y, 0.0);
        assert!(
            hit.at.distance(contact) <= 0.35,
            "the finding at {} for contact at {contact}",
            hit.at
        );
    }
}

#[test]
fn a_preview_locates_where_a_leaning_shank_first_meets_stock() {
    // One row along x at z 0 whose tool leans towards +x by an angle that
    // grows evenly from 0 at x 0 to 30 degrees at x 6, through a bar from
    // x 3.5 standing 2 mm high. The shank's leading line reaches furthest
    // where it leaves the bar's top, so it first touches the bar where
    // that point is at x 3.5, well before an upright shank would.
    let (bar, top, lean, radius) = (3.5, 2.0, 30.0_f64.to_radians(), 0.4);
    let stock = fine_stock(bounds([bar, -3.0, -1.5], [4.5, 3.0, top]));
    let tool = fluted(0.8, 0.25, 0.8);
    let angle = |x: f64| lean * x / END.x;
    let row = Row((0..=12)
        .map(|i| {
            let x = f64::from(i) / 2.0;
            let (sin, cos) = angle(x).sin_cos();
            PoseSample {
                tip: Point3::new(x, 0.0, 0.0),
                axis: Unit3::new(Vec3::new(sin, 0.0, cos)).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                contact: None,
                tag: Default::default(),
            }
        })
        .collect());
    let part = box_mesh(
        bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]),
        DQuat::IDENTITY,
    );
    let linker = StandardLinker::new(entry_options(Vec::new()), Some(&stock));
    let (strict, preview) = on_coupon(
        &tool,
        &[],
        DQuat::IDENTITY,
        None,
        &row,
        &part,
        BUDGET,
        |job, env| {
            let strict = resolve(job, env)
                .and_then(|resolved| linker.link_with_report(&resolved.passes, job, env));
            let preview = preview_linked_cuts(job, env, &linker, &PlanOptions::default());
            (strict, preview)
        },
    );
    let error = strict.unwrap_err();
    assert_eq!(
        error.link_refusal,
        Some(LinkRefusal::CutStockClearance),
        "{error}"
    );
    let (linked, hits) = preview.unwrap();
    let path = linked.path;
    assert!(
        hits.iter().all(|hit| hit.text.contains("shank and holder")),
        "{hits:?}"
    );
    let hit = &hits[0];
    let Span::Simultaneous { samples, .. } = &path.spans[hit.span] else {
        panic!("the finding is on a simultaneous span");
    };
    // The move into sample `item`, at the fraction of the way along it.
    let [from, to] = [&samples[hit.item - 1], &samples[hit.item]];
    assert!(from.tip.lerp(to.tip, hit.fraction).distance(hit.at) < 1e-9);
    let reach = |x: f64| {
        let (sin, cos) = angle(x).sin_cos();
        x + sin * (top + radius * sin) / cos + radius * cos
    };
    let (mut low, mut high) = (0.0, bar);
    for _ in 0..60 {
        let middle = 0.5 * (low + high);
        if reach(middle) < bar {
            low = middle;
        } else {
            high = middle;
        }
    }
    assert!(
        bar - radius - low > 0.4,
        "the lean moves the contact to {low}"
    );
    assert!(
        (hit.at.x - low).abs() <= 0.3,
        "the finding at x {} for contact at x {low}",
        hit.at.x
    );
}

#[test]
fn a_piece_whose_holder_meets_stock_at_its_start_says_so() {
    // The cutter starts in the open, 0.5 mm from the blank's side, but its
    // shank is 3 mm across above flutes 0.25 mm long: it stands in the
    // blank, which rises 0.6 mm above the start.
    let stock = blank(0.9);
    let tool = fluted(0.8, 0.25, 3.0);
    let error = linked(
        &tool,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        entry_options(Vec::new()),
    )
    .unwrap_err();
    assert!(matches!(
        error.link_refusal,
        Some(chipwise_camcore::pipeline::LinkRefusal::Entry {
            block: Some(chipwise_camcore::pipeline::EntryBlock::Holder),
            ..
        })
    ));
    assert_eq!(error.finding().code.as_str(), "plan.entry_holder");
    assert_entry_failure(&error);
    assert!(
        error.message.starts_with(
            "No admissible entry, lead-in or link reaches this piece. Could not verify shank or holder clearance at the start of the pass. Check flute length for shank clearance and stickout for holder clearance."
        ),
        "{error}"
    );
}

#[test]
fn a_fully_rejected_band_bounds_preview_geometry_but_refuses_every_row() {
    let stock = blank(0.9);
    let tool = fluted(0.8, 0.25, 3.0);
    let mut options = entry_options(Vec::new());
    options.schedule.allow_partial_coverage = true;
    options.stock.linking = StockLinking::Incoming;
    let n = OmittedCut::MAX_TRACES + 2;
    let rows = Rows(
        (0..n)
            .map(|i| {
                let shift = Vec3::Y * (i as f64 / n as f64);
                Row::new([START + shift, END + shift], Unit3::Z)
            })
            .collect(),
    );
    let error = linked_pattern(
        &tool,
        Some(&stock),
        &[],
        DQuat::IDENTITY,
        options,
        None,
        &rows,
    )
    .unwrap_err();
    assert!(error.left_out.is_empty(), "a failure must remain a refusal");
    let band = error.omitted.unwrap();
    assert_eq!(band.scope, Omission::Band { left: n, of: n });
    assert_eq!(band.causes, [(band.finding.code.clone(), n)]);
    assert_eq!(band.traces.len(), OmittedCut::MAX_TRACES);
    for (i, trace) in band.traces.iter().enumerate() {
        assert_eq!(trace.code.as_str(), "plan.entry_holder");
        assert_eq!(trace.tips[0], rows.0[i].0[0].tip.to_array());
    }
}

#[test]
fn a_pass_with_its_own_way_down_is_reached_by_the_drop_too() {
    // The same start as above, on a pass that brings its own entry, as a
    // profile ring along the side of the stock does. The linker offers
    // such a pass no entry of its own and only has to reach its start,
    // which has no column a plunge is proved down.
    let stock = blank(0.9);
    let tool = tool(CutterShape::Flat { diameter: 2.0 });
    let plan = |drop_beside_stock_rim: f64| {
        linked_pattern(
            &tool,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            {
                let mut policy = entry_options(Vec::new());
                policy.transfers.drop_beside_stock_rim = drop_beside_stock_rim;
                policy
            },
            None,
            &Levels(vec![Row::new([START, END], Unit3::Z)]),
        )
    };
    assert_entry_failure(&plan(0.0).unwrap_err());

    let (path, report) = plan(0.2).unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::DropBesideStock)
    );
    let entry: Vec<_> = fixed_moves(&path)
        .take_while(|m| m.kind != MoveKind::Cut)
        .collect();
    let [.., fast, slow] = entry.as_slice() else {
        panic!("expected a fast drop and a plunge through the skin: {entry:?}");
    };
    assert_eq!((fast.kind, slow.kind), (MoveKind::Plunge, MoveKind::Plunge));
    assert_eq!(fast.curve.start().truncate(), START.truncate());
    assert_eq!(slow.curve.end(), START);
    replay(&path, &tool, &stock);
}

#[test]
fn a_crease_under_a_thin_skin_is_entered_by_a_fed_drop() {
    // An earlier finish left 0.1 mm over the start of a pencil crease and
    // its allowance on the wall beside it, 0.1 mm inside the ball's rim and
    // 0.6 mm high. No station at the start is open air, so a ball cannot
    // plunge in from air; it drops straight down and through the skin.
    let flat = tool(CutterShape::Flat { diameter: 4.0 });
    // A 4 mm cutter 0.1 mm above the start, in rows across the blank
    // whose first stops 0.9 mm short of it.
    let rows = [
        (1.1, -6.0),
        (1.1, 6.0),
        (4.9, 6.0),
        (4.9, -6.0),
        (7.0, -6.0),
        (7.0, 6.0),
    ];
    let skin = Toolpath {
        op: OpId("earlier finish".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: rows
                .windows(2)
                .map(|pair| Move {
                    curve: Curve3::Line {
                        from: Point3::new(pair[0].0, pair[0].1, 0.1),
                        to: Point3::new(pair[1].0, pair[1].1, 0.1),
                    },
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(120.0),
                    tag: Default::default(),
                })
                .collect(),
        }],
        tolerance: Default::default(),
    };
    let mut tools = ToolTable::new();
    tools.insert(skin.tool.clone(), flat);
    let stock = blank(-3.0)
        .commit(
            &skin,
            &tools,
            CommitOptions {
                budget: BUDGET,
                ..CommitOptions::default()
            },
        )
        .unwrap();
    let ball = tool(CutterShape::Ball { diameter: 2.0 });
    // As in a crease between walls of the part, no ramp or helix fits.
    let plan = |drop_beside_stock_rim: f64| {
        linked(&ball, Some(&stock), &[], DQuat::IDENTITY, {
            let mut policy = entry_options(Vec::new());
            policy.transfers.drop_beside_stock_rim = drop_beside_stock_rim;
            policy
        })
    };
    assert_entry_failure(&plan(0.0).unwrap_err());

    let (path, report) = plan(1.0).unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::DropBesideStock)
    );
    let entry: Vec<_> = fixed_moves(&path)
        .take_while(|m| m.kind != MoveKind::Cut)
        .collect();
    let [.., fast, slow] = entry.as_slice() else {
        panic!("expected a fast drop and a plunge through the skin: {entry:?}");
    };
    // The drop is fed fast, as a link where the stock proves it in air.
    assert!(
        matches!(fast.kind, MoveKind::Plunge | MoveKind::Link),
        "{fast:?}"
    );
    assert_eq!(slow.kind, MoveKind::Plunge);
    assert_eq!(slow.curve.end(), START);
    assert!(slow.curve.length() < 0.5, "{}", slow.curve.length());
    replay(&path, &ball, &stock);
}

fn shaped(shape: LeadShape) -> LinkOptions {
    LinkOptions {
        leads: chipwise_camcore::link::LeadOptions {
            inbound: vec![LeadStyle::Shape(shape)],
            outbound: vec![LeadStyle::Shape(shape)],
            side: LeadSide::Left,
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.1,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The lead moves that run into the start of the cut and out of its end.
fn leads_of(path: &Toolpath) -> (Vec<Curve3>, Vec<Curve3>) {
    let moves: Vec<_> = fixed_moves(path).collect();
    let cut = moves.iter().position(|m| m.kind == MoveKind::Cut).unwrap();
    let last = moves.iter().rposition(|m| m.kind == MoveKind::Cut).unwrap();
    let lead = |m: &&&Move| m.kind == MoveKind::Lead;
    let mut lead_in: Vec<_> = moves[..cut].iter().rev().take_while(lead).collect();
    lead_in.reverse();
    let curves = |moves: Vec<&&Move>| moves.into_iter().map(|m| m.curve).collect();
    (
        curves(lead_in),
        curves(moves[last + 1..].iter().take_while(lead).collect()),
    )
}

#[test]
fn composed_lead_is_a_vertical_arc_a_line_and_a_swept_arc_tangent_at_every_joint() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let sweep = 60.0_f64.to_radians();
    let shape = LeadShape {
        radius: 2.0,
        sweep,
        line_length: 1.5,
        perpendicular: false,
        vertical_radius: 1.0,
    };
    let (path, report) = linked(&milling, None, &[], DQuat::IDENTITY, shaped(shape)).unwrap();
    let full = LeadSelection::Style {
        index: 0,
        scale: 1.0,
    };
    assert_eq!(report.pieces[0].lead_in, full);
    assert_eq!(report.pieces[0].lead_out, full);

    let (lead_in, lead_out) = leads_of(&path);
    let [rise, line, arc] = lead_in.as_slice() else {
        panic!("Expected three lead-in moves: {lead_in:?}");
    };
    // The arc turns 60° about a centre 2 mm to the left of the start.
    let (sin, cos) = sweep.sin_cos();
    let arc_start = Point3::new(-2.0 * sin, 2.0 - 2.0 * cos, 0.0);
    let leaving = Vec3::new(-cos, sin, 0.0);
    let line_start = arc_start + leaving * 1.5;
    assert_eq!(arc.end(), START);
    assert!((arc.radius().unwrap() - 2.0).abs() < 1e-9);
    assert!(arc.start().distance(arc_start) < 1e-9);
    assert!(line.start().distance(line_start) < 1e-9);
    assert!(rise.start().distance(line_start + leaving + Vec3::Z) < 1e-9);
    // The tool comes straight down into the vertical arc and every joint is smooth.
    assert!((rise.tangent_at(0.0).get() + Vec3::Z).length() < 1e-9);
    for pair in lead_in.windows(2) {
        assert!(pair[0].end().distance(pair[1].start()) < 1e-9);
        let before = pair[0].tangent_at(pair[0].length()).get();
        assert!((before - pair[1].tangent_at(0.0).get()).length() < 1e-9);
    }
    assert!((arc.tangent_at(arc.length()).get() - Vec3::X).length() < 1e-9);

    // The lead-out mirrors the lead-in about the middle of the cut.
    let [arc, line, rise] = lead_out.as_slice() else {
        panic!("Expected three lead-out moves: {lead_out:?}");
    };
    let mirror = |p: Point3| Point3::new(END.x - p.x, p.y, p.z);
    assert_eq!(arc.start(), END);
    assert!(arc.end().distance(mirror(arc_start)) < 1e-9);
    assert!(line.end().distance(mirror(line_start)) < 1e-9);
    assert!((rise.tangent_at(rise.length()).get() - Vec3::Z).length() < 1e-9);
    assert!((rise.end().z - 1.0).abs() < 1e-9);
}

#[test]
fn composed_lead_shortens_every_part_together_beside_a_wall() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let shape = LeadShape {
        radius: 2.0,
        sweep: std::f64::consts::FRAC_PI_2,
        line_length: 1.0,
        perpendicular: false,
        vertical_radius: 0.0,
    };
    // The full lead ends inside this wall; the half-size lead stays clear of it.
    let wall = bounds([-5.0, 2.6, -0.5], [1.0, 4.0, 1.0]);
    let log = LeadLog::default();
    let options = {
        let mut policy = shaped(shape);
        policy.runtime.lead_log = Some(log.clone());
        policy
    };
    let (path, report) = linked(&milling, None, &[wall], DQuat::IDENTITY, options).unwrap();
    assert_eq!(
        report.pieces[0].lead_in,
        LeadSelection::Style {
            index: 0,
            scale: 0.5
        }
    );
    // The report says what stopped the full-size lead-in, and nothing about
    // the lead-out, which fits. The log hands the same record to a caller
    // that only sees the linked spans.
    assert_eq!(report.pieces[0].lead_in_blocked, Some(LeadBlock::Path));
    assert_eq!(report.pieces[0].lead_out_blocked, None);
    // What stopped it is the wall, which is workholding, and the record
    // says where the lead-in joins the cut (#178).
    assert_eq!(
        report.pieces[0].lead_in_obstacle,
        Some(LeadObstacle::Workholding)
    );
    assert_eq!(report.pieces[0].lead_in_at, Some(START));
    assert_eq!(
        (
            report.pieces[0].lead_out_obstacle,
            report.pieces[0].lead_out_at
        ),
        (None, None)
    );
    assert_eq!(log.pieces(), report.pieces);
    let (lead_in, _) = leads_of(&path);
    let [line, arc] = lead_in.as_slice() else {
        panic!("Expected a line and an arc: {lead_in:?}");
    };
    assert!((arc.radius().unwrap() - 1.0).abs() < 1e-9);
    assert!((line.length() - 0.5).abs() < 1e-9);
    assert!(line.start().distance(Point3::new(-1.0, 1.5, 0.0)) < 1e-9);
}

/// The same full-size lead, stopped by a block of the part and by a block
/// of stock where the wall stood: the record names each (#178).
#[test]
fn a_shortened_lead_names_the_part_or_the_stock_in_its_way() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let shape = LeadShape {
        radius: 2.0,
        sweep: std::f64::consts::FRAC_PI_2,
        line_length: 1.0,
        perpendicular: false,
        vertical_radius: 0.0,
    };
    let block = bounds([-5.0, 2.6, -0.5], [1.0, 4.0, 1.0]);
    let floor = bounds([-6.0, -6.0, -2.0], [8.0, 6.0, -0.65]);
    let row = Row::new([START, END], Unit3::Z);
    let stock_at = |bounds| {
        DexelStock::new(
            StockBlank::Box(bounds),
            DexelSettings {
                spacing: Some(0.15),
                ..DexelSettings::default()
            },
        )
        .unwrap()
    };
    // Stock well away from the cut, so the part alone is in the lead's way;
    // without a stock model, all of the part's box would count as stock.
    let away = stock_at(bounds([20.0, 20.0, -1.0], [21.0, 21.0, 0.0]));
    let (_, report) = linked_on_part(
        &milling,
        Some(&away),
        &[],
        DQuat::IDENTITY,
        shaped(shape),
        None,
        &row,
        boxes_mesh(
            &[floor, bounds([-5.0, 2.6, -2.0], [1.0, 4.0, 1.0])],
            DQuat::IDENTITY,
        ),
        BUDGET,
    )
    .unwrap();
    let piece = report.pieces[0];
    assert_eq!(piece.lead_in_blocked, Some(LeadBlock::Path), "{piece:?}");
    assert_eq!(
        piece.lead_in_obstacle,
        Some(LeadObstacle::Part),
        "{piece:?}"
    );
    assert_eq!(piece.lead_in_at, Some(START));

    let stock = stock_at(block);
    let (_, report) = linked(&milling, Some(&stock), &[], DQuat::IDENTITY, shaped(shape)).unwrap();
    let piece = report.pieces[0];
    assert_eq!(piece.lead_in_blocked, Some(LeadBlock::Path), "{piece:?}");
    assert_eq!(
        piece.lead_in_obstacle,
        Some(LeadObstacle::Stock),
        "{piece:?}"
    );
    assert_eq!(piece.lead_in_at, Some(START));
}

#[test]
fn composed_lead_without_an_arc_is_a_tangent_or_a_square_line() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let line = |perpendicular| {
        let shape = LeadShape {
            radius: 0.0,
            sweep: 0.0,
            line_length: 2.0,
            perpendicular,
            vertical_radius: 0.0,
        };
        let (path, _) = linked(&milling, None, &[], DQuat::IDENTITY, shaped(shape)).unwrap();
        let (lead_in, lead_out) = leads_of(&path);
        assert_eq!((lead_in.len(), lead_out.len()), (1, 1));
        (lead_in[0].start(), lead_out[0].end())
    };
    assert_eq!(
        line(false),
        (Point3::new(-2.0, 0.0, 0.0), Point3::new(8.0, 0.0, 0.0))
    );
    assert_eq!(
        line(true),
        (Point3::new(0.0, 2.0, 0.0), Point3::new(6.0, 2.0, 0.0))
    );
}

#[test]
fn composed_lead_needs_an_arc_or_a_line_and_a_sweep_up_to_a_half_circle() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let base = LeadShape {
        radius: 2.0,
        sweep: std::f64::consts::FRAC_PI_2,
        line_length: 0.0,
        perpendicular: false,
        vertical_radius: 0.0,
    };
    for shape in [
        LeadShape {
            radius: 0.0,
            vertical_radius: 1.0,
            ..base
        },
        LeadShape { sweep: 0.0, ..base },
        LeadShape { sweep: 3.5, ..base },
        LeadShape {
            line_length: -1.0,
            ..base
        },
    ] {
        let err = linked(&milling, None, &[], DQuat::IDENTITY, shaped(shape)).unwrap_err();
        assert_eq!(err.kind, PlanErrorKind::InvalidInput, "{shape:?}");
    }
    // A half circle is allowed and ends beside the start, heading back.
    let half = LeadShape {
        sweep: std::f64::consts::PI,
        ..base
    };
    let (path, _) = linked(&milling, None, &[], DQuat::IDENTITY, shaped(half)).unwrap();
    let (lead_in, _) = leads_of(&path);
    assert!(lead_in[0].start().distance(Point3::new(0.0, 4.0, 0.0)) < 1e-9);
    assert!((lead_in[0].length() - std::f64::consts::PI * 2.0).abs() < 1e-9);
}

#[path = "link/transitions.rs"]
mod transitions;
