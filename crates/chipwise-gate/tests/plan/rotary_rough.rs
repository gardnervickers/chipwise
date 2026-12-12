//! Rotary roughing in cylinder levels on the lobe coupon: straight strokes
//! along the axis with the rotary still, stepping around it between strokes.

use chipwise_camcheck::Case;
use chipwise_camcore::{axis::SolverAxes, chart::CylinderChart};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{Point3, Unit3};
use chipwise_ops_rotary::rough::{self, Passes, RotaryLevels};
use chipwise_toolpath::Span;
use chipwise_tools::ToolKind;

use super::{
    cut_spans,
    lobe::{ECCENTRICITY, RADIUS, part},
    operation, stock_entry, tool,
};

const ENVELOPE: f64 = RADIUS + ECCENTRICITY;
/// Stock left on the lobe by every rough here, in mm.
const ALLOWANCE: f64 = 0.3;

/// Rough the lobe out of a bar of this radius with a flat end mill, in levels
/// of this stepdown over this axial reach, through the gate.
pub(super) fn rough_lobe(
    bar_radius: f64,
    reach: f64,
    stepdown: f64,
    run: fn(&Slice<'_>) -> GateRun,
) -> (Case, GateRun) {
    rough_lobe_at(part().tolerance_mm, bar_radius, reach, stepdown, run)
}

/// The same rough planned to this case tolerance in mm. A later operation
/// commits it under its own budget, so it must be planned at that accuracy.
pub(super) fn rough_lobe_at(
    tolerance_mm: f64,
    bar_radius: f64,
    reach: f64,
    stepdown: f64,
    run: fn(&Slice<'_>) -> GateRun,
) -> (Case, GateRun) {
    // Down to the lowest point of the lobe, 7 mm from the axis.
    rough_lobe_with(
        Passes::Along,
        tolerance_mm,
        [bar_radius, RADIUS - ECCENTRICITY],
        reach,
        stepdown,
        &[],
        run,
    )
}

/// The same rough down to a radius, after earlier operations.
fn rough_lobe_to(
    bar_radius: f64,
    bottom_radius: f64,
    reach: f64,
    stepdown: f64,
    preparation: &[chipwise_camcheck::Operation],
    run: fn(&Slice<'_>) -> GateRun,
) -> (Case, GateRun) {
    rough_lobe_with(
        Passes::Along,
        part().tolerance_mm,
        [bar_radius, bottom_radius],
        reach,
        stepdown,
        preparation,
        run,
    )
}

/// The same rough with its cuts running one way or the other.
fn rough_lobe_with(
    passes: Passes,
    tolerance_mm: f64,
    [bar_radius, bottom_radius]: [f64; 2],
    reach: f64,
    stepdown: f64,
    preparation: &[chipwise_camcheck::Operation],
    run: fn(&Slice<'_>) -> GateRun,
) -> (Case, GateRun) {
    let mut case = part();
    case.tolerance_mm = tolerance_mm;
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
        bottom_level: bottom_radius - ENVELOPE,
        stepdown,
        stepover: 1.6,
        ramp_angle: 20.0_f64.to_radians(),
        passes,
    };
    let mut op = operation(&case, "rotary-rough", &chart, &pattern, &SolverAxes);
    op.depth = pattern.bottom_level;
    op.allowance = ALLOWANCE;
    let mut link_options = stock_entry();
    link_options.schedule.ordering = rough::link_options().schedule.ordering;
    let report = run(&Slice {
        preparation,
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

/// Every level of a rough from the bar down to `bottom_radius` in even steps
/// of at most `stepdown` is cut where the lobe, with the allowance on it,
/// lies below it: some cutting tip sits on the level's radius, `raised`
/// above it, within the planner's profile fit.
fn every_level_is_cut(
    samples: &[(Point3, Unit3)],
    [bar_radius, bottom_radius]: [f64; 2],
    stepdown: f64,
    raised: f64,
) {
    let count = ((bar_radius - bottom_radius) / stepdown).ceil();
    let radii: Vec<_> = samples.iter().map(|(tip, _)| tip.y.hypot(tip.z)).collect();
    for index in 1..=count as u32 {
        let level = bar_radius - (bar_radius - bottom_radius) * f64::from(index) / count + raised;
        // The lobe's lowest point is 7 mm from the axis.
        if level > RADIUS - ECCENTRICITY + ALLOWANCE {
            assert!(
                radii.iter().any(|radius| (radius - level).abs() < 0.03),
                "no cut at {level} mm"
            );
        }
    }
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
    every_level_is_cut(&samples, [13.0, RADIUS - ECCENTRICITY], 1.0, 0.0);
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

/// The same level in rings, run twice: the second run posts the same bytes.
/// Rings leave the lobe's slope in steps, so the leftover gate fails and the
/// two runs are compared here rather than by the gate's repeat.
#[test]
fn level_rings_post_the_same_bytes_twice() {
    let run = || {
        rough_lobe_with(
            Passes::Around,
            part().tolerance_mm,
            [11.2, RADIUS - ECCENTRICITY],
            0.8,
            5.0,
            &[],
            GateRun::run,
        )
        .1
    };
    let (first, second) = (run(), run());
    assert!(first.posted_text.is_some(), "{:?}", first.failure);
    assert_eq!(first.posted_text, second.posted_text);
    assert_eq!(first.avoidance, second.avoidance);
}

/// A rough to 10 mm from the axis, then the whole rough: the second starts
/// from the stock the first left, so it cuts nothing above what is left.
#[test]
fn a_later_rough_skips_what_an_earlier_one_removed() {
    // The first stops short of the lobe, so only its leftover gate fails.
    let (_, first) = rough_lobe_to(13.0, 10.0, 0.8, 1.0, &[], GateRun::run);
    assert!(first.canonical.is_some(), "{:?}", first.failure);
    // A bottom above the lobe's lowest point: every level down to it is cut.
    every_level_is_cut(&cuts(&first), [13.0, 10.0], 1.0, 0.0);
    let earlier = [chipwise_camcheck::Operation {
        path: first.canonical.clone().unwrap(),
        allowance_mm: 0.3,
        target_faces: vec!["lobe".into()],
    }];
    let (_, second) = rough_lobe_to(
        13.0,
        RADIUS - ECCENTRICITY,
        0.8,
        1.0,
        &earlier,
        GateRun::run,
    );
    assert!(second.failure.is_none(), "{:?}", second.failure);
    // Tips between the bar and what the first rough left, clear of the
    // heights at which pieces start and end.
    let between = |report: &GateRun| {
        cuts(report)
            .iter()
            .map(|(tip, _)| tip.y.hypot(tip.z))
            .filter(|radius| (11.2..13.5).contains(radius))
            .count()
    };
    // The first cuts its upper levels there; the second has nothing to cut
    // above the 10 mm the first went down to.
    assert!(between(&first) > 20, "{}", between(&first));
    assert_eq!(between(&second), 0);
}

/// The same rough in rings around the axis, with a stepdown that does not
/// divide the depth: the rotary turns through the cuts, which stay at their
/// levels, every level is cut, and the posted, replayed program removes
/// stock and never gouges. Rings stop where the lobe stands above a level,
/// so they leave its slope in steps of up to a stepdown: only the leftover
/// gate may fail.
#[test]
fn level_rings_rough_the_lobe_without_gouging() {
    let stepdown = 1.4;
    let (case, report) = rough_lobe_with(
        Passes::Around,
        part().tolerance_mm,
        [13.0, RADIUS - ECCENTRICITY],
        0.8,
        stepdown,
        &[],
        GateRun::run,
    );
    // The replay was measured and gated: a failure can only be a gate.
    assert!(
        report.stages.contains(&Stage::Simulate),
        "{:?}",
        report.failure
    );
    let metrics = report.metrics.as_ref().unwrap();
    assert!(metrics.removed_volume_mm3 > 0.0);
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
    for gate in report.gates.iter().filter(|gate| !gate.pass) {
        assert!(gate.name.starts_with("leftover/"), "{gate:?}");
        assert!(
            gate.value.is_some_and(|left| left < stepdown + 0.45),
            "{gate:?}"
        );
    }
    let samples = cuts(&report);
    // A ring cannot settle onto the part as a stroke does, so each level's
    // rings run higher by what the rough leaves on it.
    every_level_is_cut(&samples, [13.0, RADIUS - ECCENTRICITY], stepdown, ALLOWANCE);
    for (tip, axis) in &samples {
        let radial = Unit3::new(*tip - Point3::new(tip.x, 0.0, 0.0)).unwrap();
        assert!(axis.get().dot(radial.get()) > 1.0 - 1e-9);
        assert!(tip.x.abs() <= 0.8 + 1e-6);
    }
    let radii = samples.iter().map(|(tip, _)| tip.y.hypot(tip.z));
    let (low, high) = radii.fold((f64::INFINITY, 0.0_f64), |(low, high), r| {
        (low.min(r), high.max(r))
    });
    assert!(low < 8.5 && high > 11.5, "{low}..{high}");
    // Most moves turn the rotary.
    let turning = samples
        .windows(2)
        .filter(|pair| pair[0].1 != pair[1].1)
        .count();
    assert!(
        2 * turning > samples.len(),
        "{turning} of {}",
        samples.len()
    );
}
