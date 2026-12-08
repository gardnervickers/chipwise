use std::f64::consts::TAU;

use chipwise_camcore::{
    axis::ChartNormal,
    chart::{ChartGeometry, CylinderChart},
    pattern::TraceCurve,
};
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{Point2, Point3, Polyline2, Unit3, Vec3};
use chipwise_toolpath::{MoveKind, Span};

use super::{coupon_case, cut_spans, operation, stock_entry};

const RADIUS: f64 = 4.0;
const LEAD: f64 = 10.0;
const GROOVE_DEPTH: f64 = 1.2;
const SEAM: f64 = 0.2;
const START: f64 = -2.4;
const END: f64 = 17.4;

#[test]
fn cylinder_trace_crosses_the_seam() {
    let case = coupon_case("coupon/helical-groove/ball4");
    let chart = CylinderChart::with_seam(
        Point3::ZERO,
        Unit3::X,
        RADIUS,
        Unit3::new(Vec3::new(0.0, SEAM.cos(), SEAM.sin())).unwrap(),
    )
    .unwrap();
    let period = chart.period().unwrap().y;
    // Extend the trace by more than the ball radius past the ends of the
    // coupon to finish both groove openings before retracting into air.
    let points: Vec<_> = (0..=22)
        .map(|i| {
            let x = START + (END - START) * f64::from(i) / 22.0;
            Point2::new(x, ((TAU * x / LEAD - SEAM) * RADIUS).rem_euclid(period))
        })
        .collect();
    assert!(points[3].y > period * 0.9 && points[4].y < period * 0.1);
    // A 0.03 mm radial finish allowance keeps the guide floor continuous
    // between open air and the groove, within the coupon's 0.05 mm tolerance.
    let trace = TraceCurve::shortest_wrap(Polyline2::new(points).unwrap(), -GROOVE_DEPTH + 0.03);
    let mut op = operation(&case, "seam-trace", &chart, &trace, &ChartNormal);
    op.allowance = 0.0;
    let report = GateRun::verify_twice(&Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        machine: "xyza-table",
        dialect: "iso-tcp",
        setup: Default::default(),
        assembly: None,
        target_faces: &["groove".into()],
        spacing_mm: 0.18,
        link_options: stock_entry(),
    })
    .unwrap();
    let path = report.canonical.unwrap();
    let cuts: Vec<_> = cut_spans(&path)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .filter(|sample| sample.kind == MoveKind::Cut)
        .collect();
    let first = cuts.first().unwrap();
    let last = cuts.last().unwrap();
    assert!((first.tip.x - START).abs() < 1e-8);
    assert!((last.tip.x - END).abs() < 1e-8);
    let travel: f64 = cuts
        .windows(2)
        .map(|pair| pair[0].axis.angle_to(&pair[1].axis))
        .sum();
    assert!(
        (travel - (END - START) * TAU / LEAD).abs() < 1e-6,
        "angular travel {travel}"
    );
}
