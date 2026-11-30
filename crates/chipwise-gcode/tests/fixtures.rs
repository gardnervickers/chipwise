use chipwise_gcode::{
    contract::{Limits, MachineConfig, PlannedProgram, Tolerances},
    linuxcnc::interpret,
    verify,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/gcode-fixtures")
}

fn directories(path: &Path) -> Vec<PathBuf> {
    let mut children: Vec<_> = fs::read_dir(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .map(|entry| entry.expect("fixture directory entry"))
        .filter(|entry| entry.file_type().expect("fixture file type").is_dir())
        .map(|entry| entry.path())
        .collect();
    children.sort();
    children
}

fn cases() -> Vec<PathBuf> {
    let cases: Vec<_> = directories(&fixtures_root())
        .iter()
        .flat_map(|post| directories(post))
        // Rotary fixtures exercise the simulator with stock and tools.
        .filter(|case| !case.ends_with("linuxcnc/rotary"))
        .collect();
    assert!(!cases.is_empty(), "no golden cases found");
    cases
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> T {
    serde_json::from_str(&read_text(path))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn optional_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    path.try_exists()
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .then(|| read_json(path))
}

// Trigonometric results can differ slightly between platforms. Keep integer,
// string and structural comparisons exact, and allow only floating-point noise.
fn assert_json(actual: &Value, expected: &Value, path: &str) {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            assert_eq!(actual.len(), expected.len(), "fields at {path}");
            for (key, value) in expected {
                let path = format!("{path}/{key}");
                assert_json(
                    actual.get(key).unwrap_or_else(|| panic!("missing {path}")),
                    value,
                    &path,
                );
            }
        }
        (Value::Array(actual), Value::Array(expected)) => {
            assert_eq!(actual.len(), expected.len(), "array length at {path}");
            for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                assert_json(actual, expected, &format!("{path}/{index}"));
            }
        }
        (Value::Number(actual), Value::Number(expected))
            if actual.is_f64() && expected.is_f64() =>
        {
            let actual = actual.as_f64().expect("finite JSON number");
            let expected = expected.as_f64().expect("finite JSON number");
            assert!(
                (actual - expected).abs() <= 1e-10 * expected.abs().max(1.0),
                "{path}: expected {expected}, got {actual}"
            );
        }
        _ => assert_eq!(actual, expected, "{path}"),
    }
}

#[test]
fn golden_reports() {
    let update = std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1");
    for case in cases() {
        let source = read_text(&case.join("program.ngc"));
        let limits: Limits = read_json(&case.join("limits.json"));
        let machine: MachineConfig = optional_json(&case.join("machine.json")).unwrap_or_default();
        let planned: Option<PlannedProgram> = optional_json(&case.join("planned.json"));
        let report = verify(
            &source,
            &machine,
            &limits,
            planned.as_ref(),
            &Tolerances::default(),
        );
        let expected_path = case.join("expected.json");
        if update {
            let mut json = serde_json::to_string_pretty(&report).expect("serialize report");
            json.push('\n');
            fs::write(&expected_path, json)
                .unwrap_or_else(|error| panic!("{}: {error}", expected_path.display()));
        } else {
            let actual = serde_json::to_value(&report).expect("serialize report");
            let expected = read_json(&expected_path);
            assert_json(&actual, &expected, &expected_path.display().to_string());
        }
    }
}

#[test]
fn dropped_and_garbled_fixture_lines_never_panic() {
    const GARBAGE: &[&str] = &[
        "(",
        "/ g . . 4 x-",
        "N184467440737095516160 G0",
        "g83 x1 z-90000000 q.000000000000001 r0",
        "G91 X-0. Y+1.234",
        "G02 X.5 I000 P999999999999",
        "G41 D99",
        "O<bad> call [#3]",
        "α ⚙ \0",
        "S M-",
    ];
    let mut random = 0x1a2b_3c4du32;
    for case in cases() {
        let source = read_text(&case.join("program.ngc"));
        let machine: MachineConfig = optional_json(&case.join("machine.json")).unwrap_or_default();
        let limits: Limits = read_json(&case.join("limits.json"));
        let planned: Option<PlannedProgram> = optional_json(&case.join("planned.json"));
        for _ in 0..48 {
            let mut mutated = String::new();
            for line in source.lines() {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                match (random >> 24) % 13 {
                    0 => continue,
                    1 | 2 => mutated.push_str(GARBAGE[(random as usize >> 8) % GARBAGE.len()]),
                    _ => mutated.push_str(line),
                }
                mutated.push('\n');
            }
            let _ = verify(
                &mutated,
                &machine,
                &limits,
                planned.as_ref(),
                &Tolerances::default(),
            );
        }
        for invalid in GARBAGE {
            let _ = interpret(invalid, &machine);
        }
    }
}
