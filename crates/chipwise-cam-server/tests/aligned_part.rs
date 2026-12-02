use std::{fs, path::Path, process::Command};

use chipwise_cam::Job;
use chipwise_gcode_cli::simulate_program;
use serde::Deserialize;
use serde_json::{Value, json};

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
    stock_min: [f64; 3],
    stock_max: [f64; 3],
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

fn simulate(program: &Path, stock: &Path, part: &Path) -> Value {
    simulate_program(program, Path::new("generic-mill"), stock, Some(part))
        .unwrap()
        .0
}

fn gouge_operations(report: &Value) -> impl Iterator<Item = &str> {
    report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "gouge")
        .map(|problem| problem["op"].as_str().unwrap_or("<unknown>"))
}

#[test]
fn default_bracket_aligned_and_shifted_replay() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let step = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/samples/bracket.step");
    let job = root.join("bracket.chipwise.json");
    fs::write(&job, serde_json::to_vec(&Job::default()).unwrap()).unwrap();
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
    let stock = root.join("stock.json");
    let shifted = root.join("shifted.stl");
    for setup in manifest.setups {
        let program = programs.join(format!("bracket-setup{}.ngc", setup.index + 1));
        let source = fs::read_to_string(&program).unwrap();
        let [x, y, z] = setup.stock_size;
        assert!(source.contains(&format!("(PROGRAM Work offset = {})", setup.work_offset)));
        assert!(source.contains(&format!("(PROGRAM Stock = {x:.2} x {y:.2} x {z:.2} mm)")));
        fs::write(
            &stock,
            json!({"min": setup.stock_min, "max": setup.stock_max}).to_string(),
        )
        .unwrap();
        let part = aligned.join(&setup.stl);

        let aligned_report = simulate(&program, &stock, &part);
        let aligned_gouge = aligned_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        if setup.work_offset == "G54" {
            // The STEP models tap-drill holes. Standalone replay compares directly
            // to the mesh, so the intended M5 thread cuts can register as gouges.
            let unexpected: Vec<_> = gouge_operations(&aligned_report)
                .filter(|op| !op.starts_with("Thread mill M5"))
                .collect();
            assert!(
                unexpected.is_empty(),
                "aligned setup {}: {unexpected:?}",
                setup.id
            );
        } else {
            assert_eq!(aligned_gouge, 0.0, "aligned setup {}", setup.id);
        }

        translate_stl_x(&part, &shifted, 0.5);
        let shifted_report = simulate(&program, &stock, &shifted);
        let shifted_gouge = shifted_report["summary"]["gougeMaxMm"].as_f64().unwrap();
        assert!(
            gouge_operations(&shifted_report).any(|op| op == "Mill outside profile")
                && shifted_gouge > aligned_gouge,
            "shifted setup {}: aligned {aligned_gouge}, shifted {shifted_gouge}",
            setup.id
        );
    }
}
