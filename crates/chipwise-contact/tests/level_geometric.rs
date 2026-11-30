#[path = "../src/clearance/test_support/mod.rs"]
mod clearance_support;

use std::f64::consts::{FRAC_PI_2, TAU};

use chipwise_contact::level::{
    AxisField, ChartLevel, CylinderLevel, Fibre, FibreDirection, LevelChart, LevelContact,
    PlanarLevel,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Bvh, ChartGeometry, ChartPoint, GeomError, Metric2, Point2, Point3, PointIn, Rigid,
    StandardChart, Unit3, UnitIn, Vec2, glam::DQuat, tolerance::ToleranceBudget,
};
use clearance_support::box_mesh;

#[derive(Clone, Copy)]
struct AnalyticChart {
    geometry: StandardChart,
    expose_standard: bool,
    certify_speed: bool,
}

impl ChartGeometry for AnalyticChart {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        Ok(match self.geometry {
            StandardChart::Plane(frame) => frame
                .inverse()
                .apply_point(PointIn::new(point))
                .into_inner()
                .truncate(),
            StandardChart::Cylinder {
                origin,
                axis,
                radius,
                radial,
                circumferential,
            } => {
                let delta = point - origin;
                Point2::new(
                    delta.dot(axis.get()),
                    delta
                        .dot(circumferential.get())
                        .atan2(delta.dot(radial.get()))
                        .rem_euclid(TAU)
                        * radius,
                )
            }
        })
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        Ok(match self.geometry {
            StandardChart::Plane(frame) => ChartPoint {
                point: frame
                    .apply_point(PointIn::new(q.extend(depth)))
                    .into_inner(),
                normal: frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner(),
                metric: Metric2::IDENTITY,
            },
            StandardChart::Cylinder {
                origin,
                axis,
                radius,
                radial,
                circumferential,
            } => {
                let (sin, cos) = (q.y.rem_euclid(TAU * radius) / radius).sin_cos();
                let normal = Unit3::new(cos * radial.get() + sin * circumferential.get()).unwrap();
                ChartPoint {
                    point: origin + q.x * axis.get() + (radius + depth) * normal.get(),
                    normal,
                    metric: Metric2 {
                        uu: 1.0,
                        uv: 0.0,
                        vv: ((radius + depth) / radius).powi(2),
                    },
                }
            }
        })
    }

    fn period(&self) -> Option<Vec2> {
        match self.geometry {
            StandardChart::Plane(_) => None,
            StandardChart::Cylinder { radius, .. } => Some(Vec2::new(0.0, TAU * radius)),
        }
    }

    fn standard(&self) -> Option<StandardChart> {
        self.expose_standard.then_some(self.geometry)
    }

    fn uniform_metric(&self) -> bool {
        self.certify_speed
    }
}

fn contains(ranges: &[[f64; 2]], low: f64, high: f64) -> bool {
    ranges
        .iter()
        .any(|range| range[0] <= low && high <= range[1])
}

fn compare(actual: &Fibre, expected: &Fibre, tolerance: f64) {
    assert!(expected.unresolved.is_empty(), "{expected:?}");
    assert!(!expected.blocked.is_empty(), "{expected:?}");
    let mut possible = actual.blocked.clone();
    possible.extend_from_slice(&actual.unresolved);
    possible.sort_by(|a, b| a[0].total_cmp(&b[0]));
    for &[lo, hi] in &expected.blocked {
        let mut cursor = lo;
        for &[start, end] in &possible {
            if start > cursor {
                break;
            }
            cursor = cursor.max(end);
        }
        assert!(cursor >= hi, "{actual:?}, {expected:?}");
    }
    for &[lo, hi] in &expected.blocked {
        if hi - lo > 2.0 * tolerance {
            assert!(
                contains(&actual.blocked, lo + tolerance, hi - tolerance),
                "{actual:?}, {expected:?}"
            );
        }
    }
    let padded: Vec<_> = expected
        .blocked
        .iter()
        .map(|&[lo, hi]| [lo - tolerance, hi + tolerance])
        .collect();
    for &[lo, hi] in &actual.blocked {
        assert!(contains(&padded, lo, hi), "{actual:?}, {expected:?}");
    }
    for &[lo, hi] in &actual.unresolved {
        assert!(
            expected
                .blocked
                .iter()
                .flatten()
                .any(|&end| end - tolerance <= lo && hi <= end + tolerance),
            "{actual:?}, {expected:?}"
        );
    }
}

#[test]
fn hidden_plane_matches_translating_fibres() {
    let mesh = box_mesh(Point3::splat(-1.0), Point3::ONE);
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 0.5 }, 1.2).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let mut chart = AnalyticChart {
        geometry: StandardChart::Plane(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        ),
        expose_standard: true,
        certify_speed: true,
    };
    let depth = 0.3;
    let fast = PlanarLevel::from_chart(&contact, &chart, depth)
        .unwrap()
        .unwrap();
    chart.expose_standard = false;
    assert!(
        PlanarLevel::from_chart(&contact, &chart, depth)
            .unwrap()
            .is_none()
    );
    let level = ChartLevel::new(&contact, &chart, depth, AxisField::Constant(Unit3::Z));
    let limits = [-3.0, 3.0];
    let actual = level
        .fibres(FibreDirection::X, &[0.0, 3.0], limits)
        .unwrap();
    let expected = fast.fibres(FibreDirection::X, &[0.0, 3.0], limits).unwrap();
    compare(
        &actual[0],
        &expected[0],
        fast.numerical_tolerance().max(level.numerical_tolerance()),
    );
    assert_eq!(actual[1], Fibre::default());
    assert_eq!(actual[1], expected[1]);

    let direct = contact
        .chart_fibre(
            &chart,
            depth,
            AxisField::Constant(Unit3::Z),
            FibreDirection::X,
            0.0,
            limits,
        )
        .unwrap();
    assert_eq!(direct, actual[0]);

    chart.certify_speed = false;
    let unproved = contact
        .chart_fibre(
            &chart,
            depth,
            AxisField::Constant(Unit3::Z),
            FibreDirection::X,
            3.0,
            limits,
        )
        .unwrap();
    assert_eq!(
        unproved,
        Fibre {
            blocked: vec![],
            unresolved: vec![limits]
        }
    );
}

#[test]
fn hidden_cylinder_matches_rotary_fibres_across_the_seam() {
    let mesh = box_mesh(Point3::new(-1.0, -1.0, -0.75), Point3::new(1.0, 1.0, 0.75));
    let bvh = Bvh::new(&mesh);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 0.5 }, 1.2).unwrap();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let radius = 1.4;
    let mut chart = AnalyticChart {
        geometry: StandardChart::Cylinder {
            origin: Point3::ZERO,
            axis: Unit3::Z,
            radial: Unit3::X,
            circumferential: Unit3::Y,
            radius,
        },
        expose_standard: true,
        certify_speed: true,
    };
    let depth = -0.35;
    let fast = CylinderLevel::from_chart(&contact, &chart, depth)
        .unwrap()
        .unwrap();
    chart.expose_standard = false;
    assert!(
        CylinderLevel::from_chart(&contact, &chart, depth)
            .unwrap()
            .is_none()
    );
    let axis = AxisField::Varying {
        axis: &|_, at| Ok(at.normal),
        max_angular_rate: 1.0 / radius,
    };
    let level = ChartLevel::new(&contact, &chart, depth, axis);
    assert_eq!(fast.periods(), chart.period());
    assert_eq!(level.periods(), fast.periods());
    let limits = [-0.3, FRAC_PI_2 * radius + 0.3];
    let actual = level
        .fibres(FibreDirection::Y, &[0.0, 3.0], limits)
        .unwrap();
    let expected = fast.fibres(FibreDirection::Y, &[0.0, 3.0], limits).unwrap();
    compare(
        &actual[0],
        &expected[0],
        fast.numerical_tolerance().max(level.numerical_tolerance()),
    );
    assert_eq!(actual[1], Fibre::default());
    assert_eq!(actual[1], expected[1]);
    for s in limits {
        let q = Point2::new(0.0, s);
        let (a, b) = (fast.pose(q).unwrap(), level.pose(q).unwrap());
        assert!(a.tip.distance(b.tip) < 1e-12);
        assert!(a.axis.get().distance(b.axis.get()) < 1e-12);
    }
}
