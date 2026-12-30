use chipwise_cam::spec::OpKind;
use std::{fs, path::Path, process::Command};

use chipwise_cam::Job;
use chipwise_gcode_cli::{simulate_aligned_program, simulate_chain};
use serde::Deserialize;
use serde_json::Value;

#[allow(dead_code)]
#[path = "support/authored.rs"]
mod authored;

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
    let mut authored = chipwise_cam::Planner::default()
        .outline(
            part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(part, job)
                .unwrap(),
            chipwise_cam::engine::NextRegistry::production(),
        )
        .unwrap()
        .job;
    authored::pin_tools(&mut authored);
    authored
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
fn aligned_and_shifted_replay(step: &str, name: &str, job: &Job, top_layer_mm3: f64) {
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
        assert_eq!(aligned_gouge, 0.0, "aligned setup {}", setup.id);
        standalone_remaining = remaining(&aligned_report);

        // The cut that follows the part's outline is the one a shift moves into it.
        let profile = if setup.index == 0 {
            "Mill outside profile"
        } else {
            "Rough outside wall stock"
        };
        translate_stl_x(&part, &shifted, 0.5);
        let shifted_report = simulate(Some(&shifted));
        let shifted_gouge = shifted_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        // The top side's outside profile meets the shifted part; the second
        // side only faces and cleans up, so any gouge there shows the shift.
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
    assert_eq!(chain["perSetup"][1]["stockFit"]["status"], "fits");
    // The second setup starts from the stock the first one left, so it can
    // only end with less, and with less than it leaves of a fresh blank by at
    // least the layer that only the first setup faces off the part's top.
    let [first, second] = [0, 1].map(|setup| remaining(&chain["perSetup"][setup]));
    eprintln!("{name}: remaining {first:.0} then {second:.0}, alone {standalone_remaining:.0} mm3");
    assert!(second < first);
    assert!(second < standalone_remaining - top_layer_mm3);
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
        let outside_cut = operation.kind == OpKind::OutsideProfile
            && matches!(
                operation.name.as_str(),
                "Mill outside profile" | "Rough outside wall stock"
            );
        operation.enabled =
            outside_cut || operation.kind == OpKind::Facing && operation.setup == "top";
    }
    // The default stock stands 1 mm above the 40 x 30 mm top face.
    aligned_and_shifted_replay(FLIP, "flip", &job, 40.0 * 30.0 * 1.0);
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
                    axes: chipwise_cam::SetupAxes::facing("bottom").unwrap(),
                    ..Default::default()
                },
            ],
            ..Job::default()
        },
    );
    for operation in &mut job.operations {
        operation.enabled = operation.kind == OpKind::Facing;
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
        operation.enabled = operation.kind == OpKind::Facing;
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

/// From #154: the aligned-part manifest carries each setup's fixtures, the
/// toolpaths they are in place for and the clearance the setup asks for,
/// and a standalone replay of the posted file checks them. The cube's facing
/// stays clear of its vise, breaks a clearance larger than the cube, and
/// answers only to fixtures in place for it.
#[test]
fn a_standalone_replay_checks_the_setup_fixtures_and_clearance() {
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let step =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/fixtures/step-units/cube-mm.step");
    let step = step.to_str().unwrap();
    let mut job = outlined(
        &part,
        Job {
            setups: vec![chipwise_cam::Setup {
                fixture_clearance: Some(0.5),
                ..Default::default()
            }],
            ..Job::default()
        },
    );
    for operation in &mut job.operations {
        operation.enabled = operation.kind == OpKind::Facing;
    }
    let job_file = root.join("cube.chipwise.json");
    fs::write(&job_file, serde_json::to_vec(&job).unwrap()).unwrap();
    let (programs, aligned) = (root.join("programs"), root.join("aligned"));
    fs::create_dir(&programs).unwrap();
    let job_file = job_file.to_str().unwrap();
    cam(&[
        "post",
        step,
        "--job",
        job_file,
        "--post",
        "linuxcnc",
        "--out",
        programs.to_str().unwrap(),
    ]);
    cam(&[
        "aligned-part",
        step,
        "--job",
        job_file,
        "--out",
        aligned.to_str().unwrap(),
    ]);
    let manifest_path = aligned.join("alignment.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let setup = &manifest["setups"][0];
    assert!(
        setup["fixtures"]
            .as_array()
            .is_some_and(|fixtures| !fixtures.is_empty()),
        "the cube sits in a vise: {setup}"
    );
    assert!(
        !setup["assemblies"].as_array().unwrap().is_empty(),
        "{setup}"
    );
    assert_eq!(setup["fixtureClearanceMm"], 0.5);
    let setup_id = setup["id"].as_str().unwrap().to_owned();
    let program = fs::read_dir(&programs)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut fixture_contacts = |edit: &dyn Fn(&mut Value)| {
        edit(&mut manifest["setups"][0]);
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let (report, _) = simulate_aligned_program(
            &program,
            Path::new("generic-mill"),
            &manifest_path,
            &setup_id,
            None,
            None,
        )
        .unwrap();
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|problem| problem["code"] == "replay.fixture_contact")
            .count()
    };
    assert_eq!(fixture_contacts(&|_| {}), 0);
    assert!(fixture_contacts(&|setup| setup["fixtureClearanceMm"] = 40.0.into()) > 0);
    // Fixtures in place only for another toolpath are not in the facing's way.
    let only_another = |setup: &mut Value| {
        for fixture in setup["fixtures"].as_array_mut().unwrap() {
            fixture["operations"] = serde_json::json!(["another-toolpath"]);
        }
    };
    assert_eq!(fixture_contacts(&only_another), 0);
}

#[test]
fn aligned_target_excludes_stock_and_fixture_in_the_work_frame() {
    use serde_json::json;
    let directory = tempfile::tempdir().unwrap();
    let part =
        chipwise_cam::analyse_step(include_bytes!("../../../cam/fixtures/coupons/bodies.step"))
            .unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"generic-mill",
        "bodies":{"stock":"0.1","fixture":"0.2"},
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[6.,-3.,3.]}}],
        "workholding":"none"
    }))
    .unwrap();
    job.add_operation(
        "facing",
        "top",
        Default::default(),
        None,
        [("tool".into(), json!("em6"))].into_iter().collect(),
    )
    .unwrap();
    let planned = chipwise_cam_server::plan_for_part(&part, "bodies.step", job).unwrap();
    chipwise_cam_server::write_aligned_parts(&part, &planned, directory.path()).unwrap();

    // The stock and lower fixture stay in the manifest. Only the drilled
    // plate, translated once by the work origin, belongs in the target STL.
    let manifest: Value =
        serde_json::from_slice(&fs::read(directory.path().join("alignment.json")).unwrap())
            .unwrap();
    let setup = &manifest["setups"][0];
    assert_eq!(setup["stockMin"], json!([-28., -14., -4.]));
    assert_eq!(setup["stockMax"], json!([16., 20., 8.]));
    assert_eq!(setup["fixtures"][0]["min"], json!([-36., -7., -9.]));
    let stl = fs::read_to_string(directory.path().join(setup["stl"].as_str().unwrap())).unwrap();
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for vertex in stl
        .lines()
        .filter_map(|line| line.trim().strip_prefix("vertex "))
    {
        for (i, v) in vertex.split_whitespace().enumerate() {
            let value = v.parse().unwrap();
            lo[i] = lo[i].min(value);
            hi[i] = hi[i].max(value);
        }
    }
    assert_eq!(lo, [-26., -12., -3.]);
    assert_eq!(hi, [14., 18., 7.]);
}
