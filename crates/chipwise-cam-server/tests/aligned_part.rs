use std::{fs, path::Path, process::Command};

use chipwise_cam::Job;
use chipwise_gcode_cli::{simulate_aligned_program, simulate_chain};
use serde::Deserialize;
use serde_json::Value;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

#[derive(Deserialize)]
struct Alignment {
    setups: Vec<Setup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Setup {
    id: String,
    index: usize,
    work_offset: String,
    stock_size: [f64; 3],
    stl: String,
}

/// The job's operations as the planner lists them, without their toolpaths,
/// so a test can enable only the cuts it needs before it plans.
fn outlined(part: &chipwise_cam::Part, job: Job) -> Job {
    chipwise_cam::Planner::default()
        .outline(part, job, chipwise_cam::engine::NextRegistry::production())
        .unwrap()
        .job
}

fn cam(args: &[&str]) {
    let output = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn translate_stl_x(source: &Path, destination: &Path, dx: f64) {
    let stl = fs::read_to_string(source).unwrap();
    let shifted = stl.lines().map(|line| {
        if let Some(vertex) = line.trim().strip_prefix("vertex ") {
            let (x, yz) = vertex.split_once(' ').unwrap();
            format!("      vertex {} {yz}\n", x.parse::<f64>().unwrap() + dx)
        } else {
            format!("{line}\n")
        }
    });
    fs::write(destination, shifted.collect::<String>()).unwrap();
}

fn gouge_operations(report: &Value) -> impl Iterator<Item = &str> {
    report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "gouge")
        .map(|problem| problem["op"].as_str().unwrap_or("<unknown>"))
}

/// Post a two-setup part from the CLI, write its aligned parts and replay
/// each program alone, against a shifted part, and as a chain.
/// `top_layer_mm3` is the stock above the part's top face, within its outline.
fn aligned_and_shifted_replay(
    step: &str,
    name: &str,
    job: &Job,
    threads: bool,
    top_layer_mm3: f64,
) {
    let remaining = |report: &Value| report["summary"]["remainingMm3"].as_f64().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let step = Path::new(env!("CARGO_MANIFEST_DIR")).join(step);
    let job_file = root.join(format!("{name}.chipwise.json"));
    fs::write(&job_file, serde_json::to_vec(job).unwrap()).unwrap();
    let job = job_file;
    let programs = root.join("programs");
    fs::create_dir(&programs).unwrap();
    let aligned = root.join("aligned");
    let step = step.to_str().unwrap();
    let job = job.to_str().unwrap();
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

    let manifest: Alignment =
        serde_json::from_slice(&fs::read(aligned.join("alignment.json")).unwrap()).unwrap();
    assert_eq!(fs::read_dir(&programs).unwrap().count(), 2);
    assert_eq!(
        manifest
            .setups
            .iter()
            .map(|setup| setup.work_offset.as_str())
            .collect::<Vec<_>>(),
        ["G54", "G55"]
    );
    let manifest_path = aligned.join("alignment.json");
    let machine = Path::new("generic-mill");
    let shifted = root.join("shifted.stl");
    let mut chain_programs = Vec::new();
    let mut standalone_leftover = 0.0;
    let mut standalone_remaining = 0.0;
    for setup in manifest.setups {
        let program = programs.join(format!("{name}-setup{}.ngc", setup.index + 1));
        let source = fs::read_to_string(&program).unwrap();
        let [x, y, z] = setup.stock_size;
        assert!(source.contains(&format!("(PROGRAM Work offset = {})", setup.work_offset)));
        assert!(source.contains(&format!("(PROGRAM Stock = {x:.2} x {y:.2} x {z:.2} mm)")));
        let part = aligned.join(&setup.stl);
        let simulate = |part| {
            simulate_aligned_program(&program, machine, &manifest_path, &setup.id, None, part)
                .unwrap()
                .0
        };
        let aligned_report = simulate(None);
        let aligned_gouge = aligned_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        let authorized = aligned_report["summary"]["authorizedGougeMaxMm"]
            .as_f64()
            .unwrap();
        assert_eq!(aligned_gouge, 0.0, "aligned setup {}", setup.id);
        if threads && setup.work_offset == "G54" {
            assert!(
                authorized > 0.0,
                "expected positive authorized thread removal"
            );
        }
        standalone_leftover = aligned_report["summary"]["leftoverMaxMm"].as_f64().unwrap();
        standalone_remaining = remaining(&aligned_report);

        // The cut that follows the part's outline is the one a shift moves into it.
        let profile = if threads || setup.index == 0 {
            "Mill outside profile"
        } else {
            "Rough outside wall stock"
        };
        translate_stl_x(&part, &shifted, 0.5);
        let shifted_report = simulate(Some(&shifted));
        let shifted_gouge = shifted_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        assert!(
            gouge_operations(&shifted_report).any(|op| op == profile)
                && shifted_gouge > aligned_gouge,
            "shifted setup {}: aligned {aligned_gouge}, shifted {shifted_gouge}",
            setup.id
        );
        chain_programs.push(program);
    }
    assert!(
        simulate_chain(&manifest_path, machine, &chain_programs[..1], None)
            .unwrap_err()
            .contains("expected 2, found 1")
    );
    let (chain, errors) = simulate_chain(&manifest_path, machine, &chain_programs, None).unwrap();
    assert!(!errors, "{name} should pass the posted replay");
    assert_eq!(chain["summary"]["gougeMaxMm"], 0.0);
    if threads {
        assert_eq!(chain["summary"]["finalLeftoverInScopeMaxMm"], 0.0);
    }
    assert_eq!(chain["perSetup"][1]["stockFit"]["status"], "fits");
    if threads {
        let final_leftover = chain["summary"]["finalLeftoverMaxMm"].as_f64().unwrap();
        eprintln!(
            "{name}: final leftover {final_leftover:.3} mm, standalone bottom {standalone_leftover:.3} mm"
        );
        // The bottom program cannot remove the blank above the part's upper
        // features by itself. The two-sided replay should remove most of it.
        assert!(final_leftover < standalone_leftover / 2.0);
        return;
    }
    // The second setup starts from the stock the first one left, so it can
    // only end with less, and with less than it leaves of a fresh blank by at
    // least the layer that only the first setup faces off the part's top.
    let [first, second] = [0, 1].map(|setup| remaining(&chain["perSetup"][setup]));
    eprintln!("{name}: remaining {first:.0} then {second:.0}, alone {standalone_remaining:.0} mm3");
    assert!(second < first);
    assert!(second < standalone_remaining - top_layer_mm3);
}

#[test]
fn default_bracket_aligned_and_shifted_replay() {
    aligned_and_shifted_replay(
        "../../cam/samples/bracket.step",
        "bracket",
        &Job::default(),
        true,
        0.0,
    );
}

/// The flip coupon is a 40 x 30 x 12 plate with a pocket on each side, so its
/// default job has two setups.
#[test]
fn flip_coupon_aligned_and_shifted_replay() {
    const FLIP: &str = "../../cam/fixtures/coupons/flip.step";
    let step = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(FLIP)).unwrap();
    let part = chipwise_cam::analyse_step(&step).unwrap();
    // Face the top and profile each side. The replay does not need the
    // pockets cut, which takes most of this part's planning time.
    let mut job = outlined(&part, Job::default());
    for operation in &mut job.operations {
        operation.enabled = operation.kind == "outside_profile"
            || operation.kind == "facing" && operation.setup == "top";
    }
    // The default stock stands 1 mm above the 40 x 30 mm top face.
    aligned_and_shifted_replay(FLIP, "flip", &job, false, 40.0 * 30.0 * 1.0);
}

#[test]
fn alignment_records_setup_without_toolpaths() {
    let directory = tempfile::tempdir().unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    // The cube needs no second setup, so the one added here has nothing to cut.
    let mut job = outlined(
        &part,
        Job {
            setups: vec![
                chipwise_cam::Setup::default(),
                chipwise_cam::Setup {
                    id: "bottom".into(),
                    side: "bottom".into(),
                    ..Default::default()
                },
            ],
            ..Job::default()
        },
    );
    for operation in &mut job.operations {
        operation.enabled = operation.kind == "facing";
    }
    let planned = chipwise_cam_server::plan_for_part(&part, "cube.step", job).unwrap();
    let toolpaths = |setup: &str| {
        let program = planned
            .programs
            .iter()
            .find(|program| program.setup == setup);
        program.unwrap().toolpaths.len()
    };
    assert_eq!((toolpaths("top"), toolpaths("bottom")), (1, 0));
    chipwise_cam_server::write_aligned_parts(&part, &planned, directory.path()).unwrap();

    let manifest_path = directory.path().join("alignment.json");
    let manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    assert_eq!(
        manifest["setups"][1],
        serde_json::json!({
            "id": "bottom", "index": 1, "skipped": true, "reason": "No toolpaths to post",
        }),
    );
    assert!(!directory.path().join("bottom.stl").exists());
}

#[test]
fn replay_manifest_keeps_workbench_operation_labels() {
    let directory = tempfile::tempdir().unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    // The label is carried by the first posted operation, so only the facing
    // cut is left enabled.
    let mut job = outlined(&part, Job::default());
    for operation in &mut job.operations {
        operation.enabled = operation.kind == "facing";
    }
    let op_id = &job
        .operations
        .iter()
        .find(|operation| operation.enabled)
        .unwrap()
        .id;
    let saved = serde_json::json!({
        "engine": job,
        "settings": {
            "material": job.material,
            "machine": {"profileId": job.machine},
            "post": "linuxcnc",
            "wcs": "G54",
            "prefs": {},
            "tools": {},
            "origin": {"x": "min", "y": "min", "z": "stockTop"},
            "stock": {"mode": "offset", "sides": 2.0, "top": 1.0, "bottom": 1.0},
        },
        "fixtures": {"items": []},
        "ops": {op_id: {"name": "Face casting (customer datum)"}},
    });
    let bytes = serde_json::to_vec(&saved).unwrap();
    chipwise_cam_server::write_aligned_job_parts(&part, "cube.step", &bytes, directory.path())
        .unwrap();
    let posts =
        chipwise_cam_server::post_job_file_for_part(&part, "cube.step", &bytes, None).unwrap();
    let alignment: Value =
        serde_json::from_slice(&fs::read(directory.path().join("alignment.json")).unwrap())
            .unwrap();
    let first = &alignment["setups"][0]["operations"][0];
    assert_eq!(first["opId"], *op_id);
    let label = first["label"].as_str().unwrap();
    assert_eq!(label, "Face casting  customer datum");
    assert!(posts.files[0].text.contains(&format!("(OP 1: {label} )")));
}
