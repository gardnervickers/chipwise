//! Rough the eccentric lobe, then finish it in rings through posted replay.
//! The lobe is straight along the bar, so a ball's crest midway between rings
//! is the flat-surface cusp `r - sqrt(r² - (p/2)²)` for ring pitch `p`. Swept
//! cutters measure it against the analytic lobe, independent of the dexel grid.

use std::f64::consts::TAU;

use chipwise_camcheck::{
    Case, Operation,
    envelope::{self, Envelope, along},
    gate::{Comparison, Expected, Gate, Location, Measurement, Threshold},
};
use chipwise_camcore::{
    chart::CylinderChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{Point2, Point3, Polyline2, Unit3};
use chipwise_tools::ToolKind;

use super::{
    lobe::{ECCENTRICITY, ProjectedNormal, RADIUS, part},
    operation,
    rotary_rough::rough_lobe_at,
    stock_entry, tool,
};

const BALL: f64 = 2.0;
const BAR: f64 = 13.0;
/// Case tolerance for the finish and the rough it commits. The planning stock
/// after the rough is sampled at most tolerance·√2 apart. A 26 mm bar 2.4 mm
/// long needs about 800 mm² / pitch² rays, which stays under the 2 000 000
/// ray budget from 20 µm.
const TOLERANCE: f64 = 0.02;
/// Pose spacing for the envelope, well below the cusps measured.
const SWEEP_MM: f64 = 0.02;

struct Rings(Vec<f64>);

impl Pattern for Rings {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let period = ctx.chart.period().expect("lobe chart is periodic").y;
        Ok(self
            .0
            .iter()
            .enumerate()
            .map(|(id, &x)| {
                Pass::chart_polyline(
                    PassInfo::cut(id as u32, -2.4),
                    Polyline2::new(vec![Point2::new(x, 0.0), Point2::new(x, period)]).unwrap(),
                )
            })
            .collect())
    }
}

/// The ray from the lobe's own axis at this station, and the bar's distance
/// along it.
fn station(x: f64, theta: f64) -> ([f64; 3], [f64; 3], f64) {
    let (sin, cos) = theta.sin_cos();
    let e = ECCENTRICITY;
    let reach = -e * cos + (e * e * cos * cos - e * e + BAR * BAR).sqrt();
    ([x, e, 0.0], [0.0, cos, sin], reach)
}

/// The largest signed radial error over these axial stations, every half
/// degree around, with its witness. Positive `sign` reads material left.
fn extreme(
    case: &Case,
    sweep: &chipwise_camcheck::sweep::Sweep,
    xs: &[f64],
    sign: f64,
) -> Result<Measurement, chipwise_camcheck::Error> {
    let bodies = envelope::sweep(case, &sweep.motion.moves, SWEEP_MM)?;
    let tree = Envelope::new(&bodies);
    let mut worst = (f64::NEG_INFINITY, [0.0; 3]);
    for &x in xs {
        for j in 0..720 {
            let (o, d, reach) = station(x, TAU * f64::from(j) / 720.0);
            let s = tree.first(o, d, reach, &|_| true).map_or(reach, |hit| hit.0);
            let error = sign * (s - RADIUS);
            if error > worst.0 {
                worst = (error, along(o, d, RADIUS));
            }
        }
    }
    Ok(Measurement {
        value: worst.0,
        location: Some(Location::at(Point3::from_array(worst.1))),
    })
}

fn cusp(pitch: f64) -> f64 {
    BALL - (BALL * BALL - pitch * pitch / 4.0).sqrt()
}

/// Finish the roughed lobe with rings this far apart, holding the crest
/// between them to each named answer in mm.
fn finish(rough: &Operation, pitch: f64, crests_mm: &[(&str, f64)]) -> GateRun {
    let mut case = part();
    case.stock = StockShape::Cylinder {
        start: [-1.2, 0.0, 0.0],
        end: [1.2, 0.0, 0.0],
        radius: BAR,
    };
    case.tolerance_mm = TOLERANCE;
    let mut ball = tool(ToolKind::BallEndmill, 2.0 * BALL, 5.0);
    ball.definition.id = "gate-ball".into();
    ball.tool_number = 2;
    case.tools = vec![ball, tool(ToolKind::FlatEndmill, 4.0, 8.0)];
    let rings: Vec<f64> = (0..)
        .map(|k| -1.0 + pitch * f64::from(k))
        .take_while(|x| *x <= 1.0 + 1e-9)
        .collect();
    let crests: Vec<f64> = rings.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect();
    let band: Vec<f64> = (0..=40).map(|i| -1.0 + 0.05 * f64::from(i)).collect();
    // Mesh chords sit up to 1.2 µm inside the 192-gon lobe, and contact
    // sampling may spend its 6 µm share of the 20 µm tolerance.
    let budget = Threshold::with_spacing(0.0072, 0.0);
    for &(name, expected) in crests_mm {
        let crests = crests.clone();
        case.expectations.push(Expected::custom(
            name,
            Some("lobe".into()),
            expected,
            Comparison::EqualsWithin(budget),
            move |case, _, sweep, _| extreme(case, sweep, &crests, 1.0),
        ));
    }
    case.expectations.push(Expected::custom(
        "lobe/penetration_mm",
        Some("lobe".into()),
        0.0,
        Comparison::EqualsWithin(budget),
        move |case, _, sweep, _| {
            extreme(case, sweep, &band, -1.0).map(|m| Measurement {
                value: m.value.max(0.0),
                ..m
            })
        },
    ));
    let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Y).unwrap();
    let pattern = Rings(rings);
    let mut op = operation(&case, "lobe-finish", &chart, &pattern, &ProjectedNormal);
    op.allowance = 0.0;
    GateRun::run(&Slice {
        preparation: std::slice::from_ref(rough),
        case: &case,
        operation: &op,
        machine: "xyza-table",
        dialect: "iso-tcp",
        setup: Default::default(),
        assembly: None,
        target_faces: &["lobe".into()],
        spacing_mm: 0.2,
        link_options: stock_entry(),
    })
}

fn gate<'a>(report: &'a GateRun, name: &str) -> &'a Gate {
    report.gates.iter().find(|gate| gate.name == name).unwrap()
}

/// One rough, then rings at two pitches. Each crest matches its closed
/// form, the finish does not cut into the lobe, and a crest held to the
/// finer pitch's answer fails at a located point on the coarser finish.
#[test]
fn rough_then_ring_finish_leaves_the_analytic_crest() {
    // The finish commits the rough under its own budget, so the rough is
    // planned to the same tolerance.
    let (_, roughed) = rough_lobe_at(TOLERANCE, BAR, 0.8, 1.0, GateRun::run);
    assert!(roughed.failure.is_none(), "{:?}", roughed.failure);
    let rough = Operation {
        path: roughed.canonical.unwrap(),
        allowance_mm: 0.3,
        target_faces: vec!["lobe".into()],
    };
    let fine = finish(&rough, 0.4, &[("lobe/crest_mm", cusp(0.4))]);
    assert!(fine.failure.is_none(), "{:?}", fine.failure);
    let coarse = finish(
        &rough,
        0.8,
        &[("lobe/crest_mm", cusp(0.8)), ("control/finer_crest_mm", cusp(0.4))],
    );
    let failed: Vec<_> = coarse.gates.iter().filter(|gate| !gate.pass).collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    let control = gate(&coarse, "control/finer_crest_mm");
    assert!(!control.pass);
    let witness = control.location.as_ref().unwrap().point_mm.unwrap();
    // The witness lies on the lobe midway between two rings.
    assert!((witness.x.abs() - 0.6).abs() < 1e-9 || (witness.x.abs() - 0.2).abs() < 1e-9);
    let radial = (witness - Point3::new(witness.x, ECCENTRICITY, 0.0)).length();
    assert!((radial - RADIUS).abs() < 1e-9);
}
