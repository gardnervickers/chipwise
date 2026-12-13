//! Research driver: depth-first (deep, narrow) versus width-first (shallow,
//! wide) roughing with one 6 mm flat end mill on the same target.
//!
//! cargo run --locked --profile quick -p chipwise --example doc_vs_woc -- <step> [feature-id]
//!
//! Without a feature id it lists the part's features and exits. Each variant
//! is planned, replayed and evaluated for release on a fresh engine. Removed
//! volume comes from replayed stock; time from decoded replay motion.

use std::collections::BTreeMap;

use chipwise::{
    Document, Engine, EngineOptions, Part, PlanControl, PostRequest, SimControl,
    job::{OperationTargets, Setup, Stock, Workholding},
};
use chipwise_geom::{Aabb2, glam::DQuat};
use chipwise_stockview::{EngagementDensity, Grid2, PlaneFrame, ReplayEngagement};
use chipwise_dexel::stock::PoseMove;
use chipwise_toolpath::Span;
use serde_json::{Value, json};

const SETUP: &str = "top";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1])?;
    let analysed = chipwise_cam::analyse_step(&bytes)?;
    let features = analysed.analysis["features"].as_array().cloned().unwrap_or_default();
    let Some(feature) = args.get(2) else {
        for f in &features {
            let mut f = f.clone();
            if let Some(o) = f.as_object_mut() {
                o.retain(|k, _| !matches!(k.as_str(), "loops" | "outline" | "profile" | "mesh"));
            }
            let s = f.to_string();
            println!("{}", &s[..s.len().min(400)]);
        }
        return Ok(());
    };
    let part = Part::from_step(&bytes)?;
    let bounds = part.bounds();
    println!("part bounds {bounds:?}");
    let info = features.iter().find(|f| f["id"] == feature.as_str()).cloned().unwrap_or(Value::Null);
    let s = info.to_string();
    println!("feature {}", &s[..s.len().min(600)]);

    // name, overrides. Empty overrides = the calculator's own choice.
    let mut variants: Vec<(&str, Vec<(&str, Value)>)> = vec![
        ("auto", vec![]),
        ("shallow_calc", vec![("stepdown_mm", json!(1.0)), ("stepover_mm", json!(3.0))]),
        ("deep_calc", vec![("stepdown_mm", json!(5.0)), ("stepover_mm", json!(0.6))]),
    ];
    let fixed_feed = args.get(4).map(|arg| arg.parse().unwrap()).unwrap_or(2700.0);
    let controlled = args.get(3).is_some_and(|flag| flag == "controlled");
    let (rpm, pairs) = if controlled {
        (15000.0, [("shallow_fixed", 2.0, 1.5), ("deep_fixed", 4.0, 0.75)])
    } else {
        (16000.0, [("shallow_fixed", 1.0, 3.0), ("deep_fixed", 5.0, 0.6)])
    };
    for (name, doc, woc) in pairs {
        variants.push((name, vec![
            ("stepdown_mm", json!(doc)), ("stepover_mm", json!(woc)),
            ("feed_mm_min", json!(fixed_feed)), ("spindle_rpm", json!(rpm)),
            ("plunge_mm_min", json!(300.0)), ("ramp_mm_min", json!(600.0)),
        ]));
    }
    let only_fixed = controlled || args.get(3).is_some_and(|flag| flag == "fixed");
    println!(
        "variant,status,resolved_doc,resolved_woc,feed_mm_min,rpm,layers,z_levels,cut_len_mm,link_len_mm,total_modeled_s,removed_mm3,mrr_mm3_min,mean_section_mm2,blocking,findings"
    );
    let mut fields = BTreeMap::new();
    for (name, overrides) in &variants {
        if only_fixed && !name.ends_with("_fixed") { continue; }
        let mut setup = Setup { suggest: false, three_axis: true, ..Setup::default() };
        setup.axes.x = chipwise::job::SetupAxis::along([1., 0., 0.]);
        let mut job = chipwise::Job {
            machine: "xyz".into(),
            setups: vec![setup],
            stock: Stock::grown([0.; 3], [0.; 3]),
            workholding: Some(Workholding::None),
            ..chipwise::Job::default()
        };
        job.step.filename = args[1].rsplit('/').next().unwrap().into();
        let mut settings: serde_json::Map<String, Value> = [
            ("tool".to_string(), json!("em6")),
            ("radial_allowance_mm".to_string(), json!(0.2)),
            ("bottom_allowance_mm".to_string(), json!(0.2)),
        ]
        .into_iter()
        .collect();
        for (k, v) in overrides {
            settings.insert((*k).into(), v.clone());
        }
        let targets = OperationTargets { features: (feature != "-").then(|| feature.clone()).into_iter().collect(), ..OperationTargets::default() };
        let id = job
            .add_operation("roughing", SETUP, targets, None, settings.into_iter().collect())
            .map_err(chipwise::Error::InvalidJob)?;
        let document = Document::new(part.clone(), job);
        let engine = Engine::new(EngineOptions::default());
        let mut control = PlanControl::default();
        control.keep_final_stock = true;
        let plan = match engine.plan(&document, &control) {
            Ok(p) => p,
            Err(e) => {
                println!("{name},plan_refused,,,,,,,,,,,,,,\"{e}\"");
                continue;
            }
        };
        let findings: Vec<String> = plan.planning_findings().map(|f| f.text()).collect();
        let resolved = plan
            .job()
            .operations
            .iter()
            .find(|op| op.id == id)
            .map(|op| serde_json::to_value(op).unwrap_or(Value::Null))
            .unwrap_or(Value::Null);
        let paths = plan.toolpaths(SETUP);
        let (mut cut, mut link) = (0., 0.);
        let mut zs: BTreeMap<i64, f64> = BTreeMap::new();
        let mut feed = None;
        for path in paths {
            for span in &path.spans {
                if let Span::ConstantAxis { moves, .. } = span {
                    for m in moves {
                        let len = m.curve.length();
                        if m.kind.is_cutting() {
                            cut += len;
                        } else {
                            link += len;
                        }
                        if matches!(m.kind, chipwise_toolpath::MoveKind::Cut) {
                            let (a, b) = (m.curve.start(), m.curve.end());
                            if (a.z - b.z).abs() < 1e-6 {
                                *zs.entry((a.z * 100.).round() as i64).or_default() += len;
                            }
                            if feed.is_none() {
                                feed = Some(format!("{:?}", m.feed));
                            }
                        }
                    }
                }
            }
        }
        // Layers: flat Z levels carrying at least 5% of the cut length.
        let major: Vec<String> = zs
            .iter()
            .filter(|(_, l)| **l > 0.05 * cut)
            .map(|(z, l)| format!("{:.2}:{:.0}", *z as f64 / 100., l))
            .collect();
        let verification = engine.verify(&document, &plan, &SimControl::default())?;
        let blocking: Vec<String> =
            verification.findings().filter(|f| f.blocks_post()).map(|f| f.text()).collect();
        let posted = engine.evaluate_post(&document, &plan, &verification, &PostRequest::default());
        let status = match &posted {
            Ok(p) if !p.files.is_empty() && p.held.is_empty() => "released".to_string(),
            Ok(p) => format!("held:{}", p.held.len()),
            Err(e) => format!("post_err:{e}"),
        };
        let [replay] = verification.setups() else {
            println!("{name},no_replay,{status},blocking={blocking:?},findings={findings:?}");
            continue;
        };
        let motion = replay.motion();
        let ops: Vec<_> = motion.moves.iter().filter(|m| m.op == Some(0)).collect();
        let machine_total = replay.replay().machine_total;
        let time = machine_total.unwrap_or(motion.total);
        let removed: f64 = replay.stock().removed_volume_by_line().values().sum();
        let rpm = ops.iter().find_map(|m| m.spindle_rpm).unwrap_or(0.);
        println!(
            "{name},{status},{},{},{},{rpm:.0},{},\"{}\",{cut:.0},{link:.0},{time:.1},{removed:.0},{:.0},{:.2},{},\"{}\"",
            resolved_value(&resolved, "stepdown_mm"),
            resolved_value(&resolved, "stepover_mm"),
            feed.unwrap_or_default().replace(',', ";"),
            major.len(),
            major.join(" "),
            removed / (time / 60.),
            removed / cut,
            blocking.len(),
            findings.join(" | ").replace('"', "'"),
        );
        println!("details {name}: posted={} blend_model={machine_total:?} decoded_total={:.2} blocking={blocking:?} resolved={resolved}", replay.posted(), motion.total);
        let mut breakdown: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
        for m in &motion.moves {
            let key = m.semantic.map(|s| format!("{s:?}")).unwrap_or_else(|| format!("{:?}", m.kind));
            let dt = m.t1 - m.t0;
            let bucket = breakdown.entry(key).or_default();
            bucket.0 += 1;
            bucket.1 += dt;
            bucket.2 += m.mean_feed() * dt / 60.;
        }
        for (kind, (count, dt, length)) in breakdown {
            println!("decoded {name} {kind} moves={count} seconds={dt:.2} mm={length:.2} mean_mm_min={:.1}", 60. * length / dt);
        }
        if replay.posted() {
            let record = replay.replay();
            let tool = &record.tools[0];
            let index = replay.stock().engagement_index();
            let probe = ReplayEngagement::new(tool.revolved.profile(), EngagementDensity {
                axial_step_mm: replay.stock().resolution_mm().max(0.25),
                path_step_mm: None,
                ..EngagementDensity::default()
            })?;
            let volumes = replay.stock().removed_volume_by_line();
            let mut angles = Vec::new();
            let removal_moves: Vec<_> = motion.moves.iter().filter(|m| {
                !m.is_non_cutting() && m.t1 > m.t0 && volumes.get(&m.line).is_some_and(|v| *v > 0.)
            }).collect();
            let all_removed_s: f64 = removal_moves.iter().map(|m| m.t1 - m.t0).sum();
            let linear: Vec<_> = removal_moves.into_iter().filter(|m| m.is_constant_axis_linear()).collect();
            let removed_linear_s: f64 = linear.iter().map(|m| m.t1 - m.t0).sum();
            let stride = linear.len().div_ceil(128).max(1);
            let (mut resolved_s, mut probed_s, mut peak_ap): (f64, f64, f64) = (0.,0.,0.);
            for m in linear.iter().skip(stride / 2).step_by(stride) {
                let dt = m.t1 - m.t0;
                probed_s += dt;
                let movement = PoseMove {
                    from: m.pose(record.machine.as_ref(), 0.0), to: m.pose(record.machine.as_ref(), 1.0),
                    rapid: false, tool: Some(tool.number), op: m.op, line: m.line,
                    // The midpoint probe uses the joint clock's exact midpoint.
                    t0: m.t0, t1: m.time_at(0.5).mul_add(2.0, -m.t0),
                };
                for sample in probe.sample_move(&index, &movement)? {
                    let e = sample.engagement;
                    if e.summary_uses_unresolved || e.axial_extent_mm.is_none() { continue; }
                    resolved_s += dt;
                    peak_ap = peak_ap.max(e.ap_mm);
                    angles.push((e.max_angle_rad.to_degrees(), dt));
                }
            }
            angles.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut acc = 0.;
            let p95 = angles.iter().find_map(|&(angle, dt)| {
                acc += dt;
                (acc >= 0.95 * resolved_s).then_some(angle)
            });
            println!("engagement {name}: resolved_s={resolved_s:.2} probed_s={probed_s:.2} removal_linear_s={removed_linear_s:.2} removal_all_s={all_removed_s:.2} angle_p95={p95:?} angle_peak={:?} axial_peak={peak_ap:.2}", angles.last().map(|p| p.0));
        }
        if let Some(stock) = plan.final_stock() {
            let frame = PlaneFrame::from_rotation_translation(DQuat::IDENTITY, [0.; 3].into())?;
            let grid = Grid2::new(
                Aabb2 {
                    min: [bounds.min[0], bounds.min[1]].into(),
                    max: [bounds.max[0], bounds.max[1]].into(),
                },
                [240, 240],
            )?;
            fields.insert(name.to_string(), (grid, stock.heightfield(&frame, grid)?));
        }
    }
    // Rest-material difference between variants on the planning final stock.
    let names: Vec<_> = fields.keys().cloned().collect();
    for a in &names {
        for b in &names {
            if a >= b {
                continue;
            }
            let (grid, ha) = &fields[a];
            let (_, hb) = &fields[b];
            let cell = (grid.pitch().x * grid.pitch().y) as f64;
            let (mut ab, mut ba, mut max_ab, mut max_ba) = (0., 0., 0f64, 0f64);
            for (x, y) in ha.heights_mm.iter().zip(&hb.heights_mm) {
                let (x, y) = (x.unwrap_or(f64::NEG_INFINITY), y.unwrap_or(f64::NEG_INFINITY));
                if x.is_finite() && y.is_finite() {
                    let d = x - y;
                    if d > 0. { ab += d * cell; max_ab = max_ab.max(d) } else { ba -= d * cell; max_ba = max_ba.max(-d) }
                }
            }
            println!("rest {a} above {b}: {ab:.1} mm3 (max {max_ab:.2} mm); {b} above {a}: {ba:.1} mm3 (max {max_ba:.2} mm)");
        }
    }
    Ok(())
}

fn resolved_value(op: &Value, key: &str) -> String {
    for path in [&op["settings"][key], &op["overrides"][key], &op["values"][key], &op["calculated"][key], &op[key]] {
        if !path.is_null() {
            return path.to_string();
        }
    }
    String::new()
}
