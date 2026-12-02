use std::f64::consts::TAU;

use chipwise_camcheck::{Fixture, coupon::rest};
use chipwise_camcore::chart::{Chart, CylinderChart, PlaneChart};
use chipwise_geom::{
    Aabb2, Aabb3, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Region2, Rigid, SurfaceHint,
    TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_stockview::{AnalyticStock, StockBlank};

use super::{ChartKind, Strategy};

const RADIUS: f64 = 2.0;
const HALF_LENGTH: f64 = 2.0;
const SKIN: f64 = 0.24;
pub(super) const CHANNEL_HALF_WIDTH: f64 = 1.2;

pub(super) struct Coupon {
    pub(super) chart: Box<dyn Chart>,
    pub(super) axis: Unit3,
    pub(super) part: TriMesh,
    pub(super) stock: AnalyticStock,
    pub(super) region: Region2,
    pub(super) rotation: DQuat,
}

impl Coupon {
    pub(super) fn new(strategy: Strategy, kind: ChartKind, tolerance: ToleranceBudget) -> Self {
        let rotation = match kind {
            ChartKind::Tilted => DQuat::from_rotation_x(18.0_f64.to_radians()),
            ChartKind::Plane | ChartKind::Cylinder => DQuat::IDENTITY,
        };
        let (chart, part, blank): (Box<dyn Chart>, _, _) = match kind {
            ChartKind::Cylinder => (
                Box::new(
                    CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Z)
                        .unwrap()
                        .with_domain(Aabb2 {
                            min: Point2::new(-HALF_LENGTH, -0.9),
                            max: Point2::new(HALF_LENGTH, 0.9),
                        })
                        .unwrap(),
                ),
                cylinder(HALF_LENGTH, RADIUS),
                StockBlank::Cylinder {
                    start: -HALF_LENGTH * Vec3::X,
                    end: HALF_LENGTH * Vec3::X,
                    radius: RADIUS + SKIN,
                },
            ),
            ChartKind::Plane | ChartKind::Tilted => {
                let min = Point3::new(-HALF_LENGTH, -1.5, -0.8);
                let max = Point3::new(HALF_LENGTH, 1.5, 0.0);
                let part = match strategy {
                    Strategy::Chamfer => super::prismatic::chamfer_part(min, max),
                    Strategy::Floor => puck(),
                    Strategy::Rest | Strategy::RestRough | Strategy::Pencil => channel(),
                    _ => Fixture::box_from_bounds("plate", min, max).unwrap().mesh,
                };
                let chart = PlaneChart::new(
                    Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap(),
                );
                let mount = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
                let bounds = part.bounds();
                let part = part.transformed::<chipwise_geom::Part>(&mount).unwrap();
                let stock_top = match strategy {
                    Strategy::Wall => Point3::new(bounds.max.x, bounds.max.y + 0.1, 0.0),
                    Strategy::Chamfer => bounds.max,
                    Strategy::Swarf => Point3::new(bounds.max.x, bounds.max.y + 0.12, SKIN),
                    _ => Point3::new(bounds.max.x, bounds.max.y, SKIN),
                };
                let stock_bottom = match strategy {
                    Strategy::Wall => bounds.min - 0.1 * Vec3::Y,
                    _ => bounds.min,
                };
                let blank = if strategy == Strategy::Floor {
                    StockBlank::Cylinder {
                        start: rotation * Vec3::new(0.0, 0.0, -0.8),
                        end: rotation * Vec3::Z * SKIN,
                        radius: 1.5,
                    }
                } else {
                    StockBlank::Box(rotated_bounds(stock_bottom, stock_top, rotation))
                };
                (Box::new(chart), part, blank)
            }
        };
        let axis = chart.lift(Point2::ZERO, 0.0).unwrap().normal;
        let region = Region2::rectangle(Point2::new(-1.2, -0.9), Point2::new(1.2, 0.9)).unwrap();
        let stock = AnalyticStock::new(blank, tolerance.total()).unwrap();
        Self {
            chart,
            axis,
            part,
            stock,
            region,
            rotation,
        }
    }
}

fn channel() -> TriMesh {
    let original = rest::channel(0.0).unwrap();
    let scale = CHANNEL_HALF_WIDTH / 3.0;
    TriMesh::new(
        original
            .vertices()
            .iter()
            .map(|&point| point * scale)
            .collect(),
        original.triangles().to_vec(),
        original.face_of().to_vec(),
        original.faces().to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn puck() -> TriMesh {
    let mount = Rigid::<chipwise_geom::Part, chipwise_geom::Part>::from_rotation_translation(
        DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2),
        -0.4 * Vec3::Z,
    )
    .unwrap();
    cylinder(0.4, 1.5).transformed(&mount).unwrap()
}

fn rotated_bounds(min: Point3, max: Point3, rotation: DQuat) -> Aabb3 {
    let mut bounds = Aabb3::empty();
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                bounds.include_point(rotation * Point3::new(x, y, z));
            }
        }
    }
    bounds
}

fn cylinder(half_length: f64, radius: f64) -> TriMesh {
    const SIDES: u32 = 48;
    let mut vertices = vec![-half_length * Vec3::X, half_length * Vec3::X];
    let (mut triangles, mut face_of) = (Vec::new(), Vec::new());
    let side = FaceId(0);
    let west = FaceId(1);
    let east = FaceId(2);
    for index in 0..SIDES {
        let angle = TAU * f64::from(index) / f64::from(SIDES);
        let radial = radius * (Vec3::Z * angle.cos() - Vec3::Y * angle.sin());
        vertices.extend([vertices[0] + radial, vertices[1] + radial]);
        let a = 2 + 2 * index;
        let b = 2 + 2 * ((index + 1) % SIDES);
        triangles.extend([
            [a, b, b + 1],
            [a, b + 1, a + 1],
            [0, b, a],
            [1, a + 1, b + 1],
        ]);
        face_of.extend([side, side, west, east]);
    }
    let faces = vec![
        FaceInfo {
            id: side,
            hint: SurfaceHint::Cylinder {
                axis_point: Point3::ZERO,
                axis: Unit3::X,
                radius_mm: radius,
            },
        },
        FaceInfo {
            id: west,
            hint: SurfaceHint::Plane {
                normal: Unit3::new(Vec3::NEG_X).unwrap(),
                offset_mm: half_length,
            },
        },
        FaceInfo {
            id: east,
            hint: SurfaceHint::Plane {
                normal: Unit3::X,
                offset_mm: half_length,
            },
        },
    ];
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}
