//! Capture the geometry templates used by planner outlines and their normalization.

use std::path::Path;

use super::*;
use crate::engine::NextRegistry;

#[path = "stable_json.rs"]
mod stable_json;

/// Rows of the mold top flat finish, which follows platform-dependent
/// curved-face triangulation (see the cross-platform triangulation and
/// flat-finish investigation). Only their summary `sum` and `absSum` are
/// skipped.
const KNOWN_CROSS_PLATFORM: &[&str] = &[
    "mold/default/top/template/3/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/default/top/normalized/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/auto-chamfer/top/template/3/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/auto-chamfer/top/normalized/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/rigid-tap-on/top/template/3/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/rigid-tap-on/top/normalized/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/rigid-tap-off/top/template/3/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/rigid-tap-off/top/normalized/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/explicit-setups/top/template/3/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/explicit-setups/top/normalized/top-flat_finish-c4c5dd7eb1aa8c2b",
];

const SAMPLES: [(&str, &[u8]); 3] = [
    (
        "bracket",
        include_bytes!("../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../cam/samples/manifold.step"),
    ),
    ("mold", include_bytes!("../../../../cam/samples/mold.step")),
];

fn record_job(
    rows: &mut Vec<Value>,
    sample: &str,
    variant: &str,
    part: &Part,
    job: Job,
) -> Job {
    // A job with nothing named cuts every candidate.
    let mut job = if job.operations.is_empty() {
        crate::test_jobs::outlined_with_candidates(part, job, NextRegistry::production())
    } else {
        job
    };
    let outline = Planner::default()
        .outline(part, job.clone(), NextRegistry::production())
        .unwrap();
    let case = format!("{sample}/{variant}");
    for setup in outline.setup_geometry["setups"].as_array().unwrap() {
        let setup_id = setup["id"].as_str().unwrap();
        for (index, template) in setup["operations"].as_array().unwrap().iter().enumerate() {
            let kind = template["kind"].as_str().unwrap();
            let id = operation_id(setup_id, kind, template);
            rows.push(json!({
                "case": format!("{case}/{setup_id}/template/{index}/{id}"),
                "kind": kind,
                "result": stable_json::record(template),
            }));
        }
    }

    // Normalize the raw outline templates separately, before stock and tool
    // planning can add statuses or modify the operation's calculated values.
    let mut geometry = (*outline.setup_geometry).clone();
    let library = effective_tool_library(&job).unwrap();
    let tools = job::Library::new(&library).unwrap();
    let (outcomes, suggestions) =
        normalize_operations(&mut geometry, &mut job, part, Some(&tools)).unwrap();
    let targets: HashMap<_, _> = geometry["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .map(|target| (target["id"].as_str().unwrap(), target))
        .collect();
    for operation in &job.operations {
        let target = targets
            .get(operation.id.as_str())
            .copied()
            .unwrap_or(&Value::Null);
        rows.push(json!({
            "case": format!("{case}/{}/normalized/{}", operation.setup, operation.id),
            "kind": operation.kind,
            "result": {
                "operation": stable_json::record(&json!(operation)),
                "geometry": stable_json::record(target),
                "outcome": outcomes[&operation.id],
                "suggested": suggestions.contains(&operation.id),
            },
        }));
    }
    job
}

#[test]
fn plan_template_capture_matches_the_golden() {
    let mut rows = Vec::new();
    for (sample, bytes) in SAMPLES {
        let part = analyse_step(bytes).unwrap();
        record_job(&mut rows, sample, "default", &part, Job::default());

        let mut deburr = Job::default();
        deburr.prefs.auto_chamfer = true;
        record_job(&mut rows, sample, "auto-chamfer", &part, deburr);

        let mut rigid_on = Job::default();
        rigid_on.machine_overrides.rigid_tap = Some(true);
        let tapped = record_job(&mut rows, sample, "rigid-tap-on", &part, rigid_on);
        let mut rigid_off = Job::default();
        rigid_off.machine_overrides.rigid_tap = Some(false);
        // Replan saved automatic taps when the machine loses rigid tapping.
        rigid_off.operations = tapped
            .operations
            .into_iter()
            .filter(|op| op.kind == "tap")
            .collect();
        let had_tap = !rigid_off.operations.is_empty();
        let milled = record_job(&mut rows, sample, "rigid-tap-off", &part, rigid_off);
        if sample != "mold" {
            assert!(had_tap, "{sample} must exercise automatic tapping");
            assert!(milled.operations.iter().any(|op| op.kind == "thread"));
            assert!(milled.operations.iter().all(|op| op.kind != "tap"));
        }

        let explicit = Job {
            setups: vec![
                Setup::default(),
                Setup {
                    id: "bottom".into(),
                    side: "bottom".into(),
                    fixture: Some(SetupFixture::Vise),
                    secondary_roughing: true,
                    ..Setup::default()
                },
            ],
            ..Job::default()
        };
        record_job(&mut rows, sample, "explicit-setups", &part, explicit);
    }
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plan_template_capture.json");
    stable_json::check_golden(&path, "plan template", &rows, KNOWN_CROSS_PLATFORM);
}
