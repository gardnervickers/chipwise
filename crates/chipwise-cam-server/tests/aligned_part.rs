use std::{fs, path::Path, process::Command};

use chipwise_cam::Job;
use chipwise_gcode_cli::{simulate_aligned_program, simulate_chain};
use serde::Deserialize;
use serde_json::Value;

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

/// Bracket's top and the second side the operator adds; nothing adds it on
/// its own.
fn two_sides() -> Job {
    Job {
        setups: ["top", "bottom"]
            .map(|side| chipwise_cam::Setup {
                id: side.into(),
                side: side.into(),
                secondary_roughing: side == "bottom",
                ..chipwise_cam::Setup::default()
            })
            .into(),
        ..Job::default()
    }
}

#[test]
fn default_bracket_aligned_and_shifted_replay() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let step = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/samples/bracket.step");
    let job = root.join("bracket.chipwise.json");
    fs::write(&job, serde_json::to_vec(&two_sides()).unwrap()).unwrap();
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
    for setup in manifest.setups {
        let program = programs.join(format!("bracket-setup{}.ngc", setup.index + 1));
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
        if setup.work_offset == "G54" {
            assert!(
                authorized > 0.0,
                "expected positive authorized thread removal"
            );
        }
        standalone_leftover = aligned_report["summary"]["leftoverMaxMm"].as_f64().unwrap();

        translate_stl_x(&part, &shifted, 0.5);
        let shifted_report = simulate(Some(&shifted));
        let shifted_gouge = shifted_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        // The top side's outside profile meets the shifted part; the second
        // side only faces and cleans up, so any gouge there shows the shift.
        assert!(
            (setup.work_offset != "G54"
                || gouge_operations(&shifted_report).any(|op| op == "Mill outside profile"))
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
    assert!(!errors, "bracket should pass the posted replay");
    assert_eq!(chain["summary"]["gougeMaxMm"], 0.0);
    assert_eq!(chain["summary"]["finalLeftoverInScopeMaxMm"], 0.0);
    assert_eq!(chain["perSetup"][1]["stockFit"]["status"], "fits");
    let final_leftover = chain["summary"]["finalLeftoverMaxMm"].as_f64().unwrap();
    eprintln!(
        "Bracket final leftover {final_leftover:.3} mm, standalone bottom {standalone_leftover:.3} mm"
    );
    // The bottom program cannot remove the blank above the bracket's upper
    // features by itself. The two-sided replay should remove most of it.
    assert!(final_leftover < standalone_leftover / 2.0);
}

#[test]
fn alignment_records_setup_without_toolpaths() {
    let directory = tempfile::tempdir().unwrap();
    let step = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/samples/bracket.step");
    let part = chipwise_cam::analyse_step(&fs::read(step).unwrap()).unwrap();
    // The operator's second side: nothing adds it on its own.
    let mut planned =
        chipwise_cam_server::plan_for_part(&part, "bracket.step", two_sides()).unwrap();
    let bottom = planned
        .programs
        .iter_mut()
        .find(|program| program.setup == "bottom")
        .unwrap();
    bottom.toolpaths.clear();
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
    let step = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/samples/bracket.step");
    let part = chipwise_cam::analyse_step(&fs::read(step).unwrap()).unwrap();
    let planned =
        chipwise_cam_server::plan_for_part(&part, "bracket.step", Job::default()).unwrap();
    let op_id = &planned.programs[0].toolpaths[0].op.0;
    let saved = serde_json::json!({
        "engine": planned.job,
        "settings": {
            "material": planned.job.material,
            "machine": {"profileId": planned.job.machine},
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
    chipwise_cam_server::write_aligned_job_parts(&part, "bracket.step", &bytes, directory.path())
        .unwrap();
    let posts =
        chipwise_cam_server::post_job_file_for_part(&part, "bracket.step", &bytes, None).unwrap();
    let alignment: Value =
        serde_json::from_slice(&fs::read(directory.path().join("alignment.json")).unwrap())
            .unwrap();
    let first = &alignment["setups"][0]["operations"][0];
    assert_eq!(first["opId"], *op_id);
    let label = first["label"].as_str().unwrap();
    assert_eq!(label, "Face casting  customer datum");
    assert!(posts.files[0].text.contains(&format!("(OP 1: {label} )")));
}
