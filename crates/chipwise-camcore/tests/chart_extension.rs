use std::f64::consts::TAU;

use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    chart::{Chart, ChartGeometry, ChartPoint, LiftedPolyline, Metric2},
    pattern::PassInfo,
};
use chipwise_contact::level::{AxisField, Fibre, FibreDirection, LevelContact};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, FaceId, FaceInfo, GeomError, MeshBuildOptions, Point2, Point3, Polyline2,
    SurfaceHint, TriMesh, Unit3, Vec2, Vec3, tolerance::ToleranceBudget,
};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};

const RADIUS: f64 = 2.0;
const RADIAL_RATE: f64 = -0.8;
const AXIAL_RATE: f64 = 0.6;

struct ConeChart;

impl ChartGeometry for ConeChart {
    fn to_chart(&self, point: Point3) -> Result<Point2, GeomError> {
        Ok(Point2::new(
            (point.truncate().length() - RADIUS) * RADIAL_RATE + point.z * AXIAL_RATE,
            point.y.atan2(point.x).rem_euclid(TAU) * RADIUS,
        ))
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let radius = RADIUS + q.x * RADIAL_RATE + depth * AXIAL_RATE;
        if radius <= 0.0 {
            return Err(GeomError::Degenerate {
                what: "cone radius",
                value_mm: radius,
            });
        }
        let (sin, cos) = (q.y.rem_euclid(TAU * RADIUS) / RADIUS).sin_cos();
        let radial = Vec3::new(cos, sin, 0.0);
        Ok(ChartPoint {
            point: radial * radius + Vec3::Z * (q.x * AXIAL_RATE - depth * RADIAL_RATE),
            normal: Unit3::new(radial * AXIAL_RATE - Vec3::Z * RADIAL_RATE).unwrap(),
            metric: Metric2 {
                uu: 1.0,
                uv: 0.0,
                vv: (radius / RADIUS).powi(2),
            },
        })
    }

    fn period(&self) -> Option<Vec2> {
        Some(Vec2::new(0.0, TAU * RADIUS))
    }

    fn lift_speed_bound(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        // Radius is affine along the segment. The axial stretch is one,
        // and the circumferential stretch is largest at the wider endpoint.
        let delta = to - from;
        Ok(Some(
            self.metric(from, depth)?
                .length(delta)
                .max(self.metric(to, depth)?.length(delta)),
        ))
    }
}

impl Chart for ConeChart {
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        let points = path.points();
        let mut vertices = vec![(points[0], self.lift(points[0], depth)?)];
        let mut chord_bound_mm: f64 = 0.0;
        for pair in points.windows(2) {
            let bound = self.lift_chord_deviation(pair[0], pair[1], depth)?.unwrap();
            let pieces = (bound / tolerance).ceil().max(1.0) as u32;
            chord_bound_mm = chord_bound_mm.max(bound / f64::from(pieces));
            for i in 1..=pieces {
                let q = pair[0].lerp(pair[1], f64::from(i) / f64::from(pieces));
                vertices.push((q, self.lift(q, depth)?));
            }
        }
        Ok(LiftedPolyline {
            vertices,
            chord_bound_mm,
        })
    }
}

struct LeadNormal;

impl AxisPolicy for LeadNormal {
    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(
            Unit3::new(at.chart_normal.get() + 0.12 * at.feed_direction.get()).unwrap(),
            AxisFreedom::Exact,
        )
    }
}

struct Ring {
    meridian: f64,
    azimuth: [f64; 2],
}

struct RingSections {
    stock: Vec<[f64; 2]>,
    contact: Fibre,
}

fn ring_sections(
    chart: &dyn Chart,
    stock: &dyn StockView,
    contact: &LevelContact<'_>,
    policy: &dyn AxisPolicy,
    axis_ctx: &AxisCtx<'_>,
    depth: f64,
    ring: Ring,
) -> Result<RingSections, &'static str> {
    let stock = stock
        .material_intervals_on(chart, depth, ring.meridian, ring.azimuth, 0.01)
        .map_err(|_| "cone stock fibre query failed")?;
    let axis = |q: Point2, at: ChartPoint| {
        let tangent =
            Unit3::new(Vec3::new(-at.point.y, at.point.x, 0.0)).ok_or(GeomError::Degenerate {
                what: "cone ring tangent",
                value_mm: 0.0,
            })?;
        let point = PassPoint {
            guide: at.point,
            guide_parameter: (q.y - ring.azimuth[0]) * at.metric.vv.sqrt(),
            pass: PassInfo::cut(0, depth),
            previous_axis: None,
            tip: None,
            chart_point: Some(q),
            chart_normal: at.normal,
            feed_direction: tangent,
            contact_normal: None,
        };
        Ok(policy.axis(&point, axis_ctx).desired)
    };
    // LeadNormal co-rotates with the normal and feed tangent about Z.
    let axis_field = AxisField::Varying {
        axis: &axis,
        max_angular_rate: 1.0 / RADIUS,
    };
    let contact = contact
        .chart_fibre(
            chart,
            depth,
            axis_field,
            FibreDirection::Y,
            ring.meridian,
            ring.azimuth,
        )
        .map_err(|_| "cone retained-part fibre query failed")?;
    Ok(RingSections { stock, contact })
}

#[test]
fn stock_selects_a_certified_cone_ring_with_a_varying_axis() {
    let min = Point3::new(-3.0, -0.4, -1.0);
    let vertices = [-1.0, 0.0]
        .into_iter()
        .flat_map(|z| {
            [(-3.0, -0.4), (3.0, -0.4), (3.0, 0.4), (-3.0, 0.4)].map(|(x, y)| Point3::new(x, y, z))
        })
        .collect();
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 4],
        [1, 5, 4],
        [1, 2, 5],
        [2, 6, 5],
        [2, 3, 6],
        [3, 7, 6],
        [3, 0, 7],
        [0, 4, 7],
    ];
    let face = FaceId(1);
    let part = TriMesh::new(
        vertices,
        triangles,
        vec![face; 12],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&part);
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min,
            max: Point3::new(3.0, 0.4, 0.3),
        }),
        0.01,
    )
    .unwrap();
    let ball = Cutter::new(CutterShape::Ball { diameter: 1.0 }, 2.0).unwrap();
    let cutter = Cutter::new(CutterShape::Generic(ball.profile().clone()), 2.0).unwrap();
    let tolerance = ToleranceBudget::roughing();
    let contact = LevelContact::new(&bvh, &cutter, 0.0, &tolerance).unwrap();
    let axis_ctx = AxisCtx {
        cutter: &cutter,
        tolerance: &tolerance,
        env: None,
    };
    let ring = Ring {
        meridian: 0.25,
        azimuth: [-2.4, 2.4],
    };
    let sections = ring_sections(
        &ConeChart,
        &stock,
        &contact,
        &LeadNormal,
        &axis_ctx,
        0.0,
        ring,
    )
    .unwrap();

    let expected = RADIUS * (0.4_f64 / (RADIUS + 0.25 * RADIAL_RATE)).asin();
    assert_eq!(sections.stock.len(), 1);
    let [start, end] = sections.stock[0];
    assert!((start + expected).abs() <= 0.01 && (end - expected).abs() <= 0.01);
    assert!(
        sections.contact.blocked.is_empty(),
        "{:?}",
        sections.contact
    );
    assert!(
        sections.contact.unresolved.is_empty(),
        "{:?}",
        sections.contact
    );
}
