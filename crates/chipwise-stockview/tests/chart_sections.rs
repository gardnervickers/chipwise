use std::f64::consts::TAU;
use std::sync::Arc;

use chipwise_geom::{
    Aabb2, Aabb3, ChartGeometry, ChartPoint, GeomError, Metric2, Point2, Point3, PointIn, Rigid,
    StandardChart, Unit3, UnitIn, Vec2, Vec3, glam::DQuat,
};
use chipwise_stockview::{AnalyticStock, Bitmap, CylinderChart, StockBlank, StockView, measure};

#[derive(Clone, Copy)]
struct Chart {
    geometry: StandardChart,
    report_standard: bool,
}

impl Chart {
    fn hidden(self) -> Self {
        Self {
            report_standard: false,
            ..self
        }
    }
}

impl ChartGeometry for Chart {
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
                let offset = point - origin;
                let angle = offset
                    .dot(circumferential.get())
                    .atan2(offset.dot(radial.get()));
                Point2::new(offset.dot(axis.get()), radius * angle.rem_euclid(TAU))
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
                let (sin, cos) = (q.y.rem_euclid(radius * TAU) / radius).sin_cos();
                let normal = Unit3::new(radial.get() * cos + circumferential.get() * sin).unwrap();
                ChartPoint {
                    point: origin + axis.get() * q.x + (radius + depth) * normal.get(),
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
            StandardChart::Cylinder { radius, .. } => Some(Vec2::new(0.0, radius * TAU)),
        }
    }

    fn standard(&self) -> Option<StandardChart> {
        self.report_standard.then_some(self.geometry)
    }
}

fn analytic_box(min: Point3, max: Point3) -> AnalyticStock {
    AnalyticStock::new(StockBlank::Box(Aabb3 { min, max }), 0.01).unwrap()
}

fn domain(min: [f64; 2], max: [f64; 2]) -> Aabb2 {
    Aabb2 {
        min: Point2::from_array(min),
        max: Point2::from_array(max),
    }
}

fn assert_fibre_matches_raster(
    stock: &dyn StockView,
    chart: &Chart,
    depth: f64,
    bitmap: &Bitmap,
    pitch: f64,
) {
    assert!(bitmap.material.iter().any(|&inside| inside));
    assert!(bitmap.material.iter().any(|&inside| !inside));
    let domain = bitmap.grid.domain();
    let [cols, rows] = bitmap.grid.dimensions();
    for col in 0..cols {
        let fixed = bitmap.grid.center(col, 0).unwrap().x;
        let intervals = stock
            .material_intervals_on(chart, depth, fixed, [domain.min.y, domain.max.y], pitch)
            .unwrap();
        for row in 0..rows {
            let y = bitmap.grid.center(col, row).unwrap().y;
            assert_eq!(
                intervals.iter().any(|&[low, high]| low <= y && y <= high),
                bitmap.at(col, row).unwrap(),
                "column {col}, row {row}"
            );
        }
    }
}

#[test]
fn chart_plane_matches_native_offset_raster_and_fibres() {
    let stock = analytic_box(
        Point3::new(-1.13, -0.83, -0.42),
        Point3::new(1.33, 0.71, 0.57),
    );
    let frame = Rigid::from_rotation_translation(
        DQuat::from_rotation_x(0.41),
        Point3::new(-0.25, 0.13, -0.06),
    )
    .unwrap();
    let chart = Chart {
        geometry: StandardChart::Plane(frame),
        report_standard: true,
    };
    let depth = 0.37;
    let level = Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::Z * depth)
        .unwrap()
        .then(frame);
    let domain = domain([-1.87, -1.78], [1.66, 1.12]);
    let pitch = 0.19;
    let native = measure::section_raster(&stock, &level, domain, pitch).unwrap();

    let reported = measure::section_on(&stock, &chart, depth, domain, pitch).unwrap();
    assert!(Arc::ptr_eq(&native, &reported));
    let hidden = chart.hidden();
    let generic = measure::section_on(&stock, &hidden, depth, domain, pitch).unwrap();
    assert_eq!(native, generic);
    assert_fibre_matches_raster(&stock, &hidden, depth, &native, pitch);
}

#[test]
fn chart_cylinder_matches_native_raster_and_unwrapped_fibres() {
    let stock = analytic_box(
        Point3::new(-0.67, 0.3, -0.73),
        Point3::new(0.81, 3.25, 0.73),
    );
    let radius = 2.0;
    let chart = Chart {
        geometry: StandardChart::Cylinder {
            origin: Point3::ZERO,
            axis: Unit3::X,
            radius,
            radial: Unit3::Y,
            circumferential: Unit3::Z,
        },
        report_standard: true,
    };
    let shell = CylinderChart::new(Point3::ZERO, Unit3::X, Vec3::Y, radius).unwrap();
    let pitch = 0.16;
    let canonical = domain([-1.1, 0.0], [1.1, shell.period()]);
    let native = measure::cylinder_section_raster(&stock, &shell, [-1.1, 1.1], pitch).unwrap();
    let reported = measure::section_on(&stock, &chart, 0.0, canonical, pitch).unwrap();
    assert!(Arc::ptr_eq(&native, &reported));
    let hidden = chart.hidden();
    let generic = measure::section_on(&stock, &hidden, 0.0, canonical, pitch).unwrap();
    assert_eq!(native, generic);
    assert_fibre_matches_raster(&stock, &hidden, 0.0, &native, pitch);

    let offset = 0.6;
    let offset_bitmap = measure::section_on(&stock, &chart, offset, canonical, pitch).unwrap();
    assert_eq!(offset_bitmap.grid, native.grid);
    assert!(offset_bitmap.periodic_rows);
    let clipped = domain([-0.53, -1.23], [0.54, 1.46]);
    let reported = measure::section_on(&stock, &chart, offset, clipped, pitch).unwrap();
    let generic = measure::section_on(&stock, &hidden, offset, clipped, pitch).unwrap();
    assert_eq!(reported, generic);
    assert!(!generic.periodic_rows);
    assert_fibre_matches_raster(&stock, &hidden, offset, &reported, pitch);
    let intervals = stock
        .material_intervals_on(&hidden, offset, 0.0, [-1.23, 1.46], pitch)
        .unwrap();
    assert_eq!(intervals.len(), 1);
    let crossing = radius * (0.73 / (radius + offset)).asin();
    assert!((intervals[0][0] + crossing).abs() < pitch);
    assert!((intervals[0][1] - crossing).abs() < pitch);
}
