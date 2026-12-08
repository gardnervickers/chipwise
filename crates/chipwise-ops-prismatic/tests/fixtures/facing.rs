use chipwise_camcheck::{Case, Fixture, ToolDefinition};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Aabb3, FaceId, Point3};
use chipwise_stockview::StockBlank;
use chipwise_tools::{Geometry, Tool, ToolKind};

pub const MIN: Point3 = Point3::new(-1.5, -1.2, -0.65);
pub const MAX: Point3 = Point3::new(1.5, 1.2, 0.0);
pub const TOP: f64 = 0.81;

pub fn plate() -> Case {
    let part = Fixture::box_from_bounds("plate", MIN, MAX).unwrap().mesh;
    let mut case = Case::from_mesh(
        "coupon/facing/block",
        "Facing block",
        part,
        StockShape::Box {
            min: MIN.to_array(),
            max: [MAX.x, MAX.y, TOP],
        },
    );
    case.tolerance_mm = super::TOL;
    case.face_sets.insert("top".into(), [FaceId(1)].into());
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: "flat1".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(2.0 * super::RADIUS),
                shank_diameter: Some(2.0 * super::RADIUS),
                flute_length: Some(3.0),
                ..Default::default()
            },
            stickout: Some(4.0),
            ..Default::default()
        },
        holder: None,
        tool_number: 1,
    });
    case
}

pub fn blank(stock: StockShape) -> StockBlank {
    match stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    }
}
