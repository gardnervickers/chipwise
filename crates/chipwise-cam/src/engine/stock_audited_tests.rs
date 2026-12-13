//! #594: a job's commit that takes its material from the stock an audit cut.

use super::*;
use chipwise_chain::{OperationStart, finalize_operation};
use chipwise_cutter::{AssemblyGeometry, Cutter};
use chipwise_geom::Unit3;
use chipwise_stockview::StockView;
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, SpindleDirection, ToolId};

const BLANK: Bounds = Bounds {
    min: [0.0, 0.0, 0.0],
    max: [10.0, 10.0, 5.0],
};

/// Legs at the planner's feeds: a link skimming the top 5 µm deep, a
/// plunge, a cut along a slot and a rapid out, `shift` mm along Y.
fn legs(shift: f64) -> Vec<Move> {
    let leg = |from: [f64; 3], to: [f64; 3], kind, feed| Move {
        curve: Curve3::line(Point3::from_array(from), Point3::from_array(to)).unwrap(),
        kind,
        feed,
        tag: Default::default(),
    };
    let y = 5.0 + shift;
    vec![
        leg(
            [2.0, y, 4.995],
            [8.0, y, 4.995],
            MoveKind::Link,
            Feed::PerMinute(5000.0),
        ),
        leg(
            [8.0, y, 4.995],
            [8.0, y, 3.0],
            MoveKind::Plunge,
            Feed::PerMinute(300.0),
        ),
        leg(
            [8.0, y, 3.0],
            [2.0, y, 3.0],
            MoveKind::Cut,
            Feed::PerMinute(600.0),
        ),
        leg([2.0, y, 3.0], [2.0, y, 7.0], MoveKind::Rapid, Feed::Rapid),
    ]
}

fn path(legs: Vec<Move>) -> Toolpath {
    Toolpath {
        op: OpId("rough".into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: legs,
        }],
        tolerance: Default::default(),
    }
}

/// The audited stock, a published path's own commit made from it, and
/// the same path committed afresh are one stock: material, cutting
/// history, commit records, clock and content key. The audit cut the
/// planner's path a leg at a time at its own feeds without the start; the
/// job commits it untimed after its start, and a link that skims the top
/// within the allowance passes both ways. An audit of another path gives
/// nothing to take, and the commit is the fresh one.
#[test]
fn a_job_commit_from_an_audited_stock_is_the_fresh_commit() {
    let aabb = Aabb3 {
        min: Point3::from_array(BLANK.min),
        max: Point3::from_array(BLANK.max),
    };
    let block = DexelStock::new(
        StockBlank::Box(aabb),
        DexelSettings {
            spacing: Some(0.1),
            finish_tolerance: 0.01,
        },
    )
    .unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 2.0 }, 6.0).unwrap(),
        AssemblyGeometry {
            stickout: 8.0,
            shank_diameter: 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let budget = ToleranceBudget::roughing();
    let sweep = Arc::new(Sweep::new(StockBlank::Box(aabb), assembly.clone(), budget));
    let mut tools = ToolTable::new();
    tools.insert(ToolId("flat".into()), assembly);
    let options = CommitOptions {
        budget,
        ..CommitOptions::default()
    };
    let start = OperationStart {
        rpm: 8000.0,
        direction: SpindleDirection::Cw,
        coolant: None,
    };
    let published = finalize_operation(path(legs(0.0)), Some(start), &sweep.validate_options())
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    let (_, contacts) = block
        .commit_with_contacts(&untimed(&published), &tools, options)
        .unwrap();
    assert!(!contacts.is_empty(), "the skim meets the top");

    // The stock an audit of `legs`, planned on `job`'s stock, hands on.
    let audit = |job: &JobStock, legs: Vec<Move>| {
        let mut stock: Arc<dyn StockView> = job.query_view().unwrap();
        for leg in legs {
            stock = stock
                .commit_prepared(&path(vec![leg]), &tools, options)
                .unwrap();
        }
        stock.handoff().unwrap()
    };
    // The job stock after the commit, with the stock an audit of the path
    // `shift` mm along Y handed on, and how many sweeps the commit took.
    let committed = |shift: Option<f64>| {
        let mut job = JobStock::with_test_stock(BLANK, 0.01, block.clone());
        let handoff = shift.map(|shift| audit(&job, legs(shift)));
        let taken = handoff.as_ref().map_or(0, |handoff| {
            let fixed = untimed(&published);
            let (_, _, taken) = block
                .commit_with_contacts_from(&fixed, &tools, options, None, handoff)
                .unwrap();
            taken
        });
        job.stage(published.clone(), sweep.clone(), None, handoff);
        let mut cache = super::super::operation_cache::OperationCache::new(64 << 20);
        assert!(job.settle(&mut cache.commits).is_ok());
        let keys = (job.content_key(), job.cutting_key(), job.history_key());
        let stock = job.finish(&mut cache.commits).unwrap();
        let dexels = DexelStock::behind(stock.as_ref()).unwrap();
        let state = (
            keys,
            stock.material_fingerprint(),
            stock.cutting_fingerprint(),
            stock.clock_s().map(f64::to_bits),
            format!("{:?}", dexels.history()),
        );
        (state, taken)
    };
    let (fresh, _) = committed(None);
    let (audited, taken) = committed(Some(0.0));
    assert!(taken > 0);
    assert_eq!(audited, fresh);
    let (other, taken) = committed(Some(0.1));
    assert_eq!(taken, 0);
    assert_eq!(other, fresh);
}
