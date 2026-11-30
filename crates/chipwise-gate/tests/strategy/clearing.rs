use std::error::Error;

use chipwise_camcheck::Case;
use chipwise_camcore::{
    axis::{Admissible, Fixed},
    chart::PlaneChart,
    link::StockViewAdapter,
    pattern::{LineDirection, ParallelLines, Pass, Pattern, PatternCtx},
    pipeline::{self, CancellationToken, PlanEnv, PlanError, PlanErrorKind, Stage, StockSource},
};
use chipwise_contact::ClearanceScene;
use chipwise_geom::{Aabb3, Bvh, Point2, Point3, Region2, Unit3, tolerance::ToleranceBudget};
use chipwise_sim::stock::StockShape;
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_tools::ToolKind;

use super::{SPACING, operation, plane, plate, verify};

const UPPER_LEVEL: f64 = 0.30;
const H4: &str = "blocked on H4: PatternCtx::stock exposes StockSource::clearance_vertices only, and StockViewAdapter does not expose the committed StockView";

fn clearing_rows() -> ParallelLines {
    ParallelLines {
        angle: 0.0,
        stepover: 0.45,
        direction: LineDirection::OneWay,
        extend: 0.25,
    }
}

fn clearing_region() -> Region2 {
    Region2::rectangle(Point2::new(-1.30, -0.75), Point2::new(1.30, 0.75)).unwrap()
}

const LEVEL_ONE_REMOVED: Point3 = Point3::new(0.0, 0.0, 0.46);
const LEVEL_TWO_MATERIAL: Point3 = Point3::new(0.0, 0.0, 0.15);

fn commit_first_level(case: &Case, chart: &PlaneChart, axis: &Fixed) -> DexelStock {
    let raster = clearing_rows();
    let region = clearing_region();
    let mut op = operation("clear-level-one", chart, &raster, axis, UPPER_LEVEL);
    op.region = Some(&region);
    let report = verify(case, &op, "xyz").unwrap();
    let path = report.canonical.as_ref().unwrap();
    let StockShape::Box { min, max } = case.stock else {
        unreachable!("clearing plate uses a box blank");
    };
    let blank = DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
        DexelSettings {
            spacing: Some(SPACING),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(op.tool.clone(), case.tools[0].assembly().unwrap());
    let next = blank
        .commit(path, &tools, CommitOptions::default())
        .unwrap();
    let record = next.last_commit().unwrap();
    assert_eq!(record.op, op.op);
    assert!(record.removed_mm3 > 0.0);
    assert!(record.collisions.is_empty());
    assert!(blank.occupied(LEVEL_ONE_REMOVED).unwrap().inside);
    assert!(!next.occupied(LEVEL_ONE_REMOVED).unwrap().inside);
    assert!(next.occupied(LEVEL_TWO_MATERIAL).unwrap().inside);
    let clearance_hull = |stock: &dyn StockView| {
        StockViewAdapter::new(stock)
            .unwrap()
            .clearance_vertices()
            .to_vec()
    };
    let before = clearance_hull(&blank);
    let after = clearance_hull(&next);
    assert_eq!(before.len(), after.len());
    assert!(before.iter().zip(after).all(|(a, b)| a.distance(b) < 1e-6));
    next
}

#[test]
fn first_clearing_level_commits_a_new_stock_snapshot() {
    let case = plate("gate/two-level-clearing", 0.60, ToolKind::FlatEndmill, 1.2);
    commit_first_level(&case, &plane(), &Fixed(Unit3::Z));
}

struct ClearRemaining;

impl Pattern for ClearRemaining {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let stock = pattern_stock(ctx)?;
        let occupied = |point| {
            stock
                .occupied(point)
                .map(|occupancy| occupancy.inside)
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        Some(point),
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })
        };
        if occupied(LEVEL_ONE_REMOVED)? {
            return Err(PlanError::new(
                ctx.op,
                Stage::Pattern,
                Some(LEVEL_ONE_REMOVED),
                PlanErrorKind::InvalidInput,
                "Level two received stock from before the level-one cut",
            ));
        }
        if occupied(LEVEL_TWO_MATERIAL)? {
            clearing_rows().generate(ctx)
        } else {
            Ok(Vec::new())
        }
    }
}

fn pattern_stock<'a>(ctx: &'a PatternCtx<'_>) -> Result<&'a dyn StockView, PlanError> {
    // H4 adapter. This needs the actual read-only snapshot that supplied the
    // clearance hull, because two different snapshots can have the same hull.
    let reason = if ctx.stock.is_some() {
        H4
    } else {
        "Level two requires an incoming stock snapshot"
    };
    Err(PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        reason,
    ))
}

#[test]
#[ignore = "blocked on H4: PatternCtx::stock is a StockSource clearance hull and exposes neither StockView::occupied nor the prior commit"]
fn second_clearing_level_reads_the_first_levels_committed_stock() -> Result<(), Box<dyn Error>> {
    let case = plate("gate/two-level-clearing", 0.60, ToolKind::FlatEndmill, 1.2);
    let chart = plane();
    let axis = Fixed(Unit3::Z);
    let next = commit_first_level(&case, &chart, &axis);
    let region = clearing_region();
    let mut op = operation("clear-level-two", &chart, &ClearRemaining, &axis, 0.0);
    op.region = Some(&region);
    let mut stock = StockViewAdapter::new(&next)?;
    let part_bvh = Bvh::new(&case.part);
    let mut scene = ClearanceScene::new();
    scene.add_part("part", &case.part, 0.0, op.allowance)?;
    let assembly = case.tools[0].assembly()?;
    let env = PlanEnv {
        part: &case.part,
        part_bvh: &part_bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &Admissible::Single(axis.0),
        tolerance: ToleranceBudget::roughing(),
        stock: Some(&mut stock),
        cancellation: CancellationToken::default(),
        progress: None,
    };
    let resolved = pipeline::resolve(&op, &env)?;
    assert!(!resolved.passes.is_empty());
    Ok(())
}
