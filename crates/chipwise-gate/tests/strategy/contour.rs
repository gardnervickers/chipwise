use chipwise_camcheck::{
    Case,
    gate::{Expected, Threshold},
};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pattern::{Pass, Pattern, PatternCtx, TraceCurve},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Curve3, Point3, Unit3, Vec3,
    plane2d::{Contour2, Seg2},
};
use chipwise_toolpath::{Move, MoveKind, Span, Toolpath};
use chipwise_tools::ToolKind;

use super::{operation, plane, plate, verify};

const H2: &str = "blocked on H2: Pass::Chart accepts only a Polyline2 at one PassInfo::depth, ResolvedPass carries only samples, and StandardLinker emits Curve3::Line for fixed-axis cut spans";

struct ContourWithTab {
    contour: Contour2,
    tab: Tab,
}

struct Tab {
    segment: usize,
    start_fraction: f64,
    end_fraction: f64,
    lift_mm: f64,
}

impl ContourWithTab {
    fn capsule() -> Self {
        Self {
            contour: Contour2::from_bulges(
                &[
                    [-0.80, -0.70, 0.0],
                    [0.80, -0.70, 1.0],
                    [0.80, 0.14, 0.0],
                    [-0.80, 0.14, 1.0],
                ],
                true,
                1e-9,
            )
            .unwrap(),
            tab: Tab {
                segment: 0,
                start_fraction: 0.10,
                end_fraction: 0.90,
                lift_mm: 0.10,
            },
        }
    }
}

impl Pattern for ContourWithTab {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        // H2 adapter. Emit the authored Seg2 chain with a local depth lift over
        // this interval once a checked pass can carry both through linking.
        let segment = self.contour.segments()[self.tab.segment];
        let width = (self.tab.end_fraction - self.tab.start_fraction) * segment.length();
        Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            format!(
                "{H2} (tab width {width:.2} mm, lift {:.2} mm)",
                self.tab.lift_mm
            ),
        ))
    }
}

fn contour_case() -> (Case, PlaneChart, Fixed, ContourWithTab) {
    (
        plate("gate/tilted-contour", 0.30, ToolKind::BallEndmill, 2.6),
        plane(),
        Fixed(Unit3::new(Vec3::new(0.0, 0.20, 1.0)).unwrap()),
        ContourWithTab::capsule(),
    )
}

fn fixed_cuts(path: &Toolpath) -> impl Iterator<Item = (&Unit3, &Move)> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => Some((axis, moves)),
            _ => None,
        })
        .flat_map(|(axis, moves)| {
            moves
                .iter()
                .filter(|movement| movement.kind == MoveKind::Cut)
                .map(move |movement| (axis, movement))
        })
}

#[test]
fn tilted_polyline_contour_posts_and_simulates() {
    let (case, chart, axis, contour) = contour_case();
    let polyline = contour.contour.flatten(0.005).unwrap();
    let pattern = TraceCurve::new(polyline, 0.0);
    let op = operation("polyline-contour", &chart, &pattern, &axis, 0.0);
    let report = verify(&case, &op, "xyza-table").unwrap();
    let cuts: Vec<_> = fixed_cuts(report.canonical.as_ref().unwrap()).collect();
    assert!(cuts.len() > contour.contour.segments().len());
    assert!(cuts.iter().all(|(tool_axis, movement)| {
        tool_axis.angle_to(&axis.0) < 1e-9 && matches!(movement.curve, Curve3::Line { .. })
    }));
    assert_eq!(report.arcs.canonical, 0);
    assert_eq!(report.arcs.lowered, 0);
    assert_eq!(report.arcs.posted, 0);
}

#[test]
#[ignore = "blocked on H2: Pass::Chart requires Polyline2 at one PassInfo::depth, ResolvedPass carries pose samples, and StandardLinker emits only lines for fixed-axis cuts"]
fn tilted_arc_contour_preserves_arcs_and_tab() -> Result<(), String> {
    let (mut case, chart, axis, pattern) = contour_case();
    let tab_center = pattern.contour.segments()[pattern.tab.segment].point_at(
        pattern
            .tab
            .start_fraction
            .midpoint(pattern.tab.end_fraction),
    );
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    let contact_y = tab_center.y + cutter_radius * axis.0.get().y;
    case.expectations.push(Expected::surface(
        "retained-tab",
        "top",
        Point3::new(tab_center.x, contact_y, 0.0),
        Unit3::Z,
        pattern.tab.lift_mm,
        Threshold::with_spacing(0.02, 0.5),
    ));
    let op = operation("arc-contour-with-tab", &chart, &pattern, &axis, 0.0);
    let expected_arcs = pattern
        .contour
        .segments()
        .iter()
        .filter(|segment| matches!(segment, Seg2::Arc { .. }))
        .count();
    assert_eq!(expected_arcs, 2);
    let report = verify(&case, &op, "xyza-table")?;
    let cuts: Vec<_> = fixed_cuts(report.canonical.as_ref().unwrap()).collect();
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
    let mut endpoints = cuts
        .iter()
        .flat_map(|(_, movement)| [movement.curve.start().z, movement.curve.end().z]);
    let first = endpoints.next().expect("contour has cutting motion");
    let (low, high) = endpoints.fold((first, first), |(low, high), z| (low.min(z), high.max(z)));
    assert!((high - low - pattern.tab.lift_mm).abs() <= case.tolerance_mm);
    assert!(report.arcs.canonical >= expected_arcs);
    assert!(report.arcs.lowered >= expected_arcs);
    assert!(report.arcs.posted >= expected_arcs);
    Ok(())
}
