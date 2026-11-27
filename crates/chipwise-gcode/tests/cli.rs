use chipwise_gcode::contract::Report;
use std::{path::Path, process::Command};

fn cli(case: &str) -> Command {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/gcode-fixtures/linuxcnc");
    let mut command = Command::new(env!("CARGO_BIN_EXE_chipwise-gcode"));
    command.current_dir(dir.join(case));
    command
}

#[test]
fn check_returns_structured_errors_and_status_one() {
    let output = cli("arc-travel")
        .args([
            "check",
            "program.ngc",
            "--limits",
            "limits.json",
            "--machine",
            "machine.json",
            "--json",
        ])
        .output()
        .expect("run verifier");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report: Report = serde_json::from_slice(&output.stdout).expect("check report");
    let findings = report.findings.expect("check findings");
    let travel = findings
        .iter()
        .find(|finding| finding.code == "travel_exceeded")
        .expect("arc bulge travel finding");
    assert_eq!(travel.xyz.expect("travel witness")[0], 60.0);
    let line = travel.line.expect("travel source line");
    assert!(report.program.segments.iter().any(|segment| {
        segment.line == line
            && segment.arc.is_some()
            && segment.start_machine[0] < 55.0
            && segment.end_machine[0] < 55.0
    }));
}

#[test]
fn verify_returns_both_checks_and_comparison() {
    let output = cli("compare-linearized-arc")
        .args([
            "verify",
            "program.ngc",
            "--limits",
            "limits.json",
            "--planned",
            "planned.json",
            "--machine",
            "machine.json",
            "--json",
        ])
        .output()
        .expect("run verifier");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report: Report = serde_json::from_slice(&output.stdout).expect("verify report");
    assert!(report.findings.expect("verify findings").is_empty());
    let comparison = report.comparison.expect("comparison");
    assert!(comparison.matches);
    assert_eq!(comparison.unmatched_planned, 0);
    assert_eq!(comparison.unmatched_interpreted, 0);
}
