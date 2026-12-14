#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;
use coupon::{Coupon, outcome, suggested};

#[test]
fn tmp_rest240() {
    let coupon = Coupon::open(include_bytes!("../../../cam/fixtures/coupons/flip.step"));
    for op in &coupon.suggested.operations {
        eprintln!("R240 op {} {} {} {}", op.id, op.kind, op.setup, op.name);
    }
    let pick = |prefix: &str| coupon.suggested.operations.iter().filter(|op| op.setup == "top" && op.id.starts_with(prefix)).map(|op| suggested(&op.id)).collect::<Vec<_>>();
    let mut seq = pick("top-facing");
    seq.extend(pick("top-roughing"));
    seq.extend(pick("top-flat_finish-a688"));
    let start = std::time::Instant::now();
    let planned = coupon.plan(seq);
    eprintln!("R240 planned {:.1?}", start.elapsed());
    for o in &planned.operation_outcomes { if o["setup"] == "top" { eprintln!("R240 outcome {} {} {}", o["id"], o["status"], o["name"]); } }
    let _ = outcome;
}
