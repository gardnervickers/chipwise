use std::time::Instant;

use chipwise_toolpath::MoveKind;

use super::*;
use crate::{Job, analyse_step, effective_tool_library, engine};

const SAMPLES: [(&str, &[u8], usize, usize); 3] = [
    (
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
        2,
        1,
    ),
    (
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
        6,
        6,
    ),
    (
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
        0,
        0,
    ),
];

#[test]
fn wall_finish_default_sample_operations_on_precleared_stock() {
    const WALL_PLAN_BUDGET_MS: f64 = 5_000.0;
    let enforce_budget = std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|v| v == "1");
    let registry = engine::NextRegistry::production();
    let cancellation = chipwise_camcore::pipeline::CancellationToken::default();
    let mut checked_blank = false;
    for (sample, step, expected_walls, expected_generated) in SAMPLES {
        let part = analyse_step(step).unwrap();
        let default_job = crate::Planner::default()
            .plan_preview_with_registry(&part, Job::default(), &engine::NextRegistry::default())
            .unwrap();
        let job = &default_job.job;
        let stock_bounds = job.stock.bounds(part.bbox).unwrap();
        let library = effective_tool_library(job).unwrap();
        let machine = job.machine_overrides.resolve(&job.machine).unwrap();
        let chain_geometry = engine::ChainGeometry::default();
        let mut count = 0;
        let mut generated = 0;
        for setup in default_job.plan["setups"].as_array().unwrap() {
            for target in setup["operations"].as_array().unwrap() {
                if target["kind"] != "wall_finish" || target["enabled"] != true {
                    continue;
                }
                count += 1;
                let operation = job
                    .operations
                    .iter()
                    .find(|op| target["id"] == op.id)
                    .unwrap();
                let legacy_shoulder = match (sample, operation.name.as_str()) {
                    ("bracket", "Finish stepped shoulder Z-11") => Some("7bb61e3b73327b70"),
                    ("bracket", "Finish stepped shoulder Z-18") => Some("1d3ec655d9dc1d40"),
                    ("manifold", "Finish stepped shoulder Z-7") => Some("ab76a849c9c21218"),
                    _ => None,
                };
                if let Some(suffix) = legacy_shoulder {
                    assert_eq!(operation.id, format!("top-wall_finish-{suffix}"));
                }
                let floor = target["floor_z"].as_f64().unwrap();
                let stock = engine::next_floor::tests::precleared_stock(
                    stock_bounds,
                    setup,
                    floor,
                    job.finish_tolerance_mm,
                );
                let plan = |stock: &engine::stock::JobStock| {
                    engine::run(
                        registry.planner(&operation.kind).unwrap(),
                        operation,
                        target,
                        engine::JobInputs {
                            part: &part,
                            job,
                            stock_bounds,
                            library: &library,
                            machine: &machine,
                            setup,
                            operation_setup: None,
                            index: None,
                            chain_geometry: &chain_geometry,
                            cache_scope: None,
                            production: false,
                            contact_backend: Default::default(),
                            cancellation: &cancellation,
                        },
                        stock,
                    )
                };
                let start = Instant::now();
                let result = plan(&stock);
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                let report = match result {
                    Ok(planned) => {
                        generated += 1;
                        let path = planned.path.unwrap();
                        assert!(
                            matches!(path.spans[0], Span::Event(MachineEvent::Spindle { rpm, .. }) if rpm > 0.0)
                        );
                        assert!(path.cutting_length() > 0.0);
                        assert!(path.spans.iter().any(|span| match span {
                            Span::ConstantAxis { moves, .. } =>
                                moves.iter().any(|motion| motion.kind == MoveKind::Lead
                                    && matches!(motion.curve, chipwise_geom::Curve3::Arc { .. })),
                            _ => false,
                        }));
                        let readout = &planned.execution.unwrap().readouts["wallFinish"];
                        assert!(
                            readout["bands"]
                                .as_array()
                                .is_some_and(|bands| !bands.is_empty())
                        );
                        if !checked_blank {
                            let blank =
                                engine::stock::JobStock::new(stock_bounds, job.finish_tolerance_mm);
                            let error = plan(&blank)
                                .err()
                                .expect("An untouched pocket must refuse wall finishing");
                            let diagnostic = error.diagnostic(setup);
                            assert_eq!(diagnostic["code"], "finish_stock", "{error}");
                            assert_eq!(diagnostic["at"]["frame"], "setup", "{diagnostic}");
                            let detail = diagnostic["detail"].as_str().unwrap();
                            assert!(
                                detail.starts_with("Incoming stock stands ")
                                    && detail.contains(" mm")
                                    && detail.contains("Rough this first"),
                                "{diagnostic}"
                            );
                            checked_blank = true;
                        }
                        json!({"status":"generated","cut_mm":path.cutting_length(),"tool":path.tool.0,"wallFinish":readout})
                    }
                    Err(error) => {
                        let diagnostic = error.diagnostic(setup);
                        assert_eq!(diagnostic["code"], "wall_corner_fit", "{sample}: {error}");
                        assert_eq!(
                            (sample, operation.name.as_str()),
                            ("bracket", "Finish stepped shoulder Z-11")
                        );
                        json!({"status":"refused","reason":error.to_string(),"diagnostic":diagnostic})
                    }
                };
                eprintln!(
                    "{}",
                    json!({"sample":sample,"setup":operation.setup,"wall":operation.name,"plan_ms":elapsed_ms,"result":report})
                );
                if enforce_budget {
                    assert!(
                        elapsed_ms < WALL_PLAN_BUDGET_MS,
                        "{sample}: {} took {elapsed_ms:.1} ms",
                        operation.name
                    );
                }
            }
        }
        assert_eq!(
            (count, generated),
            (expected_walls, expected_generated),
            "{sample}"
        );
    }
    assert!(checked_blank, "No wall planned on pre-cleared stock");
}
