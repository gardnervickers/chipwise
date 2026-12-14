#[path = "support/wavefront.rs"]
mod wavefront;
use chipwise_cam::{Job, Operation, Planner, analyse_step};
use serde_json::json;

/// Plan one automatic 3+2 roughing op and sample the stock it leaves.
#[test]
fn tmp_whole() {
    let file = std::env::var("PART").unwrap_or("../../cam/samples/bearing-block.step".into());
    let part = analyse_step(&std::fs::read(&file).unwrap()).unwrap();
    let diameter: f64 = std::env::var("STOCK_D").ok().and_then(|d| d.parse().ok()).unwrap_or(46.0);
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2, "material": "aluminum", "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": diameter}, "length": {"grow": 0.0}},
        "setups": [{"id": "top", "origin": {"custom": [0.0, 0.0, 0.0]}, "suggest": false}],
        "workholding": "none"
    })).unwrap();
    let mut op = Operation { id: "3c1275d1-1008-407e-ba03-abb216640731".into(), setup: "top".into(), kind: "roughing".into(), name: "3+2 Roughing".into(), enabled: true, targets: Some(Default::default()), ..Default::default() };
    op.overrides.insert("tool".into(), json!(std::env::var("TOOL").unwrap_or("em8".into())));
    let orient: serde_json::Value = std::env::var("ORIENT").ok().map(|o| serde_json::from_str(&o).unwrap()).unwrap_or(json!("auto"));
    op.overrides.insert("orientations".into(), orient);
    job.operations = vec![op];
    let start = std::time::Instant::now();
    let mut planner = Planner::default();
    planner.set_stock_record(true);
    let planned = planner.plan_with_final_stock_with_registry(&part, job, wavefront::registry()).unwrap();
    if let Ok(probe) = std::env::var("PROBE") {
        let p: Vec<f64> = probe.split(',').map(|v| v.parse().unwrap()).collect();
        let point = chipwise_geom::Point3::new(p[0], p[1], p[2]);
        for (op, stock) in &planned.programs[0].stock_before {
            eprintln!("PROBE before {op}: {:?}", stock.occupied(point).map(|o| o.inside));
        }
        eprintln!("PROBE final: {:?}", planned.committed_stock().unwrap().occupied(point).map(|o| o.inside));
        let fin = planned.committed_stock().unwrap();
        for z in [0.3, 0.0, -0.3, -0.5, -0.7, -0.9] {
            let row: String = (0..=17).map(|i| { let y = -8.0 + 0.1 * i as f64; if fin.occupied(chipwise_geom::Point3::new(p[0], y, z)).map(|o| o.inside).unwrap_or(false) { '#' } else { '.' } }).collect();
            eprintln!("PROBE z {z:5.2} y -8.0..-6.3: {row}");
        }
    }
    eprintln!("WH planned {:.1?}", start.elapsed());
    for o in &planned.operation_outcomes {
        eprintln!("WH outcome {} {} {} auto={} stockLeft={} notes={}", o["id"], o["name"], o["status"], o["automaticAngles"], o["stockLeft"], o["visitNotes"]);
        if o["status"] == "refused" { eprintln!("WH refused {}", serde_json::to_string(o).unwrap()); }
    }
    let program = &planned.programs[0];
    for t in &program.toolpaths { eprintln!("WH visit {} index {:?} spans {}", t.op.0, program.rotary_indexes.get(&t.op.0).map(|j| j[3]), t.spans.len()); }
    let stock = planned.committed_stock().expect("final stock");
    // Sample the bar on a 0.5 mm grid.
    let step = 0.5;
    let b = part.bbox;
    let r = diameter / 2.0;
    let mut samples = Vec::new();
    let mut x = b.min[0] + step / 2.0;
    while x < b.max[0] {
        let mut y = -r;
        while y <= r {
            let mut z = -r;
            while z <= r {
                if y * y + z * z <= r * r {
                    let inside = stock.occupied(chipwise_geom::Point3::new(x, y, z)).map(|o| o.inside).unwrap_or(true);
                    if inside { samples.push([x, y, z]); }
                }
                z += step;
            }
            y += step;
        }
        x += step;
    }
    eprintln!("WH stock samples {}", samples.len());
    // Keep each standing sample's distance outside the part.
    let mesh = chipwise_cam::engine::environment::part_mesh(&part).unwrap();
    let bvh = chipwise_geom::Bvh::new(&mesh);
    let queries: Vec<_> = samples.iter().map(|p| (chipwise_geom::Point3::from_array(*p), 30.0)).collect();
    let distances = bvh.signed_distance_batch(&queries);
    let samples: Vec<[f64; 4]> = samples.iter().zip(distances).filter_map(|(p, d)| {
        let d = d.unwrap_or(30.0);
        (d > 0.0).then_some([p[0], p[1], p[2], d])
    }).collect();
    let beyond = |skin: f64| samples.iter().filter(|s| s[3] > skin).count() as f64 * step * step * step;
    eprintln!("WH outside the part {:.0} mm3; beyond 0.5 mm {:.0}; beyond 1 mm {:.0}; beyond 2 mm {:.0}", beyond(0.0), beyond(0.5), beyond(1.0), beyond(2.0));
    std::fs::write(std::env::var("OUT").unwrap_or("/tmp/tmp_whole.json".into()), serde_json::to_string(&json!({"stock": samples, "mesh": part.mesh, "step": step, "programs": planned.programs, "outcomes": planned.operation_outcomes})).unwrap()).unwrap();
}
