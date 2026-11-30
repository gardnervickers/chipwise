use std::sync::Arc;

use chipwise_camcore::pipeline::{PlanErrorKind, plan_levels};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

fn stock() -> Arc<dyn StockView> {
    Arc::new(
        DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-3.0, -3.0, 0.0),
                max: Point3::new(3.0, 3.0, 3.0),
            }),
            DexelSettings {
                spacing: Some(0.2),
                finish_tolerance: 0.01,
            },
        )
        .unwrap(),
    )
}

fn path(depth: f64) -> Toolpath {
    Toolpath {
        op: OpId(format!("Cut at {depth}")),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(-1.0, 0.0, depth), Point3::new(1.0, 0.0, depth))
                    .unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    }
}

#[test]
fn each_level_plans_against_the_previous_committed_stock() {
    let initial = stock();
    let upper = Point3::new(0.0, 0.0, 2.5);
    let lower = Point3::new(0.0, 0.0, 1.5);
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.5 }, 4.0).unwrap();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 6.0,
            shank_diameter: 1.5,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(ToolId("flat".into()), assembly);

    let result = plan_levels(
        [(2.0, true), (1.0, false)],
        initial.clone(),
        &tools,
        CommitOptions::default(),
        |(depth, upper_is_present), current| {
            assert_eq!(current.occupied(upper).unwrap().inside, upper_is_present);
            assert!(current.occupied(lower).unwrap().inside);
            Ok(path(depth))
        },
    )
    .unwrap();

    assert_eq!(
        result
            .paths
            .iter()
            .map(|path| &path.op.0)
            .collect::<Vec<_>>(),
        ["Cut at 2", "Cut at 1"]
    );
    assert_eq!(result.stock.last_commit().unwrap().op, result.paths[1].op);
    assert!(!result.stock.occupied(upper).unwrap().inside);
    assert!(!result.stock.occupied(lower).unwrap().inside);
    assert!(initial.occupied(upper).unwrap().inside);
    assert!(initial.occupied(lower).unwrap().inside);
}

#[test]
fn a_failed_commit_stops_the_sequence() {
    let mut planned = Vec::new();
    let result = plan_levels(
        [2.0, 1.0],
        stock(),
        &ToolTable::new(),
        CommitOptions::default(),
        |depth, _| {
            planned.push(depth);
            Ok(path(depth))
        },
    );

    let failure = result.err().expect("commit must find the missing tool");
    assert_eq!(planned, [2.0]);
    assert_eq!(failure.op.0, "Cut at 2");
    assert_eq!(failure.kind, PlanErrorKind::CollisionUnresolved);
    assert!(failure.message.contains("No assembly for tool flat"));
}
