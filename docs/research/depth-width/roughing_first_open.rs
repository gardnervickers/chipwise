use std::time::Instant;

use chipwise::{Document, Engine, EngineOptions, Part, PlanControl, PostRequest, SimControl};
use chipwise_cam::{Job, Planner, analyse_step};
use serde_json::json;
use sha2::{Digest, Sha256};

const STEP: &[u8] = include_bytes!("../../../cam/samples/mold.step");

#[test]
fn suggested_mold() {
    let start = Instant::now();
    let part = analyse_step(STEP).unwrap();
    let analyse_s = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let job = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let suggest_s = start.elapsed().as_secs_f64();
    let mut planner = Planner::default();
    let start = Instant::now();
    let plan = planner
        .plan_preview_with_registry(&part, job, chipwise::plan::registry())
        .unwrap();
    let preview_s = start.elapsed().as_secs_f64();
    let paths: Vec<_> = plan
        .programs
        .iter()
        .flat_map(|p| p.toolpaths.iter())
        .collect();
    let ops: Vec<_> = plan
        .job
        .operations
        .iter()
        .map(|op| {
            let outcome = plan
                .operation_outcomes
                .iter()
                .find(|o| o["id"].as_str() == Some(&op.id));
            json!({
                "id": op.id, "kind": op.kind, "name": op.name, "tool_ids": op.tool_ids,
                "status": outcome.map(|o| o["status"].clone()),
                "planning_s": outcome.and_then(|o| o.planning).map(|p| p.time_ms / 1000.0),
                "tool_param": op.params.get("tool"),
            })
        })
        .collect();
    println!(
        "FIRST_OPEN {}",
        json!({
            "case": "suggested-mold", "analyse_s": analyse_s, "suggest_s": suggest_s,
            "preview_s": preview_s, "paths": paths.len(),
            "setup_count": plan.job.setups.len(), "stock": plan.job.stock, "machine": plan.job.machine,
            "path_tools": paths.iter().map(|p| &p.tool.0).collect::<Vec<_>>(),
            "paths_sha256": format!("{:x}", Sha256::digest(serde_json::to_vec(&paths).unwrap())),
            "ops": ops,
        })
    );
}

#[test]
fn authored_mold_em6() {
    use chipwise::job::{OperationTargets, Setup, Stock, Workholding};
    let start = Instant::now();
    let part = Part::from_step(STEP).unwrap();
    let analyse_s = start.elapsed().as_secs_f64();
    let setup = Setup {
        suggest: false,
        ..Default::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    job.add_operation(
        "roughing",
        &setup_id,
        OperationTargets::default(),
        None,
        [("tool".into(), json!("em6"))].into_iter().collect(),
    )
    .unwrap();
    let doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let start = Instant::now();
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let preview_s = start.elapsed().as_secs_f64();
    assert_eq!(plan.toolpaths(&setup_id).len(), 1);
    let mut row = json!({
        "case": "authored-mold-em6", "analyse_s": analyse_s, "preview_s": preview_s,
        "paths": plan.toolpaths(&setup_id).len(), "stock": plan.job().stock,
        "path_tool": plan.toolpaths(&setup_id)[0].tool.0, "diameter_mm": 6.0,
    });
    if std::env::var_os("CW_FIRST_OPEN_VERIFY").is_some() {
        use chipwise_toolpath::{MoveKind, Span};
        use std::collections::BTreeMap;

        let mut path = plan.toolpaths(&setup_id)[0].clone();
        path.op.0 = "mold-em6".into();
        row["path_sha256"] = json!(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&path).unwrap())
        ));
        let mut horizontal_cut_levels = BTreeMap::<i64, usize>::new();
        let mut spans = BTreeMap::<&str, usize>::new();
        for span in &path.spans {
            if let Span::ConstantAxis { moves, .. } = span {
                *spans.entry("axis_moves").or_default() += moves.len();
                for movement in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                    let bounds = movement.curve.bounds();
                    if bounds.max.z - bounds.min.z < 1e-6 {
                        *horizontal_cut_levels
                            .entry((1000. * movement.curve.start().z).round() as i64)
                            .or_default() += 1;
                    }
                }
            } else {
                *spans.entry("other_spans").or_default() += 1;
            }
        }
        row["path_counts"] = json!(spans);
        row["horizontal_cut_levels_mm_milli"] = json!(horizontal_cut_levels);
        let operation = &plan.job().operations[0];
        let parameters = [
            "stepdown_mm",
            "stepover_mm",
            "max_engagement_pct",
            "feed_mm_min",
            "plunge_mm_min",
            "ramp_mm_min",
            "spindle_rpm",
            "radial_allowance_mm",
            "bottom_allowance_mm",
            "floor_z_mm",
        ];
        let effective = parameters
            .into_iter()
            .filter_map(|key| {
                operation
                    .overrides
                    .get(key)
                    .or_else(|| operation.params.get(key)?.get("value"))
                    .or_else(|| operation.calculated.as_ref()?.get(key))
                    .map(|value| (key, value))
            })
            .collect::<BTreeMap<_, _>>();
        row["cutting"] = json!(effective);
        let mut gaps = BTreeMap::<String, (usize, f64, f64)>::new();
        for gap in plan
            .planned()
            .operation_outcomes
            .iter()
            .flat_map(|o| o.adaptive_gaps())
        {
            let entry = gaps.entry(format!("{:?}", gap.reason)).or_default();
            entry.0 += 1;
            entry.1 += gap.area_mm2;
            entry.2 = entry.2.max(gap.area_mm2);
        }
        row["gap_count_area_max"] = json!(gaps);
        let start = Instant::now();
        let verified = engine.verify(&doc, &plan, &SimControl::default()).unwrap();
        row["verify_s"] = json!(start.elapsed().as_secs_f64());
        let start = Instant::now();
        let release = engine
            .evaluate_post(&doc, &plan, &verified, &PostRequest::default())
            .unwrap();
        row["post_s"] = json!(start.elapsed().as_secs_f64());
        let [sim] = verified.setups() else {
            panic!("expected one replayed setup")
        };
        row["motion_s"] = json!(sim.motion().total);
        row["blend_model_s"] = json!(sim.replay().machine_total);
        let stock = sim.stock();
        row["stock_summary"] = json!({
            "remaining_mm3": stock.summary.remaining_mm3,
            "leftover_max_mm": stock.summary.leftover_max_mm,
            "gouge_max_mm": stock.summary.gouge_max_mm,
            "collisions": stock.summary.collisions,
            "posted": sim.posted(),
            "complete": sim.stock_chain_complete(),
            "pitch": stock.grid().pitch,
        });
        row["released"] = json!(
            release
                .files
                .iter()
                .map(|file| {
                    (
                        file.text.lines().count(),
                        format!("{:x}", Sha256::digest(file.text.as_bytes())),
                    )
                })
                .collect::<Vec<_>>()
        );
        row["held"] = json!(release.held.len());
    }
    println!("FIRST_OPEN {row}");
}
