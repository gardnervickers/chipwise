use crate::{Job, Operation, Part, Planned, Planner, Setup, analyse_step};
use camlib::motion::MoveKind;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn sample_job(bytes: &[u8], keep: impl Fn(&Operation) -> bool) -> (Part, Job) {
    let part = analyse_step(bytes).unwrap();
    let mut job = Job {
        setups: vec![Setup::default()],
        ..Job::default()
    };
    let stock = job.stock.bounds(part.bbox).unwrap();
    let options = crate::plan::Options {
        stock: Some(stock),
        setups: crate::settings::effective_setups(&job),
        finish_outer: crate::settings::has_side_stock(part.bbox, stock, "top"),
        tap_threads: true,
        ..Default::default()
    };
    let mut recognized = crate::plan::plan(&part.analysis, Some(&part.mesh), &options).unwrap();
    crate::normalize_operations(&mut recognized, &mut job, part.bbox).unwrap();
    for operation in &mut job.operations {
        operation.enabled = keep(operation);
    }
    (part, job)
}

const MOLD: &[u8] = include_bytes!("../../../../cam/samples/mold.step");
const MANIFOLD: &[u8] = include_bytes!("../../../../cam/samples/manifold.step");

fn post_and_check(planned: &Planned, part: &str, challenge: &str) -> String {
    let program = &planned.programs[0];
    let code = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&program.program, &planned.effective_post_options)
        .unwrap()
        .text;
    let path = std::env::temp_dir().join(format!("chipwise-floor-{}.ngc", uuid::Uuid::new_v4()));
    fs::write(&path, &code).unwrap();
    let checker = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/acceptance/check_ngc.py");
    let stock = ["min", "max"]
        .into_iter()
        .flat_map(|axis| planned.plan["setups"][0]["stock"][axis].as_array().unwrap())
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let result = Command::new("python3")
        .arg(checker)
        .arg(&path)
        .args([
            "--part",
            part,
            "--challenge",
            challenge,
            &format!("--stock={stock}"),
        ])
        .output()
        .unwrap();
    fs::remove_file(path).unwrap();
    assert!(
        matches!(result.status.code(), Some(0 | 2)),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    code
}

#[test]
fn mold_floor_uses_large_flat_tool_and_local_rest_cleanup() {
    let (part, mut job) = sample_job(MOLD, |op| {
        matches!(op.kind.as_str(), "facing" | "roughing") || op.name == "Finish floor Z-11"
    });
    job.tools.shortest_stickout = Some(true);
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let floor = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "flat_finish" && op.name == "Finish floor Z-11")
        .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
    let [main, rest] = floor.regions.as_slice() else {
        panic!(
            "expected a large tool and local rest pass, got {:?}",
            floor.regions
        );
    };
    assert_eq!(main.tool.as_deref(), Some("em12"));
    assert_eq!(main.status, "generated", "{main:?}");
    assert!(
        main.reason
            .as_deref()
            .is_some_and(|note| note.contains("Stock simulation verified open vertical approaches")),
        "the floor perimeter must have a checked entry: {main:?}"
    );
    assert!(matches!(rest.status.as_str(), "generated" | "warning"), "{rest:?}");
    if rest.status == "warning" {
        assert!(rest.reason.as_deref().is_some_and(|note| {
            note.contains("paths with no clear plunge or checked ramp")
        }), "{rest:?}");
    }
    assert_ne!(main.tool, rest.tool);
    assert!((6. ..=8.4).contains(&main.params["stepover_mm"]["value"].as_f64().unwrap()));
    let mut lengths = [0.; 2];
    for m in planned.programs[0]
        .motions
        .iter()
        .filter(|m| m.operation == floor.id && m.kind == MoveKind::Cut)
    {
        let [a, b] = [m.curve.start(), m.curve.end()];
        lengths[usize::from(Some(m.tool.as_str()) == rest.tool.as_deref())] +=
            (a[0] - b[0]).hypot(a[1] - b[1]);
    }
    assert!(0. < lengths[1] && lengths[1] < lengths[0], "{lengths:?}");
    let ngc = post_and_check(&planned, "mold", "finish-ra");
    assert!(ngc.contains("D=12"));
}

#[test]
fn manifold_roughing_engagement_cap_does_not_limit_floor_stepover() {
    let (part, mut job) = sample_job(MANIFOLD, |op| {
        matches!(op.kind.as_str(), "facing" | "roughing")
            || matches!(
                op.name.as_str(),
                "Finish floor Z-23" | "Finish pocket wall Z-23"
            )
    });
    job.prefs.pocket_roughing = Some("adaptive".into());
    job.prefs.max_engagement_pct = Some(12.);
    let library = crate::cutting::default_library();
    let mut tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "em6")
        .unwrap()
        .clone();
    tool["flute_length"] = serde_json::json!(24.);
    job.tool_library.tools.push(tool);
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let rough = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "roughing")
        .unwrap();
    assert_eq!(rough.params["max_engagement_pct"]["value"], 12.);
    assert_eq!(rough.params["max_engagement_pct"]["source"], "job");
    assert!(rough.params["stepover_mm"]["value"].as_f64().unwrap() <= 12. * 0.12 + 1e-6);
    let floor_z = planned.plan["setups"][0]["part_bounds"]["max"][2]
        .as_f64()
        .unwrap()
        - 22.;
    let floor = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "flat_finish" && op.name == format!("Finish floor Z{floor_z}"))
        .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
    let params = floor.regions.first().map_or_else(
        || floor.params.as_object().unwrap(),
        |region| &region.params,
    );
    assert!(!params.contains_key("max_engagement_pct"));
    assert!(
        params["stepover_mm"]["value"].as_f64().unwrap() > 12. * 0.5,
        "{params:?}"
    );
    let wall = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == "wall_finish" && op.name == format!("Finish pocket wall Z{floor_z}"))
        .unwrap();
    assert_eq!(wall.params["radial_allowance_mm"]["value"], 0.);
    assert_eq!(wall.status.as_deref(), Some("generated"));
    let ngc = post_and_check(&planned, "manifold", "adaptive");
    assert!(ngc.contains("M6"));
}
