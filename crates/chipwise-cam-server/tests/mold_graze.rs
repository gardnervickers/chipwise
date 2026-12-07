//! Issue #89: Wavefront Adaptive on a saved Mold job placed a rapid on the
//! faced top through a skin of stock its private grid had marked open. The
//! prepared audit caught it (contact 0.0014 mm at X24.86 Y1.20 Z35.18) and
//! refused the toolpath. The stock-opening guard hides that case, so the
//! test switches it off: the real-stock audit must decide the links alone.

use std::{fs, path::Path, process::Command};

use chipwise_gcode_cli::simulate_aligned_program;
use serde_json::Value;

const GUARD_OFF: (&str, &str) = ("CHIPWISE_CAM_OPEN_GUARD_MM", "0");
const WAVEFRONT: &str = "75cfb22d-8afc-4f7a-aff1-be9165c9a34b";

fn cam(args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
        .args(args)
        .env(GUARD_OFF.0, GUARD_OFF.1)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn mold_wavefront_graze_job_plans_and_replays_without_dangers() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let step = manifest.join("../../cam/samples/mold.step");
    let job = manifest.join("tests/fixtures/mold-wavefront-graze.chipwise.json");
    let (step, job) = (step.to_str().unwrap(), job.to_str().unwrap());

    let plan = root.join("plan.json");
    cam(&["plan", step, "--job", job, "--out", plan.to_str().unwrap()]);
    let plan: Value = serde_json::from_slice(&fs::read(plan).unwrap()).unwrap();
    let wavefront = plan["operation_outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|outcome| outcome["id"] == WAVEFRONT)
        .unwrap();
    assert_eq!(wavefront["status"], "planned", "{wavefront}");
    assert!(
        wavefront["errors"]
            .as_array()
            .is_none_or(|errors| errors.is_empty()),
        "{wavefront}"
    );

    let programs = root.join("programs");
    fs::create_dir(&programs).unwrap();
    let aligned = root.join("aligned");
    cam(&[
        "post",
        step,
        "--job",
        job,
        "--post",
        "linuxcnc",
        "--out",
        programs.to_str().unwrap(),
    ]);
    cam(&[
        "aligned-part",
        step,
        "--job",
        job,
        "--out",
        aligned.to_str().unwrap(),
    ]);
    let alignment = aligned.join("alignment.json");
    let mut replayed = 0;
    for program in fs::read_dir(&programs).unwrap() {
        let program = program.unwrap().path();
        let source = fs::read_to_string(&program).unwrap();
        let setup = if source.contains("(PROGRAM Work offset = G54)") {
            "top"
        } else {
            continue;
        };
        let (report, _) = simulate_aligned_program(
            &program,
            Path::new("generic-mill"),
            &alignment,
            setup,
            None,
            None,
        )
        .unwrap();
        let dangers: Vec<_> = report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|problem| problem["severity"] == "error")
            .collect();
        assert!(dangers.is_empty(), "{setup}: {dangers:?}");
        assert_eq!(report["summary"]["gougeMaxMm"], 0.0, "{setup}");
        replayed += 1;
    }
    assert_eq!(replayed, 1, "the top program should be posted and replayed");
}
