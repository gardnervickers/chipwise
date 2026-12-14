#[path = "support/wavefront.rs"]
mod wavefront;
use chipwise_cam::{Job, Planner, analyse_step};
use serde_json::json;

#[test]
fn tmp_bbrough() {
    let part = analyse_step(include_bytes!("../../../cam/samples/bearing-block.step")).unwrap();
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2, "material": "aluminum", "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 46.0}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}}],
        "workholding": "none"
    })).unwrap();
    let mut planner = Planner::default();
    planner.set_stock_record(true);
    let mut job = planner.outline(&part, job, wavefront::registry()).unwrap().job;
    for op in &mut job.operations { op.enabled = op.kind == "roughing" && !op.id.contains("rest"); }
    job.prefs.keep_operation_order = true;
    let start = std::time::Instant::now();
    let planned = planner.plan_preview_with_registry(&part, job, wavefront::registry()).unwrap();
    eprintln!("BR planned {:.1?}", start.elapsed());
    for o in &planned.operation_outcomes { eprintln!("BR outcome {} {} {}", o["id"], o["status"], o["name"]); }
    let program = &planned.programs[0];
    for (op, points) in [
        ("top-roughing-5b718e0334e96fd2", vec![[42.1, 20.7, -10.0048], [42.1, 20.66, -10.0], [42.1, 20.68, -10.0], [42.1, 20.5, -10.0]]),
        ("top-roughing-5220004c6aa9e7ff", vec![[42.1, 20.7, -10.0048], [42.1, 20.66, -10.0]]),
    ] {
        if let Some(stock) = program.stock_before.get(op) {
            for p in points {
                eprintln!("BR stock before {op} at {p:?}: {:?}", stock.occupied(chipwise_geom::Point3::from_array(p)));
            }
        } else { eprintln!("BR no stock before {op}"); }
    }
    std::fs::write("/tmp/tmp_bbrough.json", serde_json::to_string(&json!({"programs": planned.programs})).unwrap()).unwrap();
}
