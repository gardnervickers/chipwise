use chipwise_contact::{ClearanceScene, ObstacleKind, SweepStatus, clearance};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};

use super::{
    Aabb3, Curve3, FixedAxisCurve, Point3, PoseCurve, SweepOptions, Unit3, swept_clearance,
};

const ARC_START: Point3 = Point3::new(3.0, 0.0, 0.0);

fn arc(to: Point3) -> Curve3 {
    Curve3::arc_from_center(ARC_START, to, Point3::ZERO, Unit3::Z, 1.0e-10).unwrap()
}

#[test]
fn fixed_axis_travel_bounds_dense_samples_of_long_arcs_and_helices() {
    let (sin, cos) = 300_f64.to_radians().sin_cos();
    let cases = [
        ("semicircle", arc(-ARC_START)),
        ("300° arc", arc(Point3::new(3.0 * cos, 3.0 * sin, 0.0))),
        ("full circle", arc(ARC_START)),
        (
            "two-turn helix",
            Curve3::helix(
                ARC_START,
                ARC_START + 2.0 * Point3::Z,
                Point3::ZERO,
                Unit3::Z,
                1,
                1.0e-10,
            )
            .unwrap(),
        ),
    ];
    for (name, curve) in cases {
        let motion = FixedAxisCurve::new(curve, Unit3::Z);
        let parameters = (0..=128).map(|i| f64::from(i) / 128.0).collect::<Vec<_>>();
        let tips = parameters
            .iter()
            .map(|&s| motion.pose(s).tip)
            .collect::<Vec<_>>();
        // A sampled walk gives a lower bound on actual material-point travel,
        // even when both ends of an interval coincide.
        let roundoff = 1.0e-12 * curve.length();
        for (i, &s0) in parameters.iter().enumerate() {
            let mut travel = 0.0;
            for (j, &s1) in parameters.iter().enumerate().skip(i + 1) {
                travel += tips[j - 1].distance(tips[j]);
                let bound = motion.displacement_bound(s0, s1);
                assert!(
                    travel <= bound + roundoff,
                    "{name} on [{s0}, {s1}] travels at least {travel} mm, exceeding {bound} mm"
                );
            }
        }
    }
}

#[test]
fn full_circle_sweep_detects_fixture_opposite_the_coincident_endpoints() {
    let motion = FixedAxisCurve::new(arc(ARC_START), Unit3::Z);
    let fixture = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            Point3::new(-3.2, -0.2, 0.01),
            Point3::new(-2.8, 0.2, 0.8),
        ])),
        0.003,
    )
    .unwrap();
    let mut scene = ClearanceScene::new();
    scene
        .add_source(
            "far side fixture",
            ObstacleKind::Fixture,
            fixture.distance_source().unwrap(),
            0.0,
            0.0,
        )
        .unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 0.5 }, 0.7).unwrap(),
        AssemblyGeometry {
            stickout: 0.9,
            shank_diameter: 0.5,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let options = SweepOptions::default();
    for s in [0.0, 1.0] {
        assert!(
            clearance(&scene, &assembly, motion.pose(s), options.tolerance)
                .unwrap()
                .ok
        );
    }
    assert!(
        !clearance(&scene, &assembly, motion.pose(0.5), options.tolerance)
            .unwrap()
            .ok
    );
    let report = swept_clearance(&scene, &assembly, &motion, options).unwrap();
    assert!(
        matches!(report.status, SweepStatus::Violation { s, .. } if s == 0.5),
        "expected the fixture strike halfway round the arc, got {report:?}"
    );
}
