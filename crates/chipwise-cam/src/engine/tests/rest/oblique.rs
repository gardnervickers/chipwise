//! Generate each path in its own planner frame before comparing posted stock.

use chipwise_camcheck::{
    Case, Fixture, L4Options, RunOptions, cases,
    gate::{Expected, Threshold},
    run_case_with_l4,
};
use chipwise_camcore::select::{Boundary, BoundaryGeometry, Selection, Target, ToolContainment};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, FaceId, Point3, Rigid, Unit3, glam::DQuat, plane2d::Contour2};
use chipwise_toolpath::{Feed, Move, MoveKind, Span};

use super::{CouponOptions, RestSource, plan_coupon_with, require_passing_report};

const FLOOR: FaceId = FaceId(1);
const FLOOR_WITNESS: &str = "oblique/sampled-floor";

#[test]
fn generated_oblique_rest_roughing_matches_upright_replay() {
    check_both_frames("coupon/rest-pocket/flat0.4", "rest_rough");
}

#[test]
fn generated_oblique_rest_finishing_matches_upright_replay() {
    check_both_frames("coupon/rest-channel/ball0.5", "rest");
}

fn check_both_frames(id: &str, kind: &str) {
    let roughing = kind == "rest_rough";
    let (base, selected) = compact_coupon(id, roughing);
    let rotation = DQuat::from_rotation_z(40.0_f64.to_radians())
        * DQuat::from_rotation_x(25.0_f64.to_radians());
    let rigid = Rigid::from_rotation_translation(rotation, Point3::ZERO).unwrap();
    let angled = base.transformed(&rigid).unwrap();
    let replay = |mut case: Case, rotation: DQuat, machine| {
        let axis = Unit3::new(rotation * Point3::Z).unwrap();
        let path = plan_coupon_with(
            &case,
            kind,
            RestSource::InProcess,
            &selected,
            CouponOptions {
                rotation,
                stock_margin: case.tolerance_mm,
                rough_floor_offset: 0.01,
            },
        );
        let mut checked_cut = false;
        for span in &path.spans {
            if let Span::ConstantAxis {
                axis: actual,
                moves,
            } = span
                && moves.iter().any(|motion| motion.kind == MoveKind::Cut)
            {
                assert!(actual.angle_to(&axis) < 1e-9);
                checked_cut = true;
            }
        }
        assert!(checked_cut, "{} generated no fixed-axis cuts", case.id);
        case.operations[1].path = path;
        let report = run_case_with_l4(
            &case,
            &RunOptions {
                spacing_mm: Some(0.08),
                run_mutations: false,
                ..Default::default()
            },
            L4Options::new(machine),
        )
        .unwrap();
        let metrics = require_passing_report(&case, report);
        assert_eq!(metrics.gouge_max_mm, 0.0, "{}", case.id);
        metrics.expectations[FLOOR_WITNESS].value
    };
    let tolerance = base.tolerance_mm;
    let upright = replay(base, DQuat::IDENTITY, "xyz");
    let tilted = replay(angled, rotation, "xyzbc-head-head");
    assert!(
        (upright - tilted).abs() <= tolerance,
        "{id}: upright floor {upright:.6} mm, oblique floor {tilted:.6} mm"
    );
}

fn compact_coupon(id: &str, roughing: bool) -> (Case, Selection) {
    let original = cases().into_iter().find(|case| case.id == id).unwrap();
    let (half_x, half_y, top) = if roughing {
        (1.55_f64, 1.8_f64, 0.42)
    } else {
        (2.2_f64, 1.55_f64, 0.20)
    };
    let radius = half_x.hypot(half_y) + 0.08;
    let part = Fixture::box_from_bounds(
        "compact slab",
        Point3::new(-half_x, -half_y, -1.0),
        Point3::new(half_x, half_y, 0.0),
    )
    .unwrap()
    .mesh;
    // The exact cylinder rotates with the part and predecessor. Each
    // planning run builds its own native dexel snapshot in that frame.
    let mut case = Case::from_mesh(
        format!("{id}/compact-oblique"),
        "Rest machining a compact slab beside a pre-cut runway",
        part,
        StockShape::Cylinder {
            start: [0.0, 0.0, -1.0],
            end: [0.0, 0.0, top],
            radius,
        },
    );
    case.tools = original.tools;
    case.operations = original.operations;
    case.operations[1].target_faces.clear();
    case.face_sets.insert("floor".into(), [FLOOR].into());
    let allowance = case.operations[1].allowance_mm;
    let outer = radius + case.tools[0].assembly().unwrap().profile().max_radius() + 0.30;
    case.operations[0].path.spans = vec![predecessor(half_x, outer, allowance)];

    let [x, low, high] = if roughing {
        [1.32, 1.59, 1.695]
    } else {
        [2.05, 1.25, 1.41]
    };
    let y = if roughing { 1.635 } else { 1.33 };
    case.expectations.push(Expected::surface(
        FLOOR_WITNESS,
        "floor",
        Point3::new(0.0, y, 0.0),
        Unit3::Z,
        allowance,
        Threshold::with_spacing(0.05, 0.6),
    ));
    let boundary = Contour2::from_bulges(
        &[
            [-x, low, 0.0],
            [x, low, 0.0],
            [x, high, 0.0],
            [-x, high, 0.0],
        ],
        true,
        1e-9,
    )
    .unwrap();
    let selected = Selection {
        target: if roughing {
            Target::WholePart
        } else {
            Target::Faces(vec![FLOOR])
        },
        containment: vec![Boundary {
            geometry: BoundaryGeometry::Chart(boundary),
            tool: ToolContainment::Center,
            offset: 0.0,
        }],
        ..Default::default()
    };
    (case, selected)
}

fn predecessor(half_x: f64, outer: f64, floor: f64) -> Span {
    let points = [
        (Point3::new(-outer, 0.0, 4.0), MoveKind::Rapid),
        (Point3::new(-outer, 0.0, floor), MoveKind::Rapid),
        (Point3::new(-half_x, 0.0, floor), MoveKind::Ramp),
        (Point3::new(half_x, 0.0, floor), MoveKind::Cut),
        (Point3::new(outer, 0.0, floor), MoveKind::Lead),
        (Point3::new(outer, 0.0, 4.0), MoveKind::Retract),
    ];
    Span::ConstantAxis {
        axis: Unit3::Z,
        moves: points
            .windows(2)
            .map(|pair| {
                let (from, _) = pair[0];
                let (to, kind) = pair[1];
                Move {
                    curve: Curve3::line(from, to).unwrap(),
                    kind,
                    feed: if matches!(kind, MoveKind::Rapid | MoveKind::Retract) {
                        Feed::Rapid
                    } else {
                        Feed::PerMinute(120.0)
                    },
                    tag: Default::default(),
                }
            })
            .collect(),
    }
}
