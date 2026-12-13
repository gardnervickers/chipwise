//! Probe: mold roughing levels by tool. Not for commit.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, SimControl,
    job::{Setup, Stock, Workholding},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");

fn job(tool: &str, extra: &[(&str, Value)]) -> Job {
    let setup = Setup { suggest: false, ..Default::default() };
    let id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    job.add_operation("roughing", &id, Default::default(), None, Default::default()).unwrap();
    let op = &mut job.operations[0];
    op.overrides.insert("tool".into(), json!(tool));
    for (k, v) in extra { op.overrides.insert((*k).into(), v.clone()); }
    job
}

fn walk(v: &Value, out: &mut Vec<[f64; 3]>) {
    match v {
        Value::Array(a) if a.len() == 3 && a.iter().all(Value::is_f64) => {
            out.push([a[0].as_f64().unwrap(), a[1].as_f64().unwrap(), a[2].as_f64().unwrap()])
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        Value::Object(o) => o.iter().filter(|(k, _)| *k != "axis").for_each(|(_, x)| walk(x, out)),
        _ => {}
    }
}

fn levels(path: &Value) -> BTreeMap<i64, (usize, [f64; 4])> {
    let mut by: BTreeMap<i64, (usize, [f64; 4])> = BTreeMap::new();
    let mut first_rect = false;
    for span in path["spans"].as_array().unwrap() {
        let Some(moves) = span.get("constant_axis").and_then(|s| s["moves"].as_array()) else { continue };
        for m in moves {
            if m["kind"] != "cut" { continue; }
            let mut pts = Vec::new();
            walk(&m["curve"], &mut pts);
            if pts.len() < 2 || pts.iter().any(|p| (p[2] - pts[0][2]).abs() > 1e-3) { continue; }
            if !first_rect && pts.iter().all(|[x, y, z]| (15.0..=45.0).contains(x) && (-29.0..=-15.0).contains(y) && (23.0..=36.0).contains(z)) {
                eprintln!("first rectangular-pocket cut Z {:.4}", pts[0][2]);
                first_rect = true;
            }
            let e = by.entry((pts[0][2] * 1000.).round() as i64).or_insert((0, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]));
            e.0 += 1;
            for p in &pts { e.1[0] = e.1[0].min(p[0]); e.1[1] = e.1[1].min(p[1]); e.1[2] = e.1[2].max(p[0]); e.1[3] = e.1[3].max(p[1]); }
        }
    }
    by
}

fn run(name: &str, tool: &str, extra: &[(&str, Value)]) {
    let engine = Engine::new(EngineOptions::default());
    let doc = Document::new(Part::from_step(if name.starts_with("manifold") { include_bytes!("../../../cam/samples/manifold.step") } else { MOLD }).unwrap(), job(tool, extra));
    let t = std::time::Instant::now();
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let planned = plan.planned();
    eprintln!("=== {name} tool={tool} extra={extra:?} plan {:.1?}", t.elapsed());
    for o in &planned.operation_outcomes {
        let s = serde_json::to_value(o).unwrap();
        let mut by_reason = BTreeMap::new();
        if let Some(gaps) = s["adaptive_gaps"].as_array() {
            for gap in gaps {
                *by_reason.entry(gap["reason"].as_str().unwrap()).or_insert(0) += 1;
                if gap["reason"] == "no_certified_arrival" {
                    let mut pts = Vec::new();
                    walk(&gap["rings"], &mut pts);
                    if let Some(first) = pts.first() {
                        eprintln!("refused arrival area {} level {} first {:?}", gap["areaMm2"], gap["levelDepthMm"], first);
                    }
                }
            }
        }
        eprintln!("gap counts {by_reason:?}");
        let mut keep = serde_json::Map::new();
        if let Some(obj) = s.as_object() { for (k, v) in obj { if !k.contains("toolpath") { keep.insert(k.clone(), v.clone()); } } }
        let text = serde_json::to_string(&keep).unwrap();
        eprintln!("outcome: {}", &text[..text.len().min(6000)]);
    }
    let pv = &planned.plan;
    let text = serde_json::to_string(pv).unwrap();
    for key in ["stepdown", "fine_stepdown", "Stepdown", "Fine"] {
        for (i, _) in text.match_indices(key).take(8) {
            let a = text[..i].char_indices().rev().nth(80).map_or(0, |(j, _)| j);
            let b = (i + 160).min(text.len());
            let b = (b..text.len()).find(|j| text.is_char_boundary(*j)).unwrap_or(text.len());
            eprintln!("plan[{key}]: ...{}...", &text[a..b]);
        }
    }
    for path in plan.toolpaths(plan.setups().next().unwrap()) {
        let v = serde_json::to_value(path).unwrap();
        let by = levels(&v);
        eprintln!("toolpath {} cut levels: {}", path.op.0, by.len());
        let mut prev: Option<f64> = None;
        for (z, (n, b)) in by.iter().rev() {
            let z = *z as f64 / 1000.;
            eprintln!("  z={z:8.3} dz={:6.3} cuts={n:5} x[{:7.2},{:7.2}] y[{:7.2},{:7.2}]", prev.map_or(0., |p| p - z), b[0], b[2], b[1], b[3]);
            prev = Some(z);
        }
    }
    let verification = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
    let findings: Vec<_> = verification.findings().map(|f| f.text().to_string()).collect();
    eprintln!("findings: {findings:?}");
    for sim in verification.setups() {
        let st = sim.stock();
        eprintln!("motion {:.3}s stock {:.3} mm3 max excess {:.3} mm", sim.motion().total, st.summary.remaining_mm3, st.summary.leftover_max_mm);
        if !name.starts_with("manifold") {
            let frame = chipwise::frame::setup_frame(planned, Some(sim.setup())).unwrap();
            eprintln!("work origin {:?}", frame.origin);
            let mut regions = st.leftover_where(|p, _| {
                let [x, y, z] = frame.model(p);
                (12.0..=48.0).contains(&x) && (-32.0..=-12.0).contains(&y) && (23.0..=36.0).contains(&z)
            });
            eprintln!("cropped target excess {:.3} mm³, max {:.4} mm", regions.iter().map(|r| r.volume_mm3).sum::<f64>(), regions.iter().map(|r| r.max_mm).fold(0.0, f64::max));
            regions.sort_by(|a, b| b.volume_mm3.total_cmp(&a.volume_mm3));
            for r in regions.iter().take(4) {
                eprintln!("crop region {:.3} mm³ max {:.4} mm at {:?}, bounds {:?} to {:?}", r.volume_mm3, r.max_mm, frame.model(r.location), frame.model(r.min), frame.model(r.max));
            }
        }
        eprintln!("replay posted={} chain={} gouge={} collisions={} removed={:.0}", sim.posted(), sim.stock_chain_complete(), st.summary.gouge_max_mm, st.summary.collisions, st.removed_volume_by_line().values().sum::<f64>());
    }
    match engine.post(&doc, &plan, &verification, &Default::default()) {
        Ok(posted) => for f in &posted.files {
            let mut zs: BTreeMap<i64, usize> = BTreeMap::new();
            let mut z = f64::NAN; let mut g = 0;
            for line in f.text.lines() {
                for w in line.split_whitespace() {
                    if let Some(r) = w.strip_prefix('G') { if let Ok(n) = r.parse::<i32>() { if n <= 3 { g = n; } } }
                    if let Some(r) = w.strip_prefix('Z') { if let Ok(v) = r.parse::<f64>() { z = v; } }
                }
                if g >= 1 && line.contains('X') | line.contains('Y') && z.is_finite() { *zs.entry((z * 1000.).round() as i64).or_default() += 1; }
            }
            eprintln!("posted {} lines; distinct feed XY Z: {}", f.text.lines().count(), zs.len());
            let line: Vec<String> = zs.iter().rev().filter(|(_, n)| **n > 3).map(|(z, n)| format!("{:.3}:{n}", *z as f64 / 1000.)).collect();
            eprintln!("posted Z (count>3): {}", line.join(" "));
        },
        Err(e) => eprintln!("post held: {e}"),
    }
}

#[test]
fn probe() {
    let which = std::env::var("PROBE").unwrap_or_default();
    for (name, tool, extra) in [
        ("em12", "em12", vec![]),
        ("em6", "em6", vec![]),
        ("manifold", "em6", vec![]),
        ("em6-sd6", "em6", vec![("stepdown_mm", json!(6.0))]),
    ] {
        if which.is_empty() || which.split(',').any(|w| w == name) { run(name, tool, &extra); }
    }
}
