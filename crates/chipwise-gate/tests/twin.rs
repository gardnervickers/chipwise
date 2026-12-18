use std::{collections::BTreeMap, sync::LazyLock, time::Instant};

use chipwise_camcheck::{Fixture, ToolDefinition};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{ClearanceChoice, EntryStyle, LinkOptions, StockLinking},
    pattern::{ContourPath, LineDirection, ParallelLines, Pass, Pattern, PatternCtx, Tab},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection},
};
use chipwise_chain::{FixtureMesh, LowerInput, LowerTool, PlanInput, lower, plan_and_link};
use chipwise_geom::{
    Chart, Curve3, Part, Point2, Point3, PointIn, Region2, Rigid, Unit3, UnitIn, Vec3,
    glam::DQuat,
    plane2d::{Contour2, Seg2},
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, TcpMotion, profiles};
use chipwise_ops_prismatic::{
    contour::{Boundary, Contour, Lead, Side},
    facing::{self, CutDirection, Facing, FacingParams},
};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Clearance, Feed, MoveKind, OpId, Span, ToolId};
use chipwise_tools::{Geometry, Tool, ToolKind};

const POSITION_TOLERANCE_MM: f64 = 1e-6;
const AXIS_TOLERANCE_RAD: f64 = 1e-8;
const STOCK_TOP: f64 = 0.25;
const CUT_FEED: f64 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strategy {
    Facing,
    ToyContour,
    ToyClearing,
    Contour,
}

#[derive(Debug)]
struct Motion {
    kind: MoveKind,
    feed: Feed,
    primitive: TcpMotion,
    tips: [Point3; 2],
    axes: [Unit3; 2],
}

struct TwinPath {
    canonical: Vec<Motion>,
    lowered: Vec<Motion>,
}

impl Motion {
    fn matches(&self, other: &Self) -> bool {
        let primitive_matches = match (self.primitive, other.primitive) {
            (
                TcpMotion::Arc {
                    center: a_center,
                    normal: a_normal,
                    sweep: a_sweep,
                },
                TcpMotion::Arc {
                    center: b_center,
                    normal: b_normal,
                    sweep: b_sweep,
                },
            ) => {
                Point3::from_array(a_center).distance(Point3::from_array(b_center))
                    <= POSITION_TOLERANCE_MM
                    && Vec3::from_array(a_normal).distance(Vec3::from_array(b_normal))
                        <= AXIS_TOLERANCE_RAD
                    && (a_sweep - b_sweep).abs() <= AXIS_TOLERANCE_RAD
            }
            (a, b) => a == b,
        };
        self.kind == other.kind
            && self.feed == other.feed
            && primitive_matches
            && self
                .tips
                .iter()
                .zip(other.tips)
                .all(|(a, b)| a.distance(b) <= POSITION_TOLERANCE_MM)
            && self
                .axes
                .iter()
                .zip(other.axes)
                .all(|(a, b)| a.angle_to(&b) <= AXIS_TOLERANCE_RAD)
    }
}

static UPRIGHT_PART: LazyLock<Fixture> = LazyLock::new(|| {
    Fixture::box_from_bounds(
        "coupon",
        Point3::new(-1.05, -0.60, -0.60),
        Point3::new(1.05, 0.60, 0.0),
    )
    .unwrap()
});

static UPRIGHT_FIXTURE: LazyLock<Fixture> = LazyLock::new(|| {
    Fixture::box_from_bounds(
        "clamp",
        Point3::new(2.80, -0.29, -0.60),
        Point3::new(3.15, 0.13, 0.45),
    )
    .unwrap()
});

/// The round blank, the cutter and the facing rows of one twin coupon.
#[derive(Clone, Copy)]
struct Coupon {
    /// Where the blank's axis meets the part's top, in the upright frame.
    center: [f64; 2],
    radius: f64,
    top: f64,
    diameter: f64,
    angle: f64,
    stepover: f64,
    cut_direction: CutDirection,
    /// Direction of the clearing rows from the upright X axis.
    row_angle: f64,
}

const COUPON: Coupon = Coupon {
    center: [0.0, 0.0],
    radius: 1.5,
    top: STOCK_TOP,
    diameter: 0.60,
    angle: 0.23,
    stepover: 0.50,
    cut_direction: CutDirection::Climb,
    row_angle: 0.0,
};

struct ClearingRows(ParallelLines);

impl Pattern for ClearingRows {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = self.0.generate(ctx)?;
        for pass in &mut passes {
            let Pass::Chart { path, .. } = pass else {
                unreachable!("ParallelLines produces chart rows");
            };
            let [Seg2::Line { from, to }] = path.segments[..] else {
                unreachable!("one straight row in a rectangular region");
            };
            let mid = from.midpoint(to);
            // Keep the intermediate cut station visible to the linker so the
            // twin detects frame-dependent in-piece move compaction.
            path.segments = vec![Seg2::Line { from, to: mid }, Seg2::Line { from: mid, to }];
        }
        Ok(passes)
    }
}

fn path(strategy: Strategy, rotation: DQuat, coupon: Coupon) -> TwinPath {
    let [cx, cy] = coupon.center;
    let rotate = Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
    let unrotate = rotate.inverse();
    let chart = PlaneChart::new(
        Rigid::<Chart, Part>::from_rotation_translation(rotation, Vec3::ZERO).unwrap(),
    );
    let axis = Fixed(rotate.apply_unit(UnitIn::new(Unit3::Z)).into_inner());
    let part = UPRIGHT_PART.mesh.transformed(&rotate).unwrap();
    let clamp = UPRIGHT_FIXTURE.mesh.transformed(&rotate).unwrap();
    let fixtures = [FixtureMesh {
        name: &UPRIGHT_FIXTURE.name,
        mesh: &clamp,
        clearance_mm: 0.04,
        retract_over: false,
    }];
    // A cylinder retains its exact shape under both mounts.
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: rotate
                .apply_point(PointIn::new(Point3::new(cx, cy, -0.60)))
                .into_inner(),
            end: rotate
                .apply_point(PointIn::new(Point3::new(cx, cy, coupon.top)))
                .into_inner(),
            radius: coupon.radius,
        },
        0.01,
    )
    .unwrap();
    let [x, y, z] = (axis.0.get() * 8.0).to_array();
    let setup = Setup {
        work_from_part: unrotate.to_matrix().transpose().to_cols_array(),
        start_joints: Some([x, y, z, 0.0, 0.0, 0.0]),
        ..Setup::default()
    };
    let machine = profiles::named("xyz").unwrap();
    let kin = machine.kinematics(&setup).unwrap();
    let tool = ToolDefinition {
        definition: Tool {
            id: "cutter".into(),
            kind: if strategy == Strategy::ToyContour {
                ToolKind::BallEndmill
            } else {
                ToolKind::FlatEndmill
            },
            geometry: Geometry {
                diameter: Some(coupon.diameter),
                flute_length: Some(2.0),
                shank_diameter: Some(coupon.diameter),
                ..Geometry::default()
            },
            stickout: Some(3.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    };
    let assembly = tool.assembly().unwrap();

    let region = Region2::rectangle(Point2::new(-2.20, -0.45), Point2::new(2.20, 0.45)).unwrap();
    let facing = Facing {
        params: FacingParams {
            floor: 0.0,
            stepdown: 0.30,
            stepover: coupon.stepover,
            angle: coupon.angle,
            direction: LineDirection::OneWay,
            cut_direction: coupon.cut_direction,
            overhang: 0.05,
            lead_off: 0.0,
            finish_depth: None,
            finish_feed_mm_min: None,
        },
        feed_mm_min: CUT_FEED,
        part: &part,
        blank: None,
        keep_outs: &[],
        assembly: None,
        stand_off: &[],
    };
    // Use straight sides so both mounts can emit the same TCP primitives.
    let toy_contour = ContourPath {
        contour: Contour2::from_bulges(
            &[
                [-1.95, -0.35, 0.0],
                [1.85, -0.35, 0.0],
                [1.85, 0.35, 0.0],
                [-1.95, 0.35, 0.0],
            ],
            true,
            1e-9,
        )
        .unwrap(),
        depth: 0.17,
        tabs: vec![Tab {
            at: 1.6,
            length: 0.72,
            height: 0.13,
            ramp: 0.10,
        }],
    };
    let rows = ClearingRows(ParallelLines {
        angle: coupon.row_angle,
        stepover: 0.44,
        direction: LineDirection::OneWay,
        extend: 0.20,
    });
    let contour = Contour {
        boundaries: vec![Boundary {
            contour: toy_contour.contour.clone(),
            side: Side::On,
        }],
        top: STOCK_TOP,
        floor: 0.16,
        stepdown: 0.1,
        radial_stock: 0.0,
        direction: Default::default(),
        finishing: None,
        spring_pass: false,
        tabs: None,
        ordering: Default::default(),
        compensation: Default::default(),
        overlap: 0.0,
    };
    let standard_links = || LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![EntryStyle::FromOutsideStock { max_distance: 5.0 }],
            ..Default::default()
        },
        ..Default::default()
    };
    let (pattern, mut links): (&dyn Pattern, _) = match strategy {
        Strategy::Facing => (&facing, facing::link_options(facing.params.direction)),
        Strategy::ToyContour => (&toy_contour, standard_links()),
        Strategy::ToyClearing => (&rows, standard_links()),
        Strategy::Contour => (&contour, contour.link_options(Lead::None, Lead::None)),
    };
    links.stock.linking = StockLinking::Incoming;
    // The same programmed clearance surface isolates changes in entry and
    // linking from changes to the part-frame AABB of the rotated blank.
    links.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
        point: axis.0.get() * 3.0,
        normal: axis.0,
    });
    if strategy == Strategy::ToyClearing {
        links.transfers.rapid_air_links = true;
        links.stock.margin = 0.05;
    }
    let operation = OpInput {
        op: OpId(format!("{strategy:?}")),
        tool: ToolId(tool.id().into()),
        chart: &chart,
        region: (strategy == Strategy::ToyClearing).then_some(&region),
        pattern,
        policy: &axis,
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.14,
        feeds: MoveFeeds {
            cut: CUT_FEED,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 240.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let tolerance = ToleranceBudget::finishing();
    let frame = if rotation == DQuat::IDENTITY {
        "upright"
    } else {
        "tilted"
    };
    let start = Instant::now();
    let plan = plan_and_link(
        &operation,
        PlanInput {
            part: &part,
            fixtures: &fixtures,
            assembly: &assembly,
            machine: &machine,
            setup: &setup,
            tolerance,
            stock: &stock,
            link_options: links,
            cancellation: Default::default(),
        },
        None,
    )
    .unwrap_or_else(|error| panic!("{strategy:?} {frame} plan failed: {error:?}"));
    let lowered = lower(LowerInput {
        paths: std::slice::from_ref(plan.path().as_ref()),
        machine: &machine,
        setup: &setup,
        tolerance,
        scene: plan.scene(),
        stock: &stock,
        tools: &BTreeMap::from([(
            operation.tool.0.clone(),
            LowerTool {
                assembly: &assembly,
                axis_lever_mm: None,
            },
        )]),
    })
    .unwrap_or_else(|error| panic!("{strategy:?} {frame} lower failed: {error:?}"));

    let back_point = |point| {
        unrotate
            .apply_point(PointIn::new(Point3::from_array(point)))
            .into_inner()
    };
    let back_axis = |axis| {
        unrotate
            .apply_unit(UnitIn::new(Unit3::new(Vec3::from_array(axis)).unwrap()))
            .into_inner()
    };
    let canonical =
        plan.path()
            .spans
            .iter()
            .flat_map(|span| {
                let Span::ConstantAxis { axis, moves } = span else {
                    panic!("{strategy:?} {frame} fixed-axis coupon emitted {span:?}");
                };
                let axis = unrotate.apply_unit(UnitIn::new(*axis)).into_inner();
                moves.iter().map(move |movement| {
                    let curve = movement.curve.transformed(&unrotate);
                    let primitive = match curve {
                        Curve3::Arc { center, normal, .. }
                        | Curve3::Helix { center, normal, .. } => TcpMotion::Arc {
                            center: center.to_array(),
                            normal: normal.get().to_array(),
                            sweep: curve.sweep().unwrap(),
                        },
                        Curve3::Line { .. } if movement.feed == Feed::Rapid => TcpMotion::Rapid,
                        Curve3::Line { .. } => TcpMotion::Linear,
                    };
                    Motion {
                        kind: movement.kind,
                        feed: movement.feed,
                        primitive,
                        tips: [curve.start(), curve.end()],
                        axes: [axis; 2],
                    }
                })
            })
            .collect();
    let moves: Vec<_> = lowered
        .lowered
        .moves()
        .map(|movement| Motion {
            kind: movement.semantic,
            feed: movement.feed,
            primitive: match movement.motion {
                TcpMotion::Arc {
                    center,
                    normal,
                    sweep,
                } => TcpMotion::Arc {
                    center: back_point(center).to_array(),
                    normal: back_axis(normal).get().to_array(),
                    sweep,
                },
                motion => motion,
            },
            // TCP commands store part-frame tips plus physical rotary coordinates.
            tips: [movement.from, movement.to].map(|[x, y, z, ..]| back_point([x, y, z])),
            axes: [movement.from, movement.to].map(|joints| back_axis(kin.forward(joints).axis)),
        })
        .collect();
    for kind in [MoveKind::Cut, MoveKind::Rapid, MoveKind::Retract] {
        assert!(
            moves.iter().any(|motion| motion.kind == kind),
            "{strategy:?} {frame} never emitted {kind:?}"
        );
    }
    assert!(
        moves
            .iter()
            .take_while(|motion| motion.kind != MoveKind::Cut)
            .any(|motion| matches!(
                motion.kind,
                MoveKind::Lead | MoveKind::Plunge | MoveKind::Ramp | MoveKind::Link
            )),
        "{strategy:?} {frame} never emitted a fed entry before cutting"
    );
    eprintln!(
        "{strategy:?} {frame} planned and lowered {} moves in {:.3}s",
        moves.len(),
        start.elapsed().as_secs_f64(),
    );
    TwinPath {
        canonical,
        lowered: moves,
    }
}

fn first_divergence(a: &[Motion], b: &[Motion]) -> Option<String> {
    a.iter()
        .zip(b)
        .position(|(a, b)| !a.matches(b))
        .or_else(|| (a.len() != b.len()).then_some(a.len().min(b.len())))
        .map(|index| {
            let mismatched = a.iter().zip(b).filter(|(a, b)| !a.matches(b)).count();
            let max_tip_mm = a
                .iter()
                .zip(b)
                .flat_map(|(a, b)| a.tips.iter().zip(b.tips).map(|(a, b)| a.distance(b)))
                .fold(0.0, f64::max);
            format!(
                "move {index} (counts {} and {}, {mismatched} paired moves differ, max paired tip \
                 deviation {max_tip_mm:.3e} mm): upright {:?}, rotated back {:?}",
                a.len(),
                b.len(),
                a.get(index),
                b.get(index),
            )
        })
}

/// The first move where the upright and the turned plans differ, canonical
/// or lowered, compared in the upright frame.
fn twin_divergence(strategy: Strategy, tilt: DQuat, coupon: Coupon) -> Option<String> {
    let a = path(strategy, DQuat::IDENTITY, coupon);
    let b = path(strategy, tilt, coupon);
    compare_paths(&a, &b)
}

fn compare_paths(a: &TwinPath, b: &TwinPath) -> Option<String> {
    first_divergence(&a.canonical, &b.canonical)
        .map(|first| format!("canonical {first}"))
        .or_else(|| {
            first_divergence(&a.lowered, &b.lowered).map(|first| format!("lowered {first}"))
        })
}

/// Joins where one cut continues straight on as another.
fn split_cuts(moves: &[Motion]) -> usize {
    moves
        .windows(2)
        .filter(|pair| {
            let [a, b] = pair else { unreachable!() };
            let (first, second) = (a.tips[1] - a.tips[0], b.tips[1] - b.tips[0]);
            a.kind == MoveKind::Cut
                && b.kind == MoveKind::Cut
                && a.tips[1].distance(b.tips[0]) <= POSITION_TOLERANCE_MM
                && first.dot(second) > 0.0
                && first.cross(second).length() <= 1e-9 * first.length() * second.length()
        })
        .count()
}

#[test]
fn end_to_end_rotated_twins() {
    let tilt =
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians());
    let divergences: Vec<_> = [
        Strategy::Facing,
        Strategy::ToyContour,
        Strategy::ToyClearing,
        Strategy::Contour,
    ]
    .into_iter()
    .filter_map(|strategy| {
        twin_divergence(strategy, tilt, COUPON).map(|first| format!("{strategy:?}: {first}"))
    })
    .collect();
    assert!(divergences.is_empty(), "{}", divergences.join("\n"));
}

/// Facing a smaller off-centre blank with two levels, a narrower cutter
/// and conventional rows at another angle, turned about an oblique axis
/// past a right angle, plans and lowers the same moves as upright.
#[test]
fn facing_twins_on_an_off_centre_blank_under_an_oblique_turn() {
    let tilt = DQuat::from_axis_angle(Vec3::new(-0.4, 0.7, 0.3).normalize(), 2.0);
    let coupon = Coupon {
        center: [0.05, -0.03],
        radius: 1.3,
        top: 0.40,
        diameter: 0.45,
        angle: -0.9,
        stepover: 0.35,
        cut_direction: CutDirection::Conventional,
        row_angle: 0.0,
    };
    if let Some(first) = twin_divergence(Strategy::Facing, tilt, coupon) {
        panic!("Facing: {first}");
    }
}

/// Clearing rows split at their midpoints post as one cut each along
/// whichever work axis they follow, upright or turned, and keep their
/// midpoints in both mounts when they run obliquely to the work axes.
/// Here also on another blank and cutter, turned about an oblique axis
/// past a right angle. Compare the whole route, including outside-stock
/// entry choice and where the feed changes on the way into the cut.
#[test]
fn clearing_rows_compact_along_work_axes_in_any_mount() {
    let tilt =
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians());
    let oblique = DQuat::from_axis_angle(Vec3::new(0.6, -0.2, 0.75).normalize(), 2.4);
    let other = Coupon {
        center: [0.1, 0.05],
        radius: 1.3,
        top: 0.40,
        diameter: 0.45,
        ..COUPON
    };
    for (tilt, coupon, row_angle, compact) in [
        (tilt, COUPON, 0.0, true),
        (tilt, COUPON, std::f64::consts::FRAC_PI_2, true),
        (tilt, COUPON, 0.3, false),
        (oblique, other, std::f64::consts::FRAC_PI_2, true),
        (oblique, other, 0.3, false),
    ] {
        let coupon = Coupon {
            row_angle,
            ..coupon
        };
        let upright = path(Strategy::ToyClearing, DQuat::IDENTITY, coupon);
        let turned = path(Strategy::ToyClearing, tilt, coupon);
        if let Some(first) = compare_paths(&upright, &turned) {
            panic!("rows at {row_angle} under {tilt:?}: {first}");
        }
        for (rotation, path) in [(DQuat::IDENTITY, upright), (tilt, turned)] {
            let split = [&path.canonical, &path.lowered].map(|moves| split_cuts(moves));
            assert!(
                split[0] == split[1] && (split[0] == 0) == compact,
                "rows at {row_angle} under {rotation:?}: split cuts {split:?}"
            );
        }
    }
}
