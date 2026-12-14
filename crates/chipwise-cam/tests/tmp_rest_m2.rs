//! TEMP, not for landing: the adaptive owner's rest pass repro, as Wavefront.
#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;
use coupon::{Coupon, outcome};
use serde_json::json;

const ROUGH: &str = "8f0e0f6f-5f0b-4c3a-9a43-0f6f3e1f7a10";
const REST: &str = "3c1275d1-1008-407e-ba03-abb216640731";

fn op(id: &str, kind: &str, tool: &str) -> chipwise_cam::Operation {
    let mut op = chipwise_cam::Operation { id: id.into(), setup: "top".into(), kind: kind.into(), ..Default::default() };
    op.overrides.insert("tool".into(), json!(tool));
    op.targets = Some(Default::default());
    op
}

fn run(name: &str, step: &[u8], rough: &str, rest: &str, extra: serde_json::Value) {
    let coupon = Coupon::open(step);
    eprintln!("REST {name} setups {:?}", coupon.suggested.setups.iter().map(|s| s.id.clone()).collect::<Vec<_>>());
    let mut r = op(REST, "roughing", rest);
    for (k, v) in extra.as_object().unwrap() { r.overrides.insert(k.clone(), v.clone()); }
    let start = std::time::Instant::now();
    let planned = coupon.plan(vec![op(ROUGH, "roughing", rough), r]);
    for id in [ROUGH, REST] {
        let o = outcome(&planned, id);
        eprintln!("REST {name} {rough}/{rest} {extra} {id}: {} {}", o["status"], o["reason"].as_str().unwrap_or("").chars().take(300).collect::<String>());
    }
    let cuts: usize = planned.programs.iter().flat_map(|p| &p.toolpaths).filter(|t| t.op.0 == REST).map(|t| t.spans.len()).sum();
    eprintln!("REST {name} rest spans {cuts} in {:.1?}", start.elapsed());
}

#[test]
fn tmp_rest_mold() {
    run("mold", include_bytes!("../../../cam/samples/mold.step"), "em10", "em6", json!({}));
}

#[test]
fn tmp_rest_manifold() {
    run("manifold", include_bytes!("../../../cam/samples/manifold.step"), "em10", "em4", json!({}));
}
