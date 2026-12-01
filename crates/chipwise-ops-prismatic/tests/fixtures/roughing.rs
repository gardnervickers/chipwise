use std::f64::consts::TAU;

use chipwise_camcheck::{Case, ToolDefinition};
use chipwise_geom::{
    Aabb3, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, SurfaceHint, TriMesh,
};
use chipwise_sim::stock::StockShape;
use chipwise_stockview::StockBlank;
use chipwise_tools::{Geometry, Tool, ToolKind};

pub const STOCK_RADIUS: f64 = 10.0;
pub const PART_RADIUS: f64 = 9.4;
pub const POCKET_RADIUS: f64 = 7.5;
pub const ISLAND_RADIUS: f64 = 2.4;
pub const BOTTOM: f64 = -2.5;
pub const FLOOR: f64 = -1.75;
pub const TOP: f64 = 0.0;
pub const DEEP_FLOOR: f64 = -9.0;
pub const DEEP_STOCK_TOP: f64 = 0.65;
const SECTORS: usize = 96;
const POCKET_FLOOR: FaceId = FaceId(5);
const OUTSIDE_FLOOR: FaceId = FaceId(1);
const WALLS: [FaceId; 3] = [FaceId(2), FaceId(4), FaceId(6)];

/// A solid of revolution with a full annular pocket around an island and a
/// thin outside band open to air. The revolved profile closes on its axis.
pub fn annulus(center: Point2) -> Case {
    annulus_at_depth(center, FLOOR, BOTTOM, TOP, 3.5, 5.0)
}

pub fn deep_annulus() -> Case {
    annulus_at_depth(Point2::ZERO, DEEP_FLOOR, -10.0, DEEP_STOCK_TOP, 11.0, 14.0)
}

fn annulus_at_depth(
    center: Point2,
    floor: f64,
    bottom: f64,
    stock_top: f64,
    flute_length: f64,
    stickout: f64,
) -> Case {
    let profile = [
        (0.0, bottom),
        (STOCK_RADIUS, bottom),
        (STOCK_RADIUS, floor),
        (PART_RADIUS, floor),
        (PART_RADIUS, TOP),
        (POCKET_RADIUS, TOP),
        (POCKET_RADIUS, floor),
        (ISLAND_RADIUS, floor),
        (ISLAND_RADIUS, TOP),
        (0.0, TOP),
    ];
    let faces = [
        FaceId(0),
        FaceId(0),
        OUTSIDE_FLOOR,
        WALLS[0],
        FaceId(3),
        WALLS[1],
        POCKET_FLOOR,
        WALLS[2],
        FaceId(3),
    ];
    let at = |(radius, depth): (f64, f64), sector: usize| {
        let angle = TAU * (sector % SECTORS) as f64 / SECTORS as f64;
        let (sin, cos) = angle.sin_cos();
        (center + radius * Point2::new(cos, sin)).extend(depth)
    };
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut ids = Vec::new();
    for (edge, face) in profile.windows(2).zip(faces) {
        for sector in 0..SECTORS {
            let [a, b, c, d] = [
                at(edge[0], sector),
                at(edge[0], sector + 1),
                at(edge[1], sector + 1),
                at(edge[1], sector),
            ];
            for tri in [[a, b, c], [a, c, d]] {
                let first = vertices.len() as u32;
                vertices.extend(tri);
                triangles.push([first, first + 1, first + 2]);
                ids.push(face);
            }
        }
    }
    let mesh = TriMesh::new(
        vertices,
        triangles,
        ids,
        (0..7)
            .map(|id| FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Freeform,
            })
            .collect(),
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: Some(1e-9),
        },
    )
    .unwrap();
    assert!(mesh.is_closed());
    let mut case = Case::from_mesh(
        "coupon/roughing-annulus/flat3",
        "Open outside band and annular pocket around an island",
        mesh,
        StockShape::Cylinder {
            start: center.extend(bottom).to_array(),
            end: center.extend(stock_top).to_array(),
            radius: STOCK_RADIUS,
        },
    );
    case.tolerance_mm = super::TOL;
    case.face_sets
        .insert("pocket-floor".into(), [POCKET_FLOOR].into());
    case.face_sets
        .insert("outside-floor".into(), [OUTSIDE_FLOOR].into());
    case.face_sets.insert("walls".into(), WALLS.into());
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: "flat3".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(2.0 * super::RADIUS),
                shank_diameter: Some(2.0 * super::RADIUS),
                flute_length: Some(flute_length),
                ..Default::default()
            },
            stickout: Some(stickout),
            ..Default::default()
        },
        holder: None,
        tool_number: 1,
    });
    case
}

pub fn blank(stock: StockShape) -> StockBlank {
    match stock {
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: Point3::from_array(start),
            end: Point3::from_array(end),
            radius,
        },
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
    }
}

pub fn mesh_sagitta(radius: f64) -> f64 {
    radius * (1.0 - (TAU / (2 * SECTORS) as f64).cos())
}
