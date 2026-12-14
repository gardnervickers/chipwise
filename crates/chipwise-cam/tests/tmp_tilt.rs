#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;
use coupon::{Coupon, outcome};
use serde_json::json;

const ROUGH: &str = "3c1275d1-1008-407e-ba03-abb216640731";

#[test]
fn tmp_tilt() {
    let coupon = Coupon::open_with(include_bytes!("../../../cam/fixtures/coupons/angled-hole.step"), chipwise_cam::Job { machine: std::env::var("MACHINE").unwrap_or("xyzac-table-table".into()), ..Default::default() });
    let (s, c) = (30f64.to_radians().sin(), 30f64.to_radians().cos());
    let mut op = chipwise_cam::Operation { id: ROUGH.into(), setup: "top".into(), kind: "roughing".into(), ..Default::default() };
    op.overrides.insert("tool".into(), json!("em8"));
    op.targets = Some(Default::default());
    op.orientation = Some(serde_json::from_value(json!({"kind":"tool_axis","axis":[0.0, -s, c]})).unwrap());
    let start = std::time::Instant::now();
    let planned = coupon.plan(vec![op]);
    let o = outcome(&planned, ROUGH);
    eprintln!("TILT {} {} in {:.1?}", o["status"], o["reason"].as_str().unwrap_or("").chars().take(600).collect::<String>(), start.elapsed());
    if let Some(w) = o.get("stockLeft") { eprintln!("TILT warning {w}"); }
    let full = serde_json::to_value(o).unwrap();
    for g in full["adaptive_gaps"].as_array().into_iter().flatten() {
        eprintln!("TILT gap {} area {} depth {} rings {}", g["reason"], g["area_mm2"], g["level_depth_mm"], g["rings"].to_string().chars().take(300).collect::<String>());
    }
    let moves: usize = planned.programs.iter().flat_map(|p| &p.toolpaths).filter(|t| t.op.0 == ROUGH).flat_map(|t| &t.spans).map(|s| match s { chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves.len(), _ => 0 }).sum();
    eprintln!("TILT moves {moves}");
    std::fs::write("/tmp/tmp_tilt.json", serde_json::to_string(&json!({"programs": planned.programs})).unwrap()).unwrap();
}
