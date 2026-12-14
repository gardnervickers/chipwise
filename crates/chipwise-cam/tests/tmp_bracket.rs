#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;
use coupon::{Coupon, suggested};

#[test]
fn tmp_bracket() {
    let coupon = Coupon::open(include_bytes!("../../../cam/samples/bracket.step"));
    let rough = coupon.suggested.operations.iter().find(|op| op.setup == "top" && op.kind == "roughing" && !op.id.contains("rest")).unwrap().id.clone();
    let start = std::time::Instant::now();
    let planned = coupon.plan(vec![suggested(&coupon.suggestion("top", "facing")), suggested(&rough)]);
    eprintln!("BR total {:.2?}", start.elapsed());
    if let Ok(out) = std::env::var("OUT") {
        std::fs::write(out, serde_json::to_string(&planned.programs).unwrap()).unwrap();
    }
}
