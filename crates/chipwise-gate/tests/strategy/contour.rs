use chipwise_camcheck::{
    Case,
    gate::{Expected, Threshold},
};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pattern::{ContourPath, Tab, TraceCurve},
    pipeline::Projection,
};
use chipwise_geom::{
    Curve3, Point3, Unit3, Vec3,
    plane2d::{Contour2, Seg2},
};
use chipwise_toolpath::{Move, MoveKind, Span, Toolpath};
use chipwise_tools::ToolKind;

use super::{operation, plane, plate, verify};

fn contour_case() -> (Case, PlaneChart, Fixed, ContourPath) {
    let case = plate("gate/tilted-contour", 0.30, ToolKind::BallEndmill, 2.6);
    let axis = Fixed(Unit3::new(Vec3::new(0.0, 0.20, 1.0)).unwrap());
    let contour = Contour2::from_bulges(
        &[
            [-0.80, -0.70, 0.0],
            [0.80, -0.70, 1.0],
            [0.80, 0.14, 0.0],
            [-0.80, 0.14, 1.0],
        ],
        true,
        1e-9,
    )
    .unwrap();
    let edge_length = contour.segments()[0].length();
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    // At this tip depth the lowest point of the tilted ball touches the plate.
    let depth = cutter_radius * (1.0 - axis.0.get().z);
    let pattern = ContourPath {
        contour,
        depth,
        tabs: vec![Tab {
            at: edge_length / 2.0,
            length: edge_length * 0.80,
            height: 0.10,
            ramp: edge_length * 0.05,
        }],
    };
    (case, plane(), axis, pattern)
}

fn fixed_moves(path: &Toolpath, kind: MoveKind) -> impl Iterator<Item = (&Unit3, &Move)> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => Some((axis, moves)),
            _ => None,
        })
        .flat_map(move |(axis, moves)| {
            moves
                .iter()
                .filter(move |movement| movement.kind == kind)
                .map(move |movement| (axis, movement))
        })
}

#[test]
fn tilted_polyline_contour_posts_and_simulates() {
    let (case, chart, axis, contour) = contour_case();
    let polyline = contour.contour.flatten(0.005).unwrap();
    let pattern = TraceCurve::new(polyline, 0.0);
    let op = operation("polyline-contour", &chart, &pattern, &axis, 0.0);
    let report = verify(&case, &op, "xyza-table-tcp").unwrap();
    let cuts: Vec<_> = fixed_moves(report.canonical.as_ref().unwrap(), MoveKind::Cut).collect();
    assert!(cuts.len() > contour.contour.segments().len());
    assert!(cuts.iter().all(|(tool_axis, movement)| {
        tool_axis.angle_to(&axis.0) < 1e-9 && matches!(movement.curve, Curve3::Line { .. })
    }));
    assert_eq!(report.arcs.canonical, 0);
    assert_eq!(report.arcs.lowered, 0);
    assert_eq!(report.arcs.posted, 0);
}

#[test]
fn tilted_arc_contour_preserves_arcs_and_tab() -> Result<(), String> {
    let (mut case, chart, axis, pattern) = contour_case();
    let tab = pattern.tabs[0];
    let tab_center = pattern.contour.point_at(tab.at);
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    let contact_y = tab_center.y + cutter_radius * axis.0.get().y;
    case.expectations.push(Expected::surface(
        "retained-tab",
        "top",
        Point3::new(tab_center.x, contact_y, 0.0),
        Unit3::Z,
        tab.height,
        Threshold::with_spacing(0.02, 0.5),
    ));
    let mut op = operation("arc-contour-with-tab", &chart, &pattern, &axis, 0.0);
    op.projection = Projection::CheckOnly;
    let expected_arcs = pattern
        .contour
        .segments()
        .iter()
        .filter(|segment| matches!(segment, Seg2::Arc { .. }))
        .count();
    assert_eq!(expected_arcs, 2);
    let report = verify(&case, &op, "xyza-table-tcp")?;
    let path = report.canonical.as_ref().unwrap();
    let cuts: Vec<_> = fixed_moves(path, MoveKind::Cut).collect();
    assert!(
        cuts.iter()
            .all(|(tool_axis, _)| tool_axis.angle_to(&axis.0) < 1e-9)
    );
    assert!(
        cuts.iter()
            .filter(|(_, movement)| matches!(movement.curve, Curve3::Arc { .. }))
            .count()
            >= expected_arcs
    );
    let tip_at = |distance, depth| pattern.contour.point_at(distance).extend(depth);
    let [left, right] = [tab.at - tab.length / 2.0, tab.at + tab.length / 2.0];
    let [low, high] = [pattern.depth, pattern.depth + tab.height];
    for (kind, from, to) in [
        (
            MoveKind::Ramp,
            tip_at(left - tab.ramp, low),
            tip_at(left, high),
        ),
        (MoveKind::Cut, tip_at(left, high), tip_at(right, high)),
        (
            MoveKind::Ramp,
            tip_at(right, high),
            tip_at(right + tab.ramp, low),
        ),
    ] {
        assert!(
            fixed_moves(path, kind).any(|(tool_axis, movement)| {
                tool_axis.angle_to(&axis.0) < 1e-9
                    && matches!(movement.curve, Curve3::Line { .. })
                    && movement.curve.start().distance(from) < 1e-9
                    && movement.curve.end().distance(to) < 1e-9
            }),
            "missing {kind:?} from {from} to {to}"
        );
    }
    assert!(report.arcs.canonical >= expected_arcs);
    assert!(report.arcs.lowered >= expected_arcs);
    assert!(report.arcs.posted >= expected_arcs);
    Ok(())
}
