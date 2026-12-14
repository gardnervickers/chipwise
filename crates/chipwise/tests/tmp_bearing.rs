use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl};
use serde_json::json;

#[test]
fn tmp_bearing() {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2, "material": "aluminum", "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 46.0}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}}],
        "workholding": "none"
    })).unwrap();
    let engine = Engine::new(EngineOptions::default());
    let part = || Part::from_step(include_bytes!("../../../cam/samples/bearing-block.step")).unwrap();
    let mut job = chipwise_cam::Planner::default()
        .outline(&part().inner().clone(), job, &chipwise_cam::engine::NextRegistry::with_builtin_strategies())
        .unwrap()
        .job;
    for op in &mut job.operations { op.enabled = op.kind == "roughing" && !op.id.contains("rest"); }
    let document = Document::new(part(), job);
    let start = std::time::Instant::now();
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    eprintln!("BB planned {:.1?}", start.elapsed());
    let verification = engine.verify(&document, &plan, &SimControl::default()).unwrap();
    eprintln!("BB verified {:.1?}", start.elapsed());
    for f in verification.findings() {
        if f.blocks_post() {
            eprintln!("BB finding {}", serde_json::to_string(f).unwrap().chars().take(700).collect::<String>());
        }
    }
}
