use std::error::Error;

use chipwise_camcheck::Case;
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    pattern::{LineDirection, ParallelLines, Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_chain::{PlanInput, plan_and_link, with_permitted_removal_with_backend};
use chipwise_contact::{ContactBackend, DistanceSource};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Aabb3, Point2, Point3, Region2, RemovalCylinder, Unit3, removal::RemovalVolumes,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::Toolpath;
use chipwise_tools::ToolKind;

use super::{SPACING, link_options, operation, plane, plate, verify};

const UPPER_LEVEL: f64 = 0.30;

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
    let next = commit_level(case, &blank, path);
    assert!(blank.occupied(LEVEL_ONE_REMOVED).unwrap().inside);
    assert!(!next.occupied(LEVEL_ONE_REMOVED).unwrap().inside);
    assert!(next.occupied(LEVEL_TWO_MATERIAL).unwrap().inside);
    let before = blank.distance_source().unwrap().bounds().unwrap();
    let after = next.distance_source().unwrap().bounds().unwrap();
    assert!(before.min.distance(after.min) < 1e-6);
    assert!(before.max.distance(after.max) < 1e-6);
    next
}

fn commit_level(case: &Case, stock: &DexelStock, path: &Toolpath) -> DexelStock {
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), case.tools[0].assembly().unwrap());
    let next = stock
        .commit(path, &tools, CommitOptions::default())
        .unwrap();
    let record = next.last_commit().unwrap();
    assert_eq!(record.op, path.op);
    assert!(record.removed_mm3 > 0.0);
    assert!(record.collisions.is_empty());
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
        let stock = ctx.stock.ok_or_else(|| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                "Level two requires an incoming stock snapshot",
            )
        })?;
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

#[test]
fn second_clearing_level_reads_the_first_levels_committed_stock() -> Result<(), Box<dyn Error>> {
    let case = plate("gate/two-level-clearing", 0.60, ToolKind::FlatEndmill, 1.2);
    let chart = plane();
    let axis = Fixed(Unit3::Z);
    let first = commit_first_level(&case, &chart, &axis);
    let region = clearing_region();
    let mut op = operation("clear-level-two", &chart, &ClearRemaining, &axis, 0.0);
    op.region = Some(&region);
    let planned = plan_and_link(
        &op,
        PlanInput {
            part: &case.part,
            fixtures: &[],
            assembly: &case.tools[0].assembly()?,
            machine: &profiles::named("xyz")?,
            setup: &Setup::default(),
            tolerance: ToleranceBudget::roughing(),
            stock: &first,
            link_options: link_options(),
            cancellation: Default::default(),
        },
        None,
    )?;
    let second = commit_level(&case, &first, planned.path());
    assert!(first.occupied(LEVEL_TWO_MATERIAL)?.inside);
    assert!(!second.occupied(LEVEL_TWO_MATERIAL)?.inside);
    Ok(())
}

#[test]
fn resolved_removal_keeps_the_requested_contact_backend() -> Result<(), Box<dyn Error>> {
    let case = plate("gate/thread-removal", 0.0, ToolKind::FlatEndmill, 1.2);
    let chart = plane();
    let pattern = clearing_rows();
    let axis = Fixed(Unit3::Z);
    let op = operation("thread-removal", &chart, &pattern, &axis, 0.0);
    let stock = DexelStock::new(
        StockBlank::Box(case.part.bounds()),
        DexelSettings {
            spacing: Some(SPACING),
            finish_tolerance: case.tolerance_mm,
        },
    )?;
    let assembly = case.tools[0].assembly()?;
    let machine = profiles::named("xyz")?;
    let setup = Setup::default();
    let removal = RemovalVolumes::from_cylinders(vec![
        RemovalCylinder::new(Point3::ZERO, Unit3::Z, 0.5, 0.65).unwrap(),
    ]);

    for backend in [ContactBackend::Scalar, ContactBackend::Simd] {
        let ((), scene) = with_permitted_removal_with_backend(
            &op,
            PlanInput {
                part: &case.part,
                fixtures: &[],
                assembly: &assembly,
                machine: &machine,
                setup: &setup,
                tolerance: ToleranceBudget::roughing(),
                stock: &stock,
                link_options: link_options(),
                cancellation: Default::default(),
            },
            &removal,
            backend,
            |_, env, _| {
                assert_eq!(env.scene.backend(), backend);
                assert_eq!(
                    env.part_bvh.simd_candidates_enabled(),
                    backend == ContactBackend::Simd
                );
                assert_eq!(env.scene.authorized_removal(), &removal);
                Ok(())
            },
        )?;
        assert_eq!(scene.backend(), backend);
    }
    Ok(())
}
