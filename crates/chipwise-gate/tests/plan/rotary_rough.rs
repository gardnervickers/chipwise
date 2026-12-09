//! Rotary roughing in cylinder levels on the lobe coupon: straight strokes
//! along the axis with the rotary still, stepping around it between strokes.

use chipwise_camcheck::Case;
use chipwise_camcore::{axis::ChartNormal, chart::CylinderChart};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{Point3, Unit3};
use chipwise_ops_rotary::rough::{self, RotaryLevels};
use chipwise_toolpath::Span;
use chipwise_tools::ToolKind;

use super::{
    cut_spans,
    lobe::{ECCENTRICITY, RADIUS, part},
    operation, stock_entry, tool,
};

const ENVELOPE: f64 = RADIUS + ECCENTRICITY;

/// Rough the lobe out of a bar of this radius with a flat end mill, in levels
/// of this stepdown over this axial reach, through the gate.
fn rough_lobe(
    bar_radius: f64,
    reach: f64,
    stepdown: f64,
    run: fn(&Slice<'_>) -> GateRun,
) -> (Case, GateRun) {
    let mut case = part();
    case.stock = StockShape::Cylinder {
        start: [-1.2, 0.0, 0.0],
        end: [1.2, 0.0, 0.0],
        radius: bar_radius,
    };
    case.tools = vec![tool(ToolKind::FlatEndmill, 4.0, 8.0)];
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, ENVELOPE, Unit3::Y).unwrap();
    let pattern = RotaryLevels {
        axial: [-reach, reach],
        start_arc: 0.0,
        top_level: bar_radius - ENVELOPE,
        // Down to the lowest point of the lobe, 7 mm from the axis.
        bottom_level: (RADIUS - ECCENTRICITY) - ENVELOPE,
        stepdown,
        stepover: 1.6,
        ramp_angle: 20.0_f64.to_radians(),
    };
    let mut op = operation(&case, "rotary-rough", &chart, &pattern, &ChartNormal);
    op.depth = pattern.bottom_level;
    op.allowance = 0.3;
    let mut link_options = stock_entry();
    link_options.ordering = rough::link_options().ordering;
    let report = run(&Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        machine: "xyza-table",
        dialect: "linuxcnc-pivot",
        setup: Default::default(),
        assembly: None,
        target_faces: &["lobe".into()],
        spacing_mm: 0.2,
        link_options,
    });
    (case, report)
}

/// Tips and tool axes of the cutting motion, in order.
fn cuts(report: &GateRun) -> Vec<(Point3, Unit3)> {
    cut_spans(report.canonical.as_ref().unwrap())
        .flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples
                .iter()
                .map(|sample| (sample.tip, sample.axis))
                .collect(),
            Span::ConstantAxis { axis, moves } => moves
                .iter()
                .flat_map(|motion| [motion.curve.start(), motion.curve.end()])
                .map(|tip| (tip, *axis))
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// Rough the lobe out of a larger bar: every level is cut from just under
/// the bar down to the lobe, the tool stays radial, and the posted, replayed
/// program removes stock and never gouges. The cuts are straight strokes:
/// the rotary turns only in the steps between them.
#[test]
fn level_strokes_rough_the_lobe_without_gouging() {
    let (case, report) = rough_lobe(13.0, 0.8, 1.0, GateRun::run);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let samples = cuts(&report);
    for (tip, axis) in &samples {
        let radial = Unit3::new(*tip - Point3::new(tip.x, 0.0, 0.0)).unwrap();
        assert!(axis.get().dot(radial.get()) > 1.0 - 1e-9);
        assert!(tip.x.abs() <= 0.8 + 1e-6);
    }
    let radii = samples.iter().map(|(tip, _)| tip.y.hypot(tip.z));
    let (low, high) = radii.fold((f64::INFINITY, 0.0_f64), |(low, high), r| {
        (low.min(r), high.max(r))
    });
    assert!(low < 7.5 && high > 11.5, "{low}..{high}");
    // Most moves hold the rotary still.
    let turning = samples
        .windows(2)
        .filter(|pair| pair[0].1 != pair[1].1)
        .count();
    let still = samples.len() - 1 - turning;
    assert!(still > turning, "{still} still, {turning} turning");
    let metrics = report.metrics.unwrap();
    assert!(metrics.removed_volume_mm3 > 0.0);
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
}

/// One level on a bar just larger than the lobe, run twice: the second run
/// posts the same bytes.
#[test]
fn level_roughing_posts_the_same_bytes_twice() {
    let (_, report) = rough_lobe(11.2, 0.8, 5.0, GateRun::run_twice);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    assert_eq!(report.stages.last(), Some(&Stage::Determinism));
}
