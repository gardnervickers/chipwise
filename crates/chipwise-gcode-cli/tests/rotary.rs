use chipwise_gcode::contract::MachineConfig;
use chipwise_kinematics::{IDENTITY, for_machine};
use chipwise_sim::{motion::decode_with_tools, playback::configure_controller};
use serde_json::Value;
use std::{
    f64::consts::{PI, TAU},
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

const CYLINDER_RADIUS: f64 = 15.;
const CYLINDER_LENGTH: f64 = 40.;
const BALL_RADIUS: f64 = 2.;
const BALL_CENTER_RADIUS: f64 = 16.;
const HELIX_START: f64 = 4.;
const HELIX_LENGTH_X: f64 = 32.;
const HELIX_ANGLE: f64 = 2. * TAU;
const HELIX_PITCH: f64 = HELIX_LENGTH_X / HELIX_ANGLE;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> PathBuf {
    root().join("cam/gcode-fixtures/linuxcnc/rotary").join(name)
}

fn simulate(program: &Path, stock: &str, part: Option<&Path>) -> Value {
    simulate_with_profile(program, &fixture(stock), part, "pm728vt")
}

fn simulate_with_profile(
    program: &Path,
    stock: &Path,
    part: Option<&Path>,
    profile: &str,
) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_chipwise-gcode"));
    command
        .arg("sim")
        .arg(program)
        .arg("--machine")
        .arg(profile)
        .arg("--stock")
        .arg(stock)
        .arg("--json");
    if let Some(part) = part {
        command.arg("--part").arg(part);
    }
    let output = command.output().unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "sim {} returned {}: {error}\n{}\n{}",
            program.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout),
        )
    });
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "cli_stock {profile} {} {}",
            program.display(),
            report["continuousStock"]
        );
    }
    report
}

fn summary(report: &Value, key: &str) -> f64 {
    report["summary"][key]
        .as_f64()
        .unwrap_or_else(|| panic!("missing summary {key}: {report}"))
}

fn assert_volume(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= expected * 0.03,
        "Removed {actual:.3} mm³, expected {expected:.3} mm³ within 3%"
    );
}

fn marker(program: &Path, phrase: &str) -> u64 {
    (fs::read_to_string(program)
        .unwrap()
        .lines()
        .position(|line| line.contains(phrase))
        .unwrap()
        + 1) as u64
}

#[test]
fn indexed_pockets_remove_stock_from_all_four_faces() {
    let report = simulate(&fixture("indexed.ngc"), "indexed-stock.json", None);
    let remaining = summary(&report, "remainingMm3");
    let stock = 40. * 20. * 20.;
    let pocket = 4. * 4. + 4. * 4. * 3. + PI * 3_f64.powi(2);
    assert_volume(stock - remaining, 4. * pocket);
    assert_eq!(summary(&report, "collisions"), 0.);
    assert_eq!(report["continuousStock"]["clear"], true);
    assert_eq!(report["problems"], serde_json::json!([]));
}

#[test]
fn inverse_time_and_units_per_minute_remove_the_same_two_turn_helix() {
    let stock = PI * CYLINDER_RADIUS.powi(2) * CYLINDER_LENGTH;
    let expected = helical_removal(BALL_CENTER_RADIUS);
    let [g94, g93] = ["helix-g94.ngc", "helix-g93.ngc"]
        .map(|filename| simulate(&fixture(filename), "helix-stock.json", None));
    for report in [&g94, &g93] {
        assert_volume(stock - summary(report, "remainingMm3"), expected);
        assert_eq!(summary(report, "collisions"), 0.);
        assert_eq!(report["continuousStock"]["clear"], true);
        assert_eq!(summary(report, "windingTurns"), 2.);
        assert_eq!(report["problems"], serde_json::json!([]));
    }
    assert_eq!(
        g94["summary"]["remainingMm3"],
        g93["summary"]["remainingMm3"]
    );
    let g94_time = g94["total"].as_f64().expect("G94 program duration");
    let g93_time = g93["total"].as_f64().expect("G93 program duration");
    assert!(g94_time > 106.666);
    assert!(
        g94_time + 1e-8 >= g93_time && g94_time - g93_time < 0.05,
        "G94 {g94_time:.6} s and G93 {g93_time:.6} s exceed the expected acceleration difference"
    );
}

#[test]
fn gouges_and_leftovers_are_classified_against_the_nominal_groove() {
    let temporary = TemporaryDirectory::new();
    let part = temporary.0.join("one-mm-helix.stl");
    write_nominal_part(&part);

    let deep = fixture("helix-gouge.ngc");
    let report = simulate(&deep, "helix-stock.json", Some(&part));
    assert_volume(
        PI * CYLINDER_RADIUS.powi(2) * CYLINDER_LENGTH - summary(&report, "remainingMm3"),
        helical_removal(BALL_CENTER_RADIUS - 0.5),
    );
    let gouge = summary(&report, "gougeMaxMm");
    assert!((0.30..=0.60).contains(&gouge), "{report}");
    let cut_line = marker(&deep, "(deep helical cut)");
    let entry_line = marker(&deep, "(deep entry)");
    let gouges = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "gouge")
        .collect::<Vec<_>>();
    assert!(!gouges.is_empty(), "{report}");
    assert!(
        gouges.iter().all(|problem| {
            [cut_line, entry_line].contains(&problem["line"].as_u64().unwrap_or(0))
                && problem["t"].as_f64().is_some_and(|t| t > 0.)
                && problem["op"] == "Deep helical groove"
        }),
        "{report}"
    );
    assert!(
        gouges.iter().any(|problem| problem["line"] == cut_line),
        "{report}"
    );

    let short = temporary.0.join("partial-helix.ngc");
    let source = fs::read_to_string(fixture("helix-g94.ngc")).unwrap();
    fs::write(&short, source.replace("X36 A720", "X28 A540")).unwrap();
    let report = simulate(&short, "helix-stock.json", Some(&part));
    assert!(summary(&report, "leftoverMaxMm") > 0.7, "{report}");
    assert_eq!(summary(&report, "gougeMaxMm"), 0., "{report}");
    assert!(
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["kind"] == "left"),
        "{report}"
    );
}

#[test]
fn a_rapid_at_depth_reports_contact_on_the_index_line() {
    let program = fixture("helix-rapid.ngc");
    let report = simulate(&program, "helix-stock.json", None);
    assert!(summary(&report, "collisions") > 0., "{report}");
    let line = marker(&program, "(rotary rapid at depth)");
    let problem = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["line"] == line && problem["kind"] == "rapid_into_stock")
        .unwrap_or_else(|| panic!("missing rapid: {report}"));
    assert!(problem["t"].as_f64().is_some_and(|t| t > 0.));
    assert_eq!(problem["op"], "Rapid through stock");
    assert!(problem["volumeMm3"].as_f64().is_some_and(|v| v > 0.));
    let evidence: chipwise_finding::FindingEvidence =
        serde_json::from_value(problem["findingEvidence"].clone()).unwrap();
    assert_eq!(evidence.id, evidence.finding.id());
    assert_eq!(problem["finding"], evidence.id);
    assert_eq!(
        evidence.finding.code,
        chipwise_finding::code::ROTARY_RAPID_INTO_STOCK
    );
    assert_eq!(evidence.finding.class, chipwise_finding::Class::Collision);
    assert_eq!(
        evidence.finding.line,
        problem["line"].as_u64().map(|line| line as usize)
    );
    let at = evidence.finding.at.expect("located rapid");
    assert_eq!(at.frame, chipwise_finding::Frame::Setup);
    assert_eq!(serde_json::json!(at.xyz), problem["xyz"]);
    assert_eq!(evidence.finding.volume_mm3, problem["volumeMm3"].as_f64());
}

#[test]
fn posted_three_axis_facing_still_verifies_without_stock_problems() {
    let program = root().join("cam/gcode-fixtures/linuxcnc/facing/program.ngc");
    // Align the 0.35 mm facing cut to two Z samples so lateral ray quadrature
    // contributes the same removed thickness as the exact Z intersections.
    let stock = serde_json::json!({
        "min": [0, 0, -4.9], "max": [50, 16, 0], "initial": [-12, -8, 30, 0],
        "spacing": 0.175,
        "tools": [{
            "id": "T1", "number": 1, "name": "T1", "kind": "flat_endmill",
            "material": "carbide", "units": "mm", "stickout": 12,
            "geometry": { "diameter": 32, "flute_length": 4, "shank_diameter": 32 },
            "source": { "format": "chipwise" }
        }]
    });
    let stock = stock.to_string();
    let report = simulate_with_profile(&program, Path::new(&stock), None, "generic-mill");
    assert_volume(
        50. * 16. * 4.9 - summary(&report, "remainingMm3"),
        50. * 16. * 0.35,
    );
    assert_eq!(summary(&report, "windingTurns"), 0.);
    assert_eq!(report["continuousStock"]["clear"], true);
    assert_eq!(report["problems"], serde_json::json!([]));
}

#[test]
fn g95_times_known_spindle_and_marks_semantic_stock_contact() {
    let directory = TemporaryDirectory::new();
    let program = directory.0.join("g95.ngc");
    fs::write(
        &program,
        "(OP 1: Thread lead)\nG21 G90 G95\nM3 S600\nG1 Z3 F0.2 (Plunge)\n\
         G1 X5 (SEMANTIC=Link)\nG0 Z5\nM5\nG1 X4\nM2\n",
    )
    .unwrap();
    let tool = |number| {
        serde_json::json!({
            "id":format!("T{number}"),"number":number,"name":"flat","kind":"flat_endmill",
            "material":"carbide","units":"mm","stickout":6,
            "geometry":{"diameter":1,"flute_length":6,"shank_diameter":1},
            "source":{"format":"chipwise"},
        })
    };
    let stock = serde_json::json!({
        "min":[0,0,0],"max":[6,4,4],"initial":[1,2,5,0],"initialTool":42,
        "tools":[tool(42),tool(7)],
    });
    let report = simulate_with_profile(
        &program,
        Path::new(&stock.to_string()),
        None,
        "generic-mill",
    );
    let segments = &report["segments"];
    let links = segments["line"].as_array().unwrap();
    let duration = |line| {
        let i = links.iter().position(|n| n.as_u64() == Some(line)).unwrap();
        assert_eq!(segments["tool"][i], 1, "{report}");
        assert_eq!(segments["op"][i], 0, "{report}");
        segments["t1"][i].as_f64().unwrap() - segments["t0"][i].as_f64().unwrap()
    };
    assert!((duration(5) - 2.).abs() < 1e-8, "{report}");
    assert!(duration(8) > 0.);
    assert_eq!(report["ops"][0]["tool"], "T42");
    assert_eq!(report["tools"][0]["number"], 7);
    assert_eq!(report["tools"][1]["number"], 42);
    let problems = report["problems"].as_array().unwrap();
    // The incoming stock under the withdrawal is precisely where the
    // noncutting feed struck it. That feed cannot establish a cleared
    // route or a surviving interior witness for the return.
    assert_eq!(problems.len(), 3, "{report}");
    let withdrawal = problems.iter().find(|p| p["line"] == 6).unwrap();
    assert_eq!(withdrawal["code"], "replay.stock_uncertain");
    assert_eq!(withdrawal["class"], "inconclusive");
    assert_eq!(withdrawal["severity"], "note");
    assert!(withdrawal["xyz"].is_null());
    assert_eq!(report["continuousStock"]["unresolved"], 1);
    assert_eq!(report["continuousStock"]["contacts"], 1);
    assert_eq!(report["summary"]["collisions"], 1);
    let link = problems.iter().find(|p| p["line"] == 5).unwrap();
    assert_eq!(link["kind"], "collision");
    assert_eq!(link["code"], "replay.noncutting_feed_into_stock");
    assert_eq!(
        link["text"],
        "Cutter contacts stock during a non-cutting feed move"
    );
    let evidence: chipwise_finding::FindingEvidence =
        serde_json::from_value(link["findingEvidence"].clone()).unwrap();
    assert!(evidence.finding.blocks_post() && evidence.finding.dangerous());
    assert_eq!(evidence.finding.body, Some(chipwise_finding::Body::Stock));
    assert_eq!(
        evidence.finding.tool_part,
        Some(chipwise_finding::ToolPart::Cutter)
    );
    assert!(
        problems
            .iter()
            .any(|p| p["line"] == 8 && p["code"] == "controller.feed_per_rev_missing_spindle")
    );
    assert!(problems.iter().all(|p| p.get("source").is_none()));
}

#[test]
fn tcp_head_and_table_preserve_programmed_side_cuts() {
    for (profile, joints, kind) in [
        ("head-b", &["x", "y", "z", "b"][..], "xyzb"),
        ("table-ac", &["x", "y", "z", "a", "c"][..], "table_table"),
    ] {
        let program = fixture(&format!("tcp/{profile}.ngc"));
        let profile_path = fixture(&format!("tcp/{profile}.yaml"));
        let start = Instant::now();
        let report = simulate_with_profile(
            &program,
            &fixture("tcp/side-slot-stock.json"),
            None,
            profile_path.to_str().unwrap(),
        );
        let elapsed = start.elapsed();
        let removed = 20. * 12. * 12. - summary(&report, "remainingMm3");
        assert_volume(removed, 4. * 6. + 4. * PI);
        let problems = report["problems"].as_array().unwrap();
        if kind == "table_table" {
            // C and the spindle coincide in the parked A0 pose. Moving out of
            // that singularity in clearance should report a single warning.
            assert_eq!(problems.len(), 1, "{report}");
            assert_eq!(
                problems[0]["code"], "controller.tcp_singularity",
                "{report}"
            );
            assert_eq!(problems[0]["severity"], "warning", "{report}");
            assert_eq!(problems[0]["line"], marker(&program, "Z19 A0 C0"));
        } else {
            assert!(problems.is_empty(), "{report}");
        }
        assert_eq!(report["joints"], serde_json::json!(joints), "{profile}");
        assert_eq!(report["kinematics"]["kind"], kind, "{profile}");
        assert_eq!(report["timing"], "trapezoid", "{profile}");
        // Every rotary tilts to 90° on the way to the side cut, A or not.
        let by_axis = report["summary"]["windingTurnsByAxis"].as_object().unwrap();
        assert_eq!(by_axis.len(), joints.len() - 3, "{profile}");
        let quarter = |turns: f64| (turns - 0.25).abs() < 1e-8;
        assert!(
            by_axis
                .values()
                .all(|turns| turns.as_f64().is_some_and(quarter)),
            "{profile}: {by_axis:?}"
        );
        assert!(
            quarter(summary(&report, "windingTurns")),
            "{profile}: {}",
            report["summary"]
        );

        let segments = &report["segments"];
        let by_marker = |phrase: &str| {
            let line = marker(&program, phrase);
            segments["line"]
                .as_array()
                .unwrap()
                .iter()
                .position(|actual| *actual == line)
                .unwrap_or_else(|| panic!("{profile}: missing move at line {line}"))
        };
        for (phrase, duration) in [
            ("synchronized TCP tilt", 4.),
            ("three-second TCP plunge", 3.),
            ("six-second TCP side cut", 6.),
        ] {
            let index = by_marker(phrase);
            assert_eq!(segments["interp"][index], 1, "{profile}: {phrase}");
            let actual =
                segments["t1"][index].as_f64().unwrap() - segments["t0"][index].as_f64().unwrap();
            assert!((actual - duration).abs() < 1e-8, "{profile}: {actual} s");
        }

        let tilt = by_marker("synchronized TCP tilt");
        assert_eq!(segments["interp"][tilt], 1, "{profile}");
        let endpoint = |key: &str| {
            let index = tilt * joints.len();
            segments[key].as_array().unwrap()[index..index + joints.len()]
                .iter()
                .map(|word| word.as_f64().unwrap())
                .collect::<Vec<_>>()
        };
        let before = endpoint("from");
        let after = endpoint("to");
        assert_eq!(&before[..3], &[28., -4., 19.]);
        assert_eq!(&after[..3], &[26., -3., 18.]);
        assert!(after[3..].iter().all(|angle| (*angle - 90.).abs() < 1e-8));
        check_compensated_trajectory(&program, &profile_path, kind);
        eprintln!(
            "{profile}: sim CLI {elapsed:.3?}, program {:.6} s, side slot removed {removed:.3} mm³",
            report["total"].as_f64().unwrap(),
        );
    }
}

fn check_compensated_trajectory(program: &Path, profile_path: &Path, kind: &str) {
    let profile = chipwise_tools::load_machine(profile_path).unwrap();
    let machine = for_machine(&profile, IDENTITY).unwrap();
    let initial = [30., 0., 30., 0., 0., 0.];
    let mut config = MachineConfig {
        initial_machine_xyz: [initial[0], initial[1], initial[2]],
        ..MachineConfig::default()
    };
    configure_controller(&mut config, &profile, initial).unwrap();
    let source = fs::read_to_string(program).unwrap();
    let readback = decode_with_tools(
        &source,
        &config,
        machine.as_ref(),
        &[],
        None,
        &[(3, 26.)].into(),
    );
    let tilt_line = marker(program, "synchronized TCP tilt") as usize;
    let tilt = readback.moves.iter().find(|m| m.line == tilt_line).unwrap();
    let midpoint = tilt.physical_joints(machine.as_ref(), 0.5);
    let endpoint = tilt.physical_joints(machine.as_ref(), 1.);
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let (expected_midpoint, expected_endpoint, expected_axis) = if kind == "table_table" {
        // At C90 the endpoint maps to (6,27,18) around (1,2,0), then
        // to (6,-16,31) at A90 about (0,-1,3). Applying both 45° pivot
        // transforms to the interpolated tip gives the midpoint below.
        (
            [1. + 31.5 * q, 9.25 - 12.5 * q, 13.25 + 18.5 * q],
            [6., -16., 31.],
            [0.5, 0.5, q],
        )
    } else {
        // The 26 mm gauge length and 12 mm head pivot offset rotate
        // together. The carriage solves the opposite displacement.
        (
            [27. + 38. * q, -3.5, 18.5 - 38. * (1. - q)],
            [64., -3., -20.],
            [q, 0., q],
        )
    };
    let assert_point = |actual: &[f64], expected: [f64; 3]| {
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-8),
            "{kind}: {actual:?} differs from {expected:?}"
        );
    };
    assert_point(&midpoint[..3], expected_midpoint);
    assert_point(&endpoint[..3], expected_endpoint);
    let pose = tilt.pose(machine.as_ref(), 0.5);
    assert_point(&pose.tip, [27., -3.5, 18.5]);
    assert_point(&pose.axis, expected_axis);
}

/// Integrate the ball's tube in the Frenet frame along the helical centerline.
/// The concave stock boundary clips the radial coordinate at each binormal
/// coordinate. The two end caps together equal one ball intersecting the
/// cylinder. Reversing both the axial and circumferential coordinates about
/// a cap's center preserves the cylinder and interchanges the ball halves.
fn helical_removal(center_radius: f64) -> f64 {
    let speed = center_radius.hypot(HELIX_PITCH);
    let curvature = center_radius / speed.powi(2);
    let step = 2. * BALL_RADIUS / 10_000.;
    let mut area = 0.;
    let mut caps = 0.;
    for i in 0..10_000 {
        let v = -BALL_RADIUS + (f64::from(i) + 0.5) * step;
        let u = (BALL_RADIUS.powi(2) - v.powi(2)).sqrt();
        let hi = u.min(
            (CYLINDER_RADIUS.powi(2) - (v * HELIX_PITCH / speed).powi(2)).sqrt() - center_radius,
        );
        if hi > -u {
            area += hi + u + 0.5 * curvature * (hi.powi(2) - u.powi(2));
        }
        let hi = u.min((CYLINDER_RADIUS.powi(2) - v.powi(2)).sqrt() - center_radius);
        if hi > -u {
            // Primitive of the sphere's axial chord at fixed u and v.
            let slice = |z: f64| z * (u.powi(2) - z.powi(2)).sqrt() + u.powi(2) * (z / u).asin();
            caps += slice(hi) - slice(-u);
        }
    }
    step * (area * speed * HELIX_ANGLE + caps)
}

/// The near radial intersection of each candidate ball with the cylindrical
/// ray. A dense angular search around each turn gives a target mesh independent
/// of the simulator's sweeps and ray grids.
fn nominal_radius(x: f64, theta: f64) -> f64 {
    let half_window = (BALL_RADIUS / BALL_CENTER_RADIUS).asin();
    let mut radial = CYLINDER_RADIUS;
    for turn in -1..=2 {
        let center = theta + f64::from(turn) * TAU;
        let lo = (center - half_window).max(0.);
        let hi = (center + half_window).min(HELIX_ANGLE);
        if lo > hi {
            continue;
        }
        for i in 0..=40 {
            let phi = lo + (hi - lo) * f64::from(i) / 40.;
            let (sine, cosine) = (center - phi).sin_cos();
            let transverse = (BALL_CENTER_RADIUS * sine).powi(2)
                + (x - (HELIX_START + HELIX_PITCH * phi)).powi(2);
            if transverse < BALL_RADIUS.powi(2) {
                let hit = BALL_CENTER_RADIUS * cosine - (BALL_RADIUS.powi(2) - transverse).sqrt();
                radial = radial.min(hit);
            }
        }
    }
    radial
}

fn write_nominal_part(path: &Path) {
    const RINGS: usize = 201;
    const AROUND: usize = 320;
    let mut vertices = Vec::with_capacity(RINGS * AROUND + 2);
    for ring in 0..RINGS {
        let x = CYLINDER_LENGTH * ring as f64 / (RINGS - 1) as f64;
        for sample in 0..AROUND {
            let theta = TAU * sample as f64 / AROUND as f64;
            let radius = nominal_radius(x, theta);
            vertices.push([x, radius * theta.sin(), radius * theta.cos()]);
        }
    }
    let start_center = vertices.len();
    vertices.extend([[0., 0., 0.], [CYLINDER_LENGTH, 0., 0.]]);
    let mut out = BufWriter::new(File::create(path).unwrap());
    out.write_all(&[0; 80]).unwrap();
    out.write_all(&((2 * RINGS * AROUND) as u32).to_le_bytes())
        .unwrap();
    for sample in 0..AROUND {
        let next = (sample + 1) % AROUND;
        for ring in 0..RINGS - 1 {
            let a = ring * AROUND + sample;
            let b = ring * AROUND + next;
            let c = a + AROUND;
            let d = b + AROUND;
            write_triangle(&mut out, [vertices[a], vertices[c], vertices[b]]);
            write_triangle(&mut out, [vertices[b], vertices[c], vertices[d]]);
        }
        let end = (RINGS - 1) * AROUND;
        write_triangle(
            &mut out,
            [vertices[start_center], vertices[sample], vertices[next]],
        );
        write_triangle(
            &mut out,
            [
                vertices[start_center + 1],
                vertices[end + next],
                vertices[end + sample],
            ],
        );
    }
    out.flush().unwrap();
}

fn write_triangle(out: &mut impl Write, vertices: [[f64; 3]; 3]) {
    out.write_all(&[0; 12]).unwrap(); // Normals are derived from winding.
    for component in vertices.into_iter().flatten() {
        out.write_all(&(component as f32).to_le_bytes()).unwrap();
    }
    out.write_all(&[0; 2]).unwrap();
}

struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    fn new() -> Self {
        // The process id separates test runs. A counter separates parallel
        // tests, and AlreadyExists skips folders left by an earlier run.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("chipwise-rotary-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", path.display()),
            }
        }
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
