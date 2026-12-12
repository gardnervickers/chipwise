use std::f64::consts::TAU;

use chipwise_camcheck::{Fixture, coupon::rest};
use chipwise_camcore::chart::{Chart, CylinderChart, PlaneChart};
use chipwise_geom::{
    Aabb2, Aabb3, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Region2, Rigid, SurfaceHint,
    TriMesh, Unit3, Vec3,
    glam::{DMat3, DQuat},
    tolerance::ToleranceBudget,
};
use chipwise_stockview::{AnalyticStock, StockBlank};

use super::{ChartKind, Strategy, prismatic::slot};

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

/// How the stock blank's points are turned into the part frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blank {
    /// Exact under a signed axis permutation, see `turn`.
    Exact,
    /// The plain quaternion product, which rounds by ulps even under a
    /// signed axis permutation.
    Rounded,
}

impl Coupon {
    pub(super) fn new(strategy: Strategy, kind: ChartKind, tolerance: ToleranceBudget) -> Self {
        let rotation = match kind {
            ChartKind::Tilted => DQuat::from_rotation_x(18.0_f64.to_radians()),
            ChartKind::Plane => DQuat::IDENTITY,
            ChartKind::Cylinder => return Self::cylindrical(tolerance),
        };
        Self::planar(
            strategy,
            planar_part(strategy),
            tolerance,
            rotation,
            Blank::Exact,
        )
    }

    /// The Plane coupon with its part frame turned by `turn`, a proper
    /// rotation that maps each part axis onto a signed part axis, such as a
    /// 120 degree cyclic permutation. `Blank::Exact` keeps the stock box exact.
    pub(super) fn plane_permuted(
        strategy: Strategy,
        tolerance: ToleranceBudget,
        turn: DQuat,
        blank: Blank,
    ) -> Self {
        assert!(
            signed_permutation(turn).is_some(),
            "{turn:?} is not a signed axis permutation"
        );
        Self::planar(strategy, planar_part(strategy), tolerance, turn, blank)
    }

    /// A planar coupon on `part`, drawn in the chart frame and mounted with
    /// the chart by `rotation`, its stock grown from the part's bounds as
    /// `strategy` needs.
    pub(super) fn planar(
        strategy: Strategy,
        part: TriMesh,
        tolerance: ToleranceBudget,
        rotation: DQuat,
        turn: Blank,
    ) -> Self {
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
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
                start: turn.apply(rotation, Vec3::new(0.0, 0.0, -0.8)),
                end: turn.apply(rotation, Vec3::Z * SKIN),
                radius: 1.5,
            }
        } else {
            StockBlank::Box(rotated_bounds(stock_bottom, stock_top, rotation, turn))
        };
        Self::assemble(Box::new(chart), part, blank, tolerance, rotation)
    }

    fn cylindrical(tolerance: ToleranceBudget) -> Self {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, RADIUS, Unit3::Z)
            .unwrap()
            .with_domain(Aabb2 {
                min: Point2::new(-HALF_LENGTH, -0.9),
                max: Point2::new(HALF_LENGTH, 0.9),
            })
            .unwrap();
        let blank = StockBlank::Cylinder {
            start: -HALF_LENGTH * Vec3::X,
            end: HALF_LENGTH * Vec3::X,
            radius: RADIUS + SKIN,
        };
        Self::assemble(
            Box::new(chart),
            cylinder(HALF_LENGTH, RADIUS),
            blank,
            tolerance,
            DQuat::IDENTITY,
        )
    }

    fn assemble(
        chart: Box<dyn Chart>,
        part: TriMesh,
        blank: StockBlank,
        tolerance: ToleranceBudget,
        rotation: DQuat,
    ) -> Self {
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

/// The part each strategy is probed on in a planar chart.
fn planar_part(strategy: Strategy) -> TriMesh {
    let min = Point3::new(-HALF_LENGTH, -1.5, -0.8);
    let max = Point3::new(HALF_LENGTH, 1.5, 0.0);
    match strategy {
        Strategy::Chamfer => super::prismatic::chamfer_part(min, max),
        Strategy::Floor => puck(),
        Strategy::Rest | Strategy::RestRough | Strategy::Pencil => channel(),
        Strategy::Slot => slot::part(slot::MATRIX),
        Strategy::SteepShallow => super::steep_shallow::mesa(min, max),
        _ => Fixture::box_from_bounds("plate", min, max).unwrap().mesh,
    }
}

fn channel() -> TriMesh {
    scaled(&rest::channel(0.0).unwrap(), CHANNEL_HALF_WIDTH / 3.0)
}

/// `original` scaled about the part origin, keeping its faces.
pub(super) fn scaled(original: &TriMesh, scale: f64) -> TriMesh {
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

fn rotated_bounds(min: Point3, max: Point3, rotation: DQuat, turn: Blank) -> Aabb3 {
    let mut bounds = Aabb3::empty();
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                bounds.include_point(turn.apply(rotation, Point3::new(x, y, z)));
            }
        }
    }
    bounds
}

impl Blank {
    fn apply(self, rotation: DQuat, point: Vec3) -> Vec3 {
        match self {
            Self::Exact => turn(rotation, point),
            Self::Rounded => rotation * point,
        }
    }
}

/// `rotation` applied to `point`, exactly when it is a signed axis
/// permutation: the quaternion product rounds even then, moving the blank.
fn turn(rotation: DQuat, point: Vec3) -> Vec3 {
    signed_permutation(rotation).map_or(rotation * point, |exact| exact * point)
}

/// The exact matrix of `rotation` when it maps each axis onto a signed axis.
fn signed_permutation(rotation: DQuat) -> Option<DMat3> {
    let matrix = DMat3::from_quat(rotation);
    let exact = DMat3::from_cols_array(&matrix.to_cols_array().map(f64::round));
    let unit_columns = [exact.x_axis, exact.y_axis, exact.z_axis]
        .iter()
        .all(|column| column.length_squared() == 1.0);
    (unit_columns && exact.determinant() == 1.0 && matrix.abs_diff_eq(exact, 1e-12))
        .then_some(exact)
}

#[test]
fn signed_permutations_keep_stock_extrema_exact() {
    // Non-dyadic and asymmetric, so any roundoff or misplaced sign shows.
    let (min, max) = (Point3::new(-0.3, -1.7, 0.1), Point3::new(2.9, 0.7, 1.3));
    let cyclic = DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5);
    let cases = [
        (
            cyclic,
            Point3::new(0.1, -0.3, -1.7),
            Point3::new(1.3, 2.9, 0.7),
        ),
        (
            cyclic.conjugate(),
            Point3::new(-1.7, 0.1, -0.3),
            Point3::new(0.7, 1.3, 2.9),
        ),
        // A quarter turn about Y, whose quaternion is irrational: x' = -z, z' = x.
        (
            DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2),
            Point3::new(-1.3, -1.7, -0.3),
            Point3::new(-0.1, 0.7, 2.9),
        ),
    ];
    for (rotation, expected_min, expected_max) in cases {
        let bounds = rotated_bounds(min, max, rotation, Blank::Exact);
        assert_eq!(
            (bounds.min, bounds.max),
            (expected_min, expected_max),
            "{rotation:?}"
        );
    }
    assert_eq!(
        turn(cases[2].0, Vec3::new(0.0, 0.0, -0.8)),
        Vec3::new(0.8, 0.0, 0.0)
    );
    assert!(signed_permutation(DQuat::from_rotation_x(18.0_f64.to_radians())).is_none());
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
