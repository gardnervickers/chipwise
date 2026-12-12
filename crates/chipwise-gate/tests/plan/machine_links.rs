//! Links planned through the gate chain against a real machine profile's
//! bodies (#248). A bar stands beside the right cradle cheek of
//! xyzac-table-table. Two rows at either end of the bar clear the cheek, but
//! the 32 mm holder on a low straight link between them would not.

use std::collections::BTreeMap;

use chipwise_camcheck::{Fixture, ToolDefinition};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{Between, ClearanceChoice, LinkOptions},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanError, Projection},
};
use chipwise_chain::{LowerInput, LowerTool, PlanInput, lower, plan_and_link};
use chipwise_geom::{Point3, Rigid, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{Clearance, Feed, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Holder, HolderSegment, Tool, ToolKind};

/// The cheek's inner face is at x = 46 in the body datum and the holder is
/// 32 mm across, so rows at x = 34 put the nose 4 mm into the
/// cheek's x band. The rows sit at y = +-35, well clear of its 19 mm width.
const ROW_X: [f64; 2] = [30.0, 34.0];
const ROW_Y: f64 = 35.0;
const ROW_Z: f64 = -1.0;

struct Rows;

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let row = |id, y: f64, xs: [f64; 2]| Pass::Poses {
            info: PassInfo::cut(id, ROW_Z),
            samples: xs
                .map(|x| PoseSample {
                    tip: Point3::new(x, y, ROW_Z),
                    axis: Unit3::Z,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(240.0),
                    contact: None,
                    tag: Default::default(),
                })
                .to_vec(),
        };
        Ok(vec![
            row(1, -ROW_Y, ROW_X),
            row(2, ROW_Y, [ROW_X[1], ROW_X[0]]),
        ])
    }
}

/// Plan the two rows and lower them. Returns the lowest tip height of the
/// transfer that crosses y = 0, between the rows.
fn crossing_height(machine: &str, setup: Setup) -> Result<f64, chipwise_chain::Failure> {
    let part = Fixture::box_from_bounds(
        "bar",
        Point3::new(27.0, -40.0, -10.0),
        Point3::new(37.0, 40.0, -2.0),
    )
    .unwrap();
    let stock = AnalyticStock::new(
        StockBlank::Box(chipwise_geom::Aabb3 {
            min: Point3::new(26.0, -42.0, -10.0),
            max: Point3::new(38.0, 42.0, 0.0),
        }),
        0.01,
    )
    .unwrap();
    let tool = ToolDefinition {
        definition: Tool {
            id: "cutter".into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(4.0),
                flute_length: Some(6.0),
                shank_diameter: Some(4.0),
                ..Geometry::default()
            },
            stickout: Some(10.0),
            ..Tool::default()
        },
        holder: Some(Holder {
            id: "holder".into(),
            name: "Holder".into(),
            segments: vec![HolderSegment {
                lower_diameter: 32.0,
                upper_diameter: 32.0,
                height: 30.0,
            }],
            gauge_length: None,
            spindle_taper: None,
        }),
        tool_number: 1,
    };
    let assembly = tool.assembly().unwrap();
    let model = profiles::named(machine).unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let operation = OpInput {
        op: OpId("rows".into()),
        tool: ToolId(tool.id().into()),
        chart: &chart,
        region: None,
        pattern: &Rows,
        policy: &Fixed(Unit3::Z),
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 240.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    // Staying low, the transfer is the lowest the machine allows.
    let links = LinkOptions {
        clearance: chipwise_camcore::link::ClearanceOptions {
            surface: ClearanceChoice::Explicit(Clearance::Plane {
                point: Point3::Z * 3.0,
                normal: Unit3::Z,
            }),
            ..Default::default()
        },
        transfers: chipwise_camcore::link::TransferOptions {
            between: Between::StayLow,
            ..Default::default()
        },
        ..Default::default()
    };
    let tolerance = ToleranceBudget::finishing();
    let plan = plan_and_link(
        &operation,
        PlanInput {
            part: &part.mesh,
            fixtures: &[],
            assembly: &assembly,
            machine: &model,
            setup: &setup,
            tolerance,
            stock: &stock,
            link_options: links,
            cancellation: Default::default(),
        },
        None,
    )
    .unwrap_or_else(|error| panic!("{machine} plan failed: {error:?}"));
    lower(LowerInput {
        paths: std::slice::from_ref(plan.path().as_ref()),
        machine: &model,
        setup: &setup,
        tolerance,
        scene: plan.scene(),
        stock: &stock,
        tools: &BTreeMap::from([(
            operation.tool.0.clone(),
            LowerTool {
                assembly: &assembly,
                axis_lever_mm: None,
            },
        )]),
    })?;
    Ok(crossing(plan.path()))
}

fn crossing(path: &Toolpath) -> f64 {
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind != MoveKind::Cut)
        .filter(|motion| {
            let (a, b) = (motion.curve.start(), motion.curve.end());
            a.y.min(b.y) < 0.0 && a.y.max(b.y) > 0.0
        })
        .map(|motion| motion.curve.start().z.min(motion.curve.end().z))
        .reduce(f64::min)
        .expect("a transfer between the rows")
}

#[test]
fn a_link_goes_over_the_cradle_cheek_it_would_hit() {
    // Without machine bodies the transfer is a minimum lift just over the
    // stock. On the cradle, the holder must pass over the cheek top (z 18):
    // its face is 10 mm above the tip.
    let open = crossing_height("xyz", Setup::default()).unwrap();
    assert!(open < 3.0, "{open}");
    let cradle = crossing_height("xyzac-table-table", Setup::default()).unwrap();
    assert!(cradle >= 8.0, "{cradle}");
}

#[test]
fn a_link_climbs_to_the_machine_safe_height_when_the_ladder_cannot_clear() {
    // With the work offset and gauge length known, Z travel (500 mm) caps
    // the tip at 40 mm above the work zero. The lowest rung of the retract
    // ladder still meets the cheek and the next one leaves travel, so the
    // only way over is the machine-safe height in between.
    let setup = Setup {
        work_offset: Some([0.0, 0.0, 360.0]),
        gauge_lengths: BTreeMap::from([("cutter".into(), 100.0)]),
        ..Setup::default()
    };
    // A full table sweep would park above the available travel. Keep
    // that rejection separate from the local transfer between rows.
    let failure = crossing_height("xyzac-table-table", setup.clone()).unwrap_err();
    let finding = failure.finding.unwrap();
    assert_eq!(finding.op.as_deref(), Some("rows"));
    assert_eq!(finding.code.as_str(), "lower.travel_exceeded");
    let cradle = crossing_height(
        "xyzac-table-table",
        Setup {
            start_joints: Some([ROW_X[0], -ROW_Y, 20.0, 0.0, 0.0, 0.0]),
            ..setup
        },
    )
    .unwrap();
    assert!((8.0..=40.0).contains(&cradle), "{cradle}");
}

#[test]
fn a_four_axis_link_lifts_the_holder_over_the_chuck_jaw() {
    // At A0 the jaw reaches X -106 and Z 35 in the table datum.
    // The connecting row sits at X -91. Its 16 mm holder radius
    // overlaps the jaw by 1 mm, so the tip must clear Z 35 - 10.
    let setup = Setup {
        table_from_work: Some([-125.0, 0.0, 0.0]),
        ..Setup::default()
    };
    let open = crossing_height("xyza-table", Setup::default()).unwrap();
    assert!(open < 3.0, "{open}");
    let jaw = crossing_height("xyza-table", setup).unwrap();
    assert!(jaw >= 25.0, "{jaw}");
}
