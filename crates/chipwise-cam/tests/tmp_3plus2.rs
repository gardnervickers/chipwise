#[path = "support/wavefront.rs"]
mod wavefront;
use chipwise_cam::{Job, Operation, Planner, analyse_step};
use serde_json::json;

#[test]
fn tmp_3plus2() {
    let part = analyse_step(&std::fs::read(std::env::var("PART").unwrap_or("../../cam/samples/bearing-block.step".into())).unwrap()).unwrap();
    let mut job: Job = serde_json::from_value(json!({})).unwrap_or_default();
    job.machine = "pm728vt".into();
    job.stock = serde_json::from_value(json!({"kind":"round","axis":"x","diameter":{"fixed":std::env::var("STOCK_D").ok().and_then(|d| d.parse::<f64>().ok()).unwrap_or(46.0)},"length":{"grow":0.0}})).unwrap();
    job.workholding = Some(serde_json::from_value(json!("none")).unwrap());
    let mut setup = chipwise_cam::Setup::default();
    setup.id = "top".into();
    setup.origin.custom = Some([0., 0., 0.]);
    setup.suggest = false;
    job.setups = vec![setup];
    let raw = std::env::var("ANGLES").unwrap_or("0,90,180,270".into());
    let angles: Vec<f64> = if raw == "auto" { Vec::new() } else { raw.split(',').map(|a| a.parse().unwrap()).collect() };
    let mut op = Operation { id: "3c1275d1-1008-407e-ba03-abb216640731".into(), setup: "top".into(), kind: "roughing".into(), name: "3+2 Roughing".into(), enabled: true, ..Default::default() };
    op.overrides.insert("tool".into(), json!(std::env::var("TOOL").unwrap_or("em8".into())));
    op.overrides.insert("orientations".into(), if raw == "auto" { json!("auto") } else { json!(angles.iter().map(|a| json!({"kind":"rotary","a":a})).collect::<Vec<_>>()) });
    op.targets = Some(Default::default());
    job.operations = vec![op];
    let start = std::time::Instant::now();
    let planned = Planner::default().plan_preview_with_registry(&part, job, wavefront::registry()).unwrap();
    eprintln!("P32 planned in {:.1?}", start.elapsed());
    for o in &planned.operation_outcomes {
        eprintln!("P32 outcome {} {} {} visitOf={} reason={}", o["id"], o["name"], o["status"], o["visitOf"], o["reason"].as_str().unwrap_or("").chars().take(300).collect::<String>());
        if !o["visitNotes"].is_null() { eprintln!("P32 notes {}", o["visitNotes"]); }
        if !o["stockLeft"].is_null() { eprintln!("P32 stockLeft {}", o["stockLeft"]); }
        if !o["automaticAngles"].is_null() { eprintln!("P32 auto {}", o["automaticAngles"]); }
    }
    for p in &planned.programs {
        for t in &p.toolpaths { eprintln!("P32 toolpath {} spans {} index {:?}", t.op.0, t.spans.len(), p.rotary_indexes.get(&t.op.0)); }
    }
    for setup in planned.plan["setups"].as_array().into_iter().flatten() {
        for op in setup["operations"].as_array().into_iter().flatten() {
            let mut o = op.clone();
            if let Some(m) = o.as_object_mut() { m.remove("toolpath"); m.remove("mesh"); }
            eprintln!("P32 geom {}", o.to_string().chars().take(1500).collect::<String>());
        }
    }
    eprintln!("P32 ops {:?}", planned.job.operations.iter().map(|o| o.id.clone()).collect::<Vec<_>>());
    for note in planned.readiness["notes"].as_array().into_iter().flatten() {
        if note["kind"] == "left" { eprintln!("P32 left-note {}", note.to_string().chars().take(400).collect::<String>()); }
    }
    std::fs::write(std::env::var("OUT").unwrap_or("/tmp/tmp_3plus2.json".into()), serde_json::to_string(&json!({"programs": planned.programs, "mesh": part.mesh, "outcomes": planned.operation_outcomes})).unwrap()).unwrap();
}

#[test]
fn tmp_auto_angles() {
    let part = analyse_step(&std::fs::read(std::env::var("PART").unwrap_or("../../cam/samples/bearing-block.step".into())).unwrap()).unwrap();
    let mut job: Job = serde_json::from_value(json!({})).unwrap_or_default();
    job.machine = "pm728vt".into();
    job.stock = serde_json::from_value(json!({"kind":"round","axis":"x","diameter":{"fixed":std::env::var("STOCK_D").ok().and_then(|d| d.parse::<f64>().ok()).unwrap_or(46.0)},"length":{"grow":0.0}})).unwrap();
    job.workholding = Some(serde_json::from_value(json!("none")).unwrap());
    let mut setup = chipwise_cam::Setup::default();
    setup.id = "top".into();
    setup.origin.custom = Some([0., 0., 0.]);
    setup.suggest = false;
    job.setups = vec![setup];
    let start = std::time::Instant::now();
    let outline = Planner::default().outline(&part, job, wavefront::registry()).unwrap();
    eprintln!("P33 outline {:.1?}", start.elapsed());
    for tangent in [false, true] {
        let start = std::time::Instant::now();
        let options = chipwise_cam::auto_index::AutoIndexOptions { tangent_contact: tangent, ..Default::default() };
        let plan = chipwise_cam::auto_index::partition_for_job(&part, &outline, "top", &std::env::var("TOOL").unwrap_or("em8".into()), None, &options, &Default::default());
        match plan {
            Ok(plan) => {
                eprintln!("P33 tangent={tangent} partition {:.1?} travel {:.0}", start.elapsed(), plan.rotary_travel_deg);
                for v in &plan.visits {
                    eprintln!("P33   {} joints {:?} area {:.0} faces {}", serde_json::to_string(&v.orientation).unwrap(), v.index.joints, v.area_mm2, v.faces.len());
                }
            }
            Err(e) => eprintln!("P33 tangent={tangent} error {e}"),
        }
    }
}
