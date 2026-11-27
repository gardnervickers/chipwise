use chipwise_tools::{Issue, QueryReport, Severity};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn cli(args: &[&str]) -> Value {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let result = Command::new(env!("CARGO_BIN_EXE_chipwise-tools"))
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{args:?} failed: {}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let response: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(response["ok"], true);
    response
}

#[test]
fn real_tool_table_validates_and_yields_provisional_cutters() {
    let out = std::env::temp_dir().join(format!(
        "chipwise-tools-linuxcnc-{}.json",
        std::process::id()
    ));
    let library = out.to_str().unwrap();
    let imported = cli(&[
        "import",
        "--from",
        "linuxcnc",
        "tests/fixtures/mill-config/tool.tbl",
        "--out",
        library,
    ]);
    let validated = cli(&["validate", library, "--machine", "generic-mill"]);
    let pocket = cli(&[
        "query",
        library,
        "--machine",
        "generic-mill",
        "--feature",
        r#"{"kind":"pocket","min_corner_radius":3,"depth":10,"floor_width":20}"#,
    ]);
    let blind_hole = cli(&[
        "query",
        library,
        "--machine",
        "generic-mill",
        "--feature",
        r#"{"kind":"hole","diameter":6,"depth":10,"through":false}"#,
    ]);
    fs::remove_file(out).unwrap();

    assert_eq!(imported["library"]["tools"].as_array().unwrap().len(), 89);
    let issues: Vec<Issue> = serde_json::from_value(validated["issues"].clone()).unwrap();
    assert!(issues
        .iter()
        .all(|issue| issue.severity == Severity::Warning));
    assert_eq!(
        issues
            .iter()
            .filter(|issue| issue.field == "geometry.tip_angle")
            .count(),
        16
    );

    let pocket: QueryReport = serde_json::from_value(pocket).unwrap();
    assert_eq!(pocket.candidates.len(), 6);
    assert_eq!(pocket.rejections.len(), 83);
    for id in ["t13", "t24", "t25", "t26"] {
        let candidate = pocket
            .candidates
            .iter()
            .find(|tool| tool.tool_id == id)
            .unwrap();
        assert!(candidate.limits.stickout.is_none());
        assert!(candidate.limits.max_reachable_depth.is_none());
        assert!(candidate
            .limits
            .reach_warning
            .as_deref()
            .is_some_and(|warning| warning.contains("installed stickout is unknown")));
        assert_eq!(candidate.limits.required_depth, 10.25);
    }
    let stepdown = pocket
        .candidates
        .iter()
        .find(|tool| tool.tool_id == "t24")
        .unwrap();
    assert!(stepdown
        .reasons
        .iter()
        .any(|reason| reason.contains("axial stepdowns")));

    let blind_hole: QueryReport = serde_json::from_value(blind_hole).unwrap();
    assert_eq!(blind_hole.candidates.len(), 1);
    let drill = &blind_hole.candidates[0];
    assert_eq!(drill.tool_id, "t11");
    assert!(!drill
        .limits
        .reach_warning
        .as_deref()
        .unwrap()
        .contains("point angle"));
}
