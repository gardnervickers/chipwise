#[path = "plan/access.rs"]
mod access;
#[path = "plan/barrel.rs"]
mod barrel;
#[path = "plan/blade.rs"]
mod blade;
#[path = "plan/cylinder.rs"]
mod cylinder;
#[path = "plan/lobe.rs"]
mod lobe;
#[path = "plan/lobe_finish.rs"]
mod lobe_finish;
#[path = "plan/machine_cuts.rs"]
mod machine_cuts;
#[path = "plan/machine_links.rs"]
mod machine_links;
#[path = "plan/plane.rs"]
mod plane;
#[path = "plan/rotary_finish.rs"]
mod rotary_finish;
#[path = "plan/rotary_rough.rs"]
mod rotary_rough;
#[path = "plan/ruled.rs"]
mod ruled;
#[path = "plan/spline.rs"]
mod spline;
#[path = "plan/swarf.rs"]
mod swarf;
#[path = "plan/wrapped.rs"]
mod wrapped;

use chipwise_camcheck::{Case, ToolDefinition, coupon};
use chipwise_camcore::{
    axis::AxisPolicy,
    chart::Chart,
    link::{EntryStyle, LinkOptions},
    pattern::Pattern,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Tool, ToolKind};

fn coupon_case(id: &str) -> Case {
    let mut case = coupon::cases()
        .into_iter()
        .find(|case| case.id == id)
        .unwrap();
    case.operations.clear();
    case.expectations.clear();
    case.cusp.clear();
    case.mutations.clear();
    case
}

fn operation<'a>(
    case: &Case,
    name: &str,
    chart: &'a dyn Chart,
    pattern: &'a dyn Pattern,
    policy: &'a dyn AxisPolicy,
) -> OpInput<'a> {
    OpInput {
        op: OpId(name.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern,
        policy,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.01,
        depth: -0.18,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 100.0,
            plunge: 80.0,
            ramp: 100.0,
            link: 120.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: 3.0,
        parameters: Default::default(),
    }
}

fn stock_entry() -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![
                EntryStyle::RampAlongPass {
                    ramp_angle: 35.0_f64.to_radians(),
                },
                EntryStyle::RampZigzag {
                    ramp_angle: 35.0_f64.to_radians(),
                },
                EntryStyle::FromOutsideStock { max_distance: 24.0 },
            ],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn tool(kind: ToolKind, diameter: f64, flute_length: f64) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: "gate-tool".into(),
            name: "Gate tool".into(),
            kind,
            geometry: Geometry {
                diameter: Some(diameter),
                shank_diameter: Some(diameter),
                flute_length: Some(flute_length),
                ..Geometry::default()
            },
            stickout: Some(flute_length + 1.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
}

fn cut_spans(path: &Toolpath) -> impl Iterator<Item = &Span> {
    path.spans.iter().filter(|span| match span {
        Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| motion.kind == MoveKind::Cut),
        Span::Simultaneous { samples, .. } => {
            samples.iter().any(|sample| sample.kind == MoveKind::Cut)
        }
        _ => false,
    })
}
