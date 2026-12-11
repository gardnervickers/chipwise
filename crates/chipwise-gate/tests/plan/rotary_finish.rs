use std::f64::consts::TAU;

use chipwise_camcheck::Case;
use chipwise_camcore::{axis::ChartNormal, chart::CylinderChart, pattern::LineDirection};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice, Stage};
use chipwise_geom::{Point3, Unit3};
use chipwise_ops_rotary::finish::{self, FinishStyle, RotaryFinish, RotaryRough, Stepover};
use chipwise_toolpath::{MoveKind, PoseSample, Span, Toolpath};
use chipwise_tools::ToolKind;

use super::{
    cut_spans,
    lobe::{ECCENTRICITY, RADIUS, part},
    operation, stock_entry, tool,
};

const ENVELOPE: f64 = RADIUS + ECCENTRICITY;

fn finish_lobe(style: FinishStyle, stepover: Stepover, reach: f64) -> Toolpath {
    finish_lobe_for(style, stepover, reach, None, "linuxcnc-pivot").0
}

/// The canonical path and the posted program for a controller dialect.
fn finish_lobe_for(
    style: FinishStyle,
    stepover: Stepover,
    reach: f64,
    sweep: Option<f64>,
    dialect: &str,
) -> (Toolpath, String) {
    finish_lobe_runs(style, stepover, reach, sweep, &[dialect], false)
        .pop()
        .unwrap()
}

/// One plan posted for each dialect: the canonical path and each posted
/// program. With `twice` the first dialect's run is repeated and must post
/// the same bytes.
fn finish_lobe_runs(
    style: FinishStyle,
    stepover: Stepover,
    reach: f64,
    sweep: Option<f64>,
    dialects: &[&str],
    twice: bool,
) -> Vec<(Toolpath, String)> {
    let case = part();
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, ENVELOPE, Unit3::Y).unwrap();
    let pattern = RotaryFinish {
        style,
        axial: [-reach, reach],
        start_arc: 0.0,
        sweep,
        // Below the lowest point of the lobe, which is 7 mm from the axis.
        level: (RADIUS - ECCENTRICITY) - ENVELOPE - 0.5,
        envelope_radius: ENVELOPE,
        stepover,
        direction: LineDirection::Zigzag,
        run_off: [0.0, 0.0],
    };
    let mut op = operation(&case, "rotary-finish", &chart, &pattern, &ChartNormal);
    op.depth = pattern.level;
    let mut link_options = stock_entry();
    link_options.ordering = finish::link_options().ordering;
    // The levels ride up onto the lobe; keep the tool down across (#61).
    link_options.join_contact_transitions = true;
    let slice = Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        // The table with TCP, so TCP and pivot posts both run as chosen.
        machine: "xyza-table-tcp",
        dialect: dialects[0],
        setup: Default::default(),
        assembly: None,
        target_faces: &["lobe".into()],
        spacing_mm: 0.22,
        link_options,
    };
    let mut reports = GateRun::run_dialects(&slice, dialects);
    if twice {
        let first = reports.remove(0).repeat(&slice);
        assert!(first.stages.contains(&Stage::Determinism));
        reports.insert(0, first);
    }
    reports
        .into_iter()
        .map(|report| {
            // A sector leaves the rest of the lobe as it was: only the leftover
            // gate on the whole lobe may fail, and only outside the sector.
            if let Some(sweep) = sweep {
                assert!(report.posted_text.is_some(), "{:?}", report.failure);
                for gate in report.gates.iter().filter(|gate| !gate.pass) {
                    assert!(gate.name.starts_with("leftover/"), "{gate:?}");
                    let point = gate.location.as_ref().unwrap().point_mm.unwrap();
                    let angle = point.z.atan2(point.y).rem_euclid(TAU) * ENVELOPE;
                    assert!(angle > sweep, "stock left inside the sector at {point:?}");
                }
            } else {
                assert!(report.failure.is_none(), "{:?}", report.failure);
            }
            (report.canonical.unwrap(), report.posted_text.unwrap())
        })
        .collect()
}

fn cuts(path: &Toolpath) -> Vec<&PoseSample> {
    cut_spans(path)
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .filter(|sample| sample.kind == MoveKind::Cut)
        .collect()
}

/// Signed rotation of the tool axis about X over consecutive samples, in turns.
fn turns(samples: &[&PoseSample]) -> (f64, f64) {
    let (mut net, mut total) = (0.0, 0.0);
    for pair in samples.windows(2) {
        let [a, b] = [pair[0].axis.get(), pair[1].axis.get()];
        let step = a.cross(b).x.atan2(a.dot(b));
        net += step;
        total += step.abs();
    }
    (net / TAU, total / TAU)
}

fn radial_and_in_range(samples: &[&PoseSample]) {
    for sample in samples {
        assert!(sample.axis.get().x.abs() < 1e-9);
        assert!((-0.8 - 1e-6..=0.8 + 1e-6).contains(&sample.tip.x));
    }
}

#[test]
fn helix_finishes_the_lobe_in_one_continuous_rotation() {
    // Posted for a controller without TCP: the post does the pivot
    // arithmetic, and the replay of that program is what the gate verifies.
    let (path, program) = finish_lobe_for(
        FinishStyle::Helix,
        Stepover::Cusp(0.03),
        0.6,
        None,
        "linuxcnc-pivot",
    );
    // The A word keeps counting past one turn instead of wrapping.
    let furthest = program
        .lines()
        .filter_map(|block| {
            block
                .split_ascii_whitespace()
                .find_map(|word| word.strip_prefix('A')?.parse::<f64>().ok())
        })
        .fold(0.0_f64, |furthest, a| furthest.max(a.abs()));
    assert!(furthest > 3.5 * 360.0, "A reached only {furthest}°");
    assert!(program.contains("G93") && !program.contains("G43.4"));
    let samples = cuts(&path);
    radial_and_in_range(&samples);
    // A ring, two turns of helix for the 0.69 mm cusp pitch, and a ring.
    let (net, total) = turns(&samples);
    assert!((net - 4.0).abs() < 1e-6, "{net} turns");
    assert!((total - net).abs() < 1e-6, "the rotary reversed");
    // The lobe is not round: the tip follows it between 7 and 11 mm from the axis.
    let radii = samples
        .iter()
        .map(|sample| sample.tip.y.hypot(sample.tip.z));
    let (low, high) = radii.fold((f64::INFINITY, 0.0_f64), |(low, high), r| {
        (low.min(r), high.max(r))
    });
    assert!(low < 7.2 && high > 10.8, "{low}..{high}");
}

#[test]
fn rings_and_axial_lines_finish_the_lobe_without_winding_up() {
    let rings = finish_lobe(FinishStyle::Rings, Stepover::Cusp(0.03), 0.8);
    let samples = cuts(&rings);
    radial_and_in_range(&samples);
    // Four rings, alternating, leave the rotary where it started.
    let (net, total) = turns(&samples);
    assert!((total - 4.0).abs() < 0.05, "{total} turns");
    assert!(net.abs() < 0.05, "{net} net turns");

    let axial = finish_lobe(FinishStyle::Axial, Stepover::Distance(2.0), 0.8);
    let samples = cuts(&axial);
    radial_and_in_range(&samples);
    // Lines along the axis step once around the part.
    let (net, _) = turns(&samples);
    assert!(net.abs() <= 1.0 + 1e-6, "{net} turns");
}

/// A sector of the lobe: the tool stays radial inside the quarter turn and
/// never swings round to the rest of the lobe, which keeps its stock.
#[test]
fn a_sector_finish_stays_inside_its_quarter_turn() {
    let quarter = 0.25 * TAU;
    // Rings and axial lines, posted with pivot math: the lines turn A at
    // clearance between them (#96).
    for (style, dialect) in [
        (FinishStyle::Rings, "linuxcnc-pivot"),
        (FinishStyle::Axial, "linuxcnc-pivot"),
    ] {
        let (path, _) = finish_lobe_for(
            style,
            Stepover::Distance(0.4),
            0.8,
            Some(quarter * ENVELOPE),
            dialect,
        );
        // Cutting tool axes, whether the axis turns during a move or not.
        let axes: Vec<_> = cut_spans(&path)
            .flat_map(|span| match span {
                Span::ConstantAxis { axis, .. } => vec![axis.get()],
                Span::Simultaneous { samples, .. } => samples
                    .iter()
                    .filter(|sample| sample.kind == MoveKind::Cut)
                    .map(|sample| sample.axis.get())
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        assert!(axes.iter().all(|axis| axis.x.abs() < 1e-9), "{style:?} tilted");
        // Arc zero is +Y, turning toward +Z about +X.
        let angles: Vec<f64> = axes.iter().map(|axis| axis.z.atan2(axis.y)).collect();
        assert!(
            angles
                .iter()
                .all(|angle| (-1e-6..=quarter + 1e-6).contains(angle)),
            "{style:?} left the sector"
        );
        let (low, high) = angles
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &a| {
                (low.min(a), high.max(a))
            });
        assert!(low < 1e-3 && high > quarter - 1e-3, "{style:?} {low}..{high}");
    }
}

/// One helical finish, planned once and posted with TCP and with pivot math
/// for both controller families: every program replays onto the canonical
/// tool tip within the post's tolerance, and only the TCP posts switch TCP
/// on. The first is posted a second time and gives the same bytes.
#[test]
fn tcp_and_pivot_posts_replay_to_the_same_tip() {
    let dialects = [
        ("iso-tcp", true),
        ("iso-pivot", false),
        ("linuxcnc-tcp", true),
        ("linuxcnc-pivot", false),
    ];
    let runs = finish_lobe_runs(
        FinishStyle::Helix,
        Stepover::Cusp(0.03),
        0.6,
        None,
        &dialects.map(|(dialect, _)| dialect),
        true,
    );
    assert_eq!(runs.len(), dialects.len());
    for ((dialect, tcp), (_, program)) in dialects.into_iter().zip(runs) {
        assert_eq!(program.contains("G93"), !tcp, "{dialect}");
        assert_eq!(
            program.contains("G43.4") || program.contains("M428"),
            tcp,
            "{dialect}"
        );
    }
}

/// Write the helical finish as a static Lab case for viewing:
/// `CHIPWISE_LAB_OUT=cam/lab/.cache/lab-data cargo test -p chipwise-gate --test plan export_lobe -- --ignored`
#[test]
#[ignore = "writes a Lab export for manual viewing"]
fn export_lobe_helix_lab_case() {
    let out = std::env::var("CHIPWISE_LAB_OUT").expect("set CHIPWISE_LAB_OUT");
    let mut case = part();
    case.id = "wrapped/lobe-helix/ball4".into();
    case.tags = vec!["rotary".into(), "finishing".into()];
    case.operations = vec![chipwise_camcheck::Operation {
        path: finish_lobe(FinishStyle::Helix, Stepover::Cusp(0.01), 0.8),
        allowance_mm: 0.0,
        target_faces: vec!["lobe".into()],
    }];
    chipwise_camcheck::lab::export(
        std::path::Path::new(&out),
        &[case],
        chipwise_camcheck::Tier::Fast,
        &chipwise_camcheck::lab::metrics_root(),
    )
    .unwrap();
}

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
    let pattern = RotaryRough {
        finish: RotaryFinish {
            style: FinishStyle::Rings,
            axial: [-reach, reach],
            start_arc: 0.0,
            sweep: None,
            // Down to the lowest point of the lobe, 7 mm from the axis.
            level: (RADIUS - ECCENTRICITY) - ENVELOPE - 0.1,
            envelope_radius: bar_radius,
            stepover: Stepover::Distance(1.6),
            direction: LineDirection::Zigzag,
            run_off: [0.0, 0.0],
        },
        top_level: bar_radius - ENVELOPE,
        stepdown,
    };
    let mut op = operation(&case, "rotary-rough", &chart, &pattern, &ChartNormal);
    op.depth = pattern.finish.level;
    op.allowance = 0.3;
    let mut link_options = stock_entry();
    link_options.ordering = finish::link_options().ordering;
    // The levels ride up onto the lobe; keep the tool down across (#61).
    link_options.join_contact_transitions = true;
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

/// Rough the lobe out of a larger bar with a flat end mill: rings at levels
/// stepping in toward the axis, each riding up onto the lobe where it stands
/// higher. The posted, replayed program removes stock and never gouges.
#[test]
fn rings_rough_the_lobe_in_levels_without_gouging() {
    let (case, report) = rough_lobe(13.0, 0.8, 1.0, GateRun::run);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let path = report.canonical.unwrap();
    let samples = cuts(&path);
    radial_and_in_range(&samples);
    // Every level is cut: tips reach from just under the bar down to the lobe.
    let radii = samples
        .iter()
        .map(|sample| sample.tip.y.hypot(sample.tip.z));
    let (low, high) = radii.fold((f64::INFINITY, 0.0_f64), |(low, high), r| {
        (low.min(r), high.max(r))
    });
    assert!(low < 7.5 && high > 11.5, "{low}..{high}");
    let metrics = report.metrics.unwrap();
    assert!(metrics.removed_volume_mm3 > 0.0);
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
}

/// One level of the same roughing on a bar just larger than the lobe, run
/// twice: the second run posts the same bytes.
#[test]
fn rotary_roughing_posts_the_same_bytes_twice() {
    let (_, report) = rough_lobe(11.2, 0.8, 5.0, GateRun::run_twice);
    assert!(report.failure.is_none(), "{:?}", report.failure);
    assert_eq!(report.stages.last(), Some(&Stage::Determinism));
}
