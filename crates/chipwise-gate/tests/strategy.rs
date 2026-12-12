#[path = "strategy/clearing.rs"]
mod clearing;
#[path = "strategy/contour.rs"]
mod contour;

use chipwise_camcheck::{Case, Fixture, ToolDefinition};
use chipwise_camcore::{
    axis::Fixed,
    chart::{Chart, PlaneChart},
    link::{EntryStyle, LinkOptions},
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{FaceId, Point3, Rigid, Vec3, glam::DQuat};
use chipwise_kinematics::Setup;
use chipwise_toolpath::{OpId, ToolId};
use chipwise_tools::{Geometry, Tool, ToolKind};

const SPACING: f64 = 0.04;

fn plate(id: &str, stock_top: f64, kind: ToolKind, diameter: f64) -> Case {
    let min = Point3::new(-1.3, -0.75, -0.65);
    let top = Point3::new(1.3, 0.75, 0.0);
    let part = Fixture::box_from_bounds("plate", min, top).unwrap().mesh;
    let mut case = Case::from_mesh(
        id,
        "Strategy test plate",
        part,
        StockShape::Box {
            min: min.to_array(),
            max: Point3::new(top.x, top.y, stock_top).to_array(),
        },
    );
    case.face_sets.insert("top".into(), [FaceId(1)].into());
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: "cutter".into(),
            kind,
            geometry: Geometry {
                diameter: Some(diameter),
                flute_length: Some(3.0),
                shank_diameter: Some(diameter),
                ..Geometry::default()
            },
            stickout: Some(4.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    });
    case
}

fn plane() -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap())
}

fn operation<'a>(
    id: &str,
    chart: &'a dyn Chart,
    pattern: &'a dyn Pattern,
    policy: &'a Fixed,
    allowance: f64,
) -> OpInput<'a> {
    OpInput {
        op: OpId(id.into()),
        tool: ToolId("cutter".into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance,
        depth: -0.5,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 240.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    }
}

fn verify(case: &Case, operation: &OpInput<'_>, machine: &str) -> Result<GateRun, String> {
    GateRun::verify_twice(&Slice {
        preparation: &[],
        case,
        operation,
        machine,
        dialect: "iso-tcp",
        setup: Setup::default(),
        target_faces: &["top".to_owned()],
        spacing_mm: SPACING,
        link_options: link_options(),
        assembly: None,
    })
}

fn link_options() -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![EntryStyle::FromOutsideStock { max_distance: 5.0 }],
            ..Default::default()
        },
        ..Default::default()
    }
}
