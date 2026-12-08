//! Committing a cut made with the tool tilted to the part (#199).

mod support;

use chipwise_cutter::CutterShape;
use chipwise_geom::{Point3, Vec3};
use chipwise_stockview::{
    CommitOptions, DexelStock, StockBlank, StockError, StockView, ToolTable, Toolpath,
};
use support::*;

/// A 25 mm face mill: 5 mm of cutting height under a 12 mm shank. The top
/// of its body is a shoulder that must not meet stock.
fn face_mill() -> ToolTable {
    table(&[(
        "face",
        assembly(CutterShape::Flat { diameter: 25.0 }, 5.0, 6.0),
    )])
}

/// One pass along X over the block's upper edge at Y = 0, with the tool
/// leaning 30 degrees toward -Y and its end `depth` below the edge,
/// measured along the tool.
fn pass(depth: f64) -> Toolpath {
    let (s, c) = (0.5, 0.75_f64.sqrt());
    let lean = axis(Vec3::new(0.0, -s, c));
    let under = Point3::new(0.0, 0.0, 20.0) - lean.get() * depth;
    let at = |x: f64| Point3::new(x, under.y, under.z);
    path("pass", "face", vec![lines(lean, &[at(-20.0), at(60.0)])])
}

/// With its end 2 mm below the edge the mill's shoulder passes 3 mm clear
/// of the block, and the cut commits. The box round the tilted shoulder
/// in the part's frame reaches 6 mm lower, into the block, so this used to
/// be refused. With its end 6 mm below the edge the shoulder really does
/// pass through the block, and that is still refused.
#[test]
fn a_tilted_face_mill_commits_when_its_shoulder_clears_the_stock() {
    let block = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(40.0, 40.0, 20.0))),
        settings(0.25),
    )
    .unwrap();
    let tools = face_mill();
    let cut = block
        .commit(&pass(2.0), &tools, CommitOptions::default())
        .unwrap_or_else(|error| panic!("a shoulder 3 mm clear of the stock: {error}"));
    // The edge is gone where the cutter passed, and the block below is not.
    assert!(!cut.occupied(p(20.0, 0.3, 19.7)).unwrap().inside);
    assert!(cut.occupied(p(20.0, 3.0, 16.0)).unwrap().inside);
    assert!(block.occupied(p(20.0, 0.3, 19.7)).unwrap().inside);

    let Err(error) = block.commit(&pass(6.0), &tools, CommitOptions::default()) else {
        panic!("a shoulder that passes through the block must be refused");
    };
    assert!(
        matches!(error, StockError::UnsupportedProfile { .. }),
        "{error}"
    );
}
