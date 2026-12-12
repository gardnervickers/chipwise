use chipwise_camcheck::{
    Case, ToolDefinition,
    gate::{Expected, Threshold},
};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions},
    pattern::{LineDirection, ParallelLines},
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
    select::{
        Avoid, AvoidGeometry, Boundary, BoundaryGeometry, Selection, Target, ToolContainment,
    },
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{
    FaceId, FaceInfo, Part, Point3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat,
    plane2d::Contour2,
};
use chipwise_kinematics::Setup;
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId};
use chipwise_tools::{Geometry, Tool, ToolKind};

const TARGET: FaceId = FaceId(1);
const AVOID: FaceId = FaceId(3);
const HALF_WIDTH: f64 = 1.6;
const STOCK_TOP: f64 = 0.36;
const AVOID_START: f64 = 0.30;
const PITCH: f64 = 0.10;

fn coupon() -> Case {
    // A single closed block with the top divided into a target, a buffer,
    // and an avoid face. The buffer is outside the finish coverage gate.
    let vertices = [-2.0, 0.0, AVOID_START, 2.0]
        .into_iter()
        .flat_map(|x| {
            [
                Point3::new(x, -HALF_WIDTH, -1.0),
                Point3::new(x, HALF_WIDTH, -1.0),
                Point3::new(x, HALF_WIDTH, 0.0),
                Point3::new(x, -HALF_WIDTH, 0.0),
            ]
        })
        .collect();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [12, 13, 14], [12, 14, 15]];
    let mut face_of = vec![FaceId(0); triangles.len()];
    for section in 0..3 {
        for side in 0..4 {
            let a = 4 * section + side;
            let b = 4 * section + (side + 1) % 4;
            triangles.extend([[a, b, b + 4], [a, b + 4, a + 4]]);
            face_of.extend([FaceId(if side == 2 { section + 1 } else { 0 }); 2]);
        }
    }
    let faces = (0..4)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: if id == 0 {
                SurfaceHint::Freeform
            } else {
                SurfaceHint::Plane {
                    normal: Unit3::Z,
                    offset_mm: 0.0,
                }
            },
        })
        .collect();
    let mesh = TriMesh::new(vertices, triangles, face_of, faces, Default::default()).unwrap();
    let mut case = Case::from_mesh(
        "gate/tilted-selection",
        "Tilted face selection beside protected stock",
        mesh,
        StockShape::Box {
            min: [-2.0, -HALF_WIDTH, -1.0],
            max: [2.0, HALF_WIDTH, STOCK_TOP],
        },
    );
    case.face_sets.insert("finish".into(), [TARGET].into());
    case.face_sets.insert("preserve".into(), [AVOID].into());
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: "selection-ball".into(),
            name: "1 mm ball end mill".into(),
            kind: ToolKind::BallEndmill,
            geometry: Geometry {
                diameter: Some(1.0),
                shank_diameter: Some(1.0),
                flute_length: Some(3.0),
                ..Geometry::default()
            },
            stickout: Some(4.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    });
    case.expectations.push(Expected::surface(
        "protected-stock",
        "preserve",
        Point3::new(AVOID_START + 0.05, 0.0, 0.0),
        Unit3::Z,
        STOCK_TOP,
        Threshold::with_spacing(0.01, 0.75),
    ));
    case
}

#[test]
fn tilted_face_selection_preserves_avoided_stock_through_post_and_replay() {
    let case = coupon();
    let tilt = DQuat::from_rotation_x(30.0_f64.to_radians());
    let chart = PlaneChart::new(Rigid::from_rotation_translation(tilt, Vec3::ZERO).unwrap());
    let axis = Unit3::new(tilt * Vec3::Z).unwrap();
    let policy = Fixed(axis);
    let rows = ParallelLines {
        angle: 0.0,
        stepover: 0.32,
        direction: LineDirection::OneWay,
        extend: 0.0,
    };
    let operation = OpInput {
        op: OpId("tilted-selection".into()),
        tool: ToolId(case.tools[0].id().into()),
        chart: &chart,
        region: None,
        pattern: &rows,
        policy: &policy,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.02,
        depth: -1.0,
        feeds: MoveFeeds {
            cut: 180.0,
            lead: 100.0,
            plunge: 80.0,
            ramp: 100.0,
            link: 120.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 3.0,
        parameters: Default::default(),
    };
    let mount = Rigid::<Part, Part>::from_rotation_translation(tilt.inverse(), Vec3::ZERO).unwrap();
    let target_faces = ["finish".into()];
    let selection = Selection {
        target: Target::Faces(vec![TARGET]),
        // Allow for the shift from a tilted ball's center to its witness on
        // the horizontal part while keeping tool centers on the finish side.
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(
                Contour2::from_bulges(
                    &[
                        [-1.995, -1.7, 0.0],
                        [-0.005, -1.7, 0.0],
                        [-0.005, 1.7, 0.0],
                        [-1.995, 1.7, 0.0],
                    ],
                    true,
                    1e-9,
                )
                .unwrap(),
            ),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        avoid: vec![Avoid {
            name: "preserve".into(),
            geometry: AvoidGeometry::Faces(vec![AVOID]),
            clearance: 0.05,
        }],
        ..Selection::default()
    };
    let slice = |selection: &Selection| {
        let selected = operation.with_selection(selection);
        let operation = selected.as_input();
        GateRun::run_twice(&Slice {
            preparation: &[],
            case: &case,
            operation: &operation,
            machine: "xyz",
            dialect: "iso-tcp",
            setup: Setup {
                work_from_part: mount.to_matrix().transpose().to_cols_array(),
                ..Setup::default()
            },
            target_faces: &target_faces,
            spacing_mm: PITCH,
            link_options: LinkOptions {
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![EntryStyle::FromOutsideStock { max_distance: 8.0 }],
                    ..Default::default()
                },
                ..Default::default()
            },
            assembly: None,
        })
    };

    let report = slice(&selection);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    assert_eq!(report.stages.last(), Some(&Stage::Determinism));
    assert_eq!(
        report
            .gates
            .iter()
            .find(|gate| gate.name == "gouge")
            .unwrap()
            .value,
        Some(0.0),
    );
    let path = report.canonical.unwrap();
    let mut checked_cuts = 0;
    for span in &path.spans {
        if let Span::ConstantAxis {
            axis: cut_axis,
            moves,
        } = span
        {
            for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                checked_cuts += 1;
                assert!(axis.angle_to(cut_axis) < 1e-9);
                assert!(motion.curve.end().x < 0.0);
                assert_eq!(motion.tag.source, [TARGET.0]);
            }
        }
    }
    assert!(checked_cuts > 0);

    // This witness is sensitive to the avoid offset even when face selection
    // still keeps cutter centers on the finish side of the coupon.
    let unprotected = Selection {
        avoid: Vec::new(),
        ..selection
    };
    let report = slice(&unprotected);
    assert_eq!(
        report.failure.as_ref().map(|failure| failure.stage),
        Some(Stage::Verify)
    );
    assert!(
        report
            .gates
            .iter()
            .any(|gate| gate.name.ends_with("protected-stock") && !gate.pass)
    );
}
