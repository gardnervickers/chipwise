#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;
use coupon::{Coupon, suggested};

/// Plan Manifold's facing and top roughing and write the programs.
#[test]
fn tmp_manifold() {
    let coupon = Coupon::open(include_bytes!("../../../cam/samples/manifold.step"));
    for op in &coupon.suggested.operations {
        eprintln!("MF op {} {} {} {}", op.id, op.setup, op.kind, op.name);
    }
    let which = std::env::var("OPS").unwrap_or("top:roughing".into());
    let mut sequence = vec![suggested(&coupon.suggestion("top", "facing"))];
    for spec in which.split(',') {
        let id = match spec.split_once(':') {
            Some((setup, kind)) => coupon.suggested.operations.iter().find(|op| op.setup == setup && op.kind == kind && !op.id.contains("rest")).unwrap().id.clone(),
            None => spec.to_owned(),
        };
        sequence.push(suggested(&id));
    }
    let start = std::time::Instant::now();
    let planned = coupon.plan(sequence);
    eprintln!("MF planned {:.2?}", start.elapsed());
    for o in &planned.operation_outcomes {
        eprintln!("MF outcome {} {} {}", o["name"], o["status"], o["stockLeft"]);
    }
    std::fs::write(std::env::var("OUT").unwrap_or("/tmp/tmp_manifold.json".into()), serde_json::to_string(&serde_json::json!({"programs": planned.programs, "outcomes": planned.operation_outcomes})).unwrap()).unwrap();
}
