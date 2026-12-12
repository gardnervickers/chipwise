use std::{
    env,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use chipwise_report::{build_model, render_html, render_json, render_text, ReportInput};
use serde_json::{json, Value};

const GENERATED_AT: &str = "2026-11-27 14:02";
const INPUTS: &[&str] = &["job", "post", "verify", "tools", "machines", "materials"];
const CASES: &[(&str, usize, &str)] = &[
    ("manifold", 2, "READY TO RUN"),
    ("bracket-clamps", 1, "POSTED — PART INCOMPLETE"),
    ("not-ready", 1, "NOT READY — DO NOT RUN"),
    ("draft", 1, "DRAFT — NOT POSTED"),
    ("disabled-op", 1, "READY TO RUN"),
    ("minimal", 0, "DRAFT — NOT POSTED"),
    ("real-bracket", 1, "POSTED — PART INCOMPLETE"),
    ("real-manifold", 2, "POSTED — PART INCOMPLETE"),
    ("real-mold", 1, "POSTED — PART INCOMPLETE"),
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn read_input(path: &Path) -> ReportInput {
    let mut input = json!({ "generatedAt": GENERATED_AT });
    for key in INPUTS {
        let file = path.join(format!("{key}.json"));
        if file.exists() {
            let data = fs::read(&file).unwrap();
            input[key] = serde_json::from_slice(&data)
                .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        }
    }
    assert!(input.get("job").is_some(), "{}", path.display());
    let mut programs = serde_json::Map::new();
    for file in program_files(path) {
        programs.insert(
            file.file_name().unwrap().to_str().unwrap().into(),
            fs::read_to_string(file).unwrap().into(),
        );
    }
    input["programs"] = Value::Object(programs);
    serde_json::from_value(input).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The report's first six status lines are a presentation limit. They must
/// never truncate the evidence available to a host reading the sheet.
#[test]
fn sheet_holds_survive_the_status_limit_and_expire_with_the_post() {
    let holds: Vec<_> = (0..8)
        .map(|i| {
            json!({
                "type":"blocker", "kind":"fixture", "setup":{"id":"side","name":"Side"},
                "text":"The clamp overlaps the part.",
                "target":{"setup":"side","fixture":format!("jaw-{i}")}
            })
        })
        .collect();
    let mut input = json!({
        "generatedAt": GENERATED_AT,
        "job":{"rev":7,"readiness":{"state":"ready","coverage":{}}},
        "post":{"rev":7,"export":{"state":"blocked","eligible":false,
            "heldBy":holds,"blockedReasons":vec!["The clamp overlaps the part.";8],
            "held":[{"name":"side.nc","setup":"side","holds":holds,"heldBy":holds[0]}]}}
    });
    let sheet = |value: Value| build_model(&serde_json::from_value(value).unwrap());
    let model = sheet(input.clone());
    assert_eq!(model.status.more, Some(2));
    assert_eq!(
        model.checks.iter().filter(|row| row.tag == "Fail").count(),
        2
    );
    let rendered = serde_json::to_value(&model).unwrap();
    let evidence = rendered["holds"].as_array().unwrap();
    assert_eq!(evidence.len(), 8);
    for i in 0..8 {
        let id = format!("jaw-{i}");
        assert!(evidence.iter().any(|row| row["target"]["fixture"] == id));
    }
    input["job"]["rev"] = json!(8);
    let stale = sheet(input);
    assert_eq!(stale.status.class, "draft");
    assert!(serde_json::to_value(stale).unwrap()["holds"]
        .as_array()
        .is_none_or(Vec::is_empty));
}

#[test]
fn every_sheet_uses_evidence_to_separate_coverage_from_diagnostics() {
    use chipwise_finding::{code, Class, Finding, FindingEvidence, Severity};
    let excess = FindingEvidence::from(&Finding::new(
        code::EXCESS,
        Class::Excess,
        Severity::Warning,
    ));
    let thread = FindingEvidence::from(&Finding::new(
        code::THREAD_NOT_CUT,
        Class::Skipped,
        Severity::Note,
    ));
    let input = serde_json::from_value(json!({
        "generatedAt": GENERATED_AT,
        "job": {"rev": 7, "readiness": {"notes": [
            {"kind":"hole","text":"Hidden coverage","targets":[
                {"feature":"holes:1","warningCode":"feature_skipped"}]},
            {"kind":"plan","text":"Unreadable depth","targets":[
                {"feature":"holes:1","warningCode":"thread_depth_unreadable"}]}
        ]}},
        "verify":{"rev":7,"current":true,"problems":[
            {"id":1,"kind":"left","severity":"note","text":"Hidden residual"},
            {"id":2,"kind":"left","severity":"note","text":"Thread missing","code":"replay.thread_not_cut","findingEvidence":thread},
            {"id":4,"kind":"left","severity":"warning","text":"Hidden excess","code":"replay.excess","findingEvidence":excess},
            {"id":3,"kind":"left","severity":"note","text":"Hidden accepted","accepted":true,"acceptanceNote":"Hidden waiver"}
        ]}
    })).unwrap();
    let model = build_model(&input);
    assert_eq!(model.findings, vec![thread]);
    for sheet in [
        render_text(&model),
        render_html(&model),
        render_json(&model),
    ] {
        assert!(!sheet.contains("Hidden"), "coverage leaked into a report");
        assert!(sheet.contains("Unreadable depth"));
        assert_eq!(sheet.matches("Thread missing").count(), 1);
    }
}

#[test]
fn setup_sheet_lists_physical_rotary_positions_per_operation() {
    let input: ReportInput = serde_json::from_value(json!({
        "job": {"setups": [{"ops": [
            {"name": "Top", "readouts": {"rotaryIndex": {"A": 0.0, "C": 0.0}}},
            {"name": "Side", "readouts": {"rotaryIndex": {"C": 370.25, "A": -37.5}}},
            {"name": "Unindexed"}
        ]}]}
    }))
    .unwrap();
    let sheet = build_model(&input);
    let view: Value = serde_json::from_str(&render_json(&sheet)).unwrap();
    let operations = view["setups"][0]["ops"].as_array().unwrap();
    assert_eq!(operations[0]["rotary_index"], json!({"A": 0.0, "C": 0.0}));
    assert_eq!(
        operations[1]["rotary_index"],
        json!({"A": -37.5, "C": 370.25})
    );
    assert!(operations[2].get("rotary_index").is_none());
    let html = render_html(&sheet);
    assert!(html.contains("A0°, C0°"));
    assert!(html.contains("A-37.5°, C370.25°"));
    let text = render_text(&sheet);
    assert!(text.contains("A0 deg, C0 deg"));
    assert!(text.contains("A-37.5 deg, C370.25 deg"));
    assert_text_contract("rotary indexes", &text);
}

#[test]
fn setup_sheet_lists_enabled_workbench_tabs_as_plate_retention() {
    let input: ReportInput = serde_json::from_value(json!({
        "job": {"setups": [{"fixture": "plate", "ops": [
            {"n": 11, "name": "Mill outside profile", "params": {
                "holdingTabs": {"value": true},
                "tabCount": {"value": 4},
                "tabWidth": {"value": 3.0},
                "tabHeight": {"value": 1.0},
                "tabPlacement": {"value": "auto"}
            }},
            {"n": 12, "name": "Profile without tabs", "params": {
                "holdingTabs": {"value": false},
                "tabCount": {"value": 7}
            }},
            {"n": 13, "name": "Disabled profile", "enabled": false, "params": {
                "holdingTabs": {"value": true},
                "tabCount": {"value": 8}
            }}
        ]}]}
    }))
    .unwrap();
    let sheet = build_model(&input);
    let retention: Vec<_> = sheet.setups[0]
        .hold
        .iter()
        .filter(|fact| fact.label == "Retention")
        .map(|fact| fact.value.as_str())
        .collect();
    let description = "4 tabs 3.0 × 1.0 mm, auto evenly (op 11)";
    assert_eq!(retention, [description]);
    assert!(render_html(&sheet).contains(description));
    let text = render_text(&sheet);
    assert!(text.contains(&description.replace('×', "x")));
    assert_text_contract("plate retention", &text);
}

#[test]
fn setup_sheet_prints_each_workholding_assessment_and_preserves_numeric_evidence() {
    let top = json!({
        "classification": "OK",
        "summary": "12.0% support, 20.0 mm CoG margin, 0.0 mm overhang. Face stock, factor 4.20.",
        "supportPercent": 12.0,
        "safetyFactor": 4.2,
        "heaviestOperation": {"id": "face-top"},
    });
    let bottom = json!({
        "classification": "WARN",
        "summary": "1.64% support, 2.9 mm CoG margin, 55.5 mm overhang. Face the flip, factor 1.75.",
        "supportPercent": 1.64,
        "safetyFactor": 1.75,
        "heaviestOperation": {"id": "face-bottom"},
    });
    let input: ReportInput = serde_json::from_value(json!({
        "job": {"setups": [
            {"id": "top", "workholdingAdequacy": top},
            {"id": "bottom", "workholdingAdequacy": bottom},
        ]}
    }))
    .unwrap();
    let sheet = build_model(&input);
    let rendered: Value = serde_json::from_str(&render_json(&sheet)).unwrap();
    assert_eq!(rendered["setups"][0]["workholding_adequacy"], top);
    assert_eq!(rendered["setups"][1]["workholding_adequacy"], bottom);

    let text = render_text(&sheet);
    assert!(text.contains("WORKHOLDING  OK"));
    assert!(text.contains("WORKHOLDING  WARN"));
    assert!(text.contains("55.5 mm overhang"));
    assert!(text.contains("factor 1.75"));
    assert_text_contract("workholding assessment", &text);

    let html = render_html(&sheet);
    assert!(html.contains("<dt>WORKHOLDING</dt><dd><strong>OK</strong>"));
    assert!(html.contains("<dt>WORKHOLDING</dt><dd><strong>WARN</strong>"));
    assert!(html.contains("Face the flip, factor 1.75"));
}

#[test]
fn rotary_workholding_and_the_resolved_zero_reach_both_sheets() {
    let input = serde_json::from_value(json!({"job":{"setups":[
        {"id":"turn","fixture":"none","wcs":"G54","chuck":{"grip":10.,"tailstock":true},
         "chuckCentreline":"Y0 Z0 on the A centreline"},
        {"id":"offset","fixture":"none","wcs":"G55","chuck":{"grip":5.}}
    ]}}))
    .unwrap();
    let sheet = build_model(&input);
    for rendered in [render_text(&sheet), render_html(&sheet)] {
        assert!(rendered.contains("Chuck and tailstock"), "{rendered}");
        assert!(
            rendered.contains("G54 Y0 Z0 on the A centreline"),
            "{rendered}"
        );
        assert!(!rendered.contains("G55 Y0"));
        assert!(!rendered.contains("parallels"));
    }
}

fn program_files(path: &Path) -> impl Iterator<Item = PathBuf> {
    path.read_dir()
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension() == Some(OsStr::new("ngc")))
}

fn assert_text_contract(case: &str, text: &str) {
    for (line_index, line) in text.lines().enumerate() {
        assert!(
            line.bytes().all(|b| b.is_ascii_graphic() || b == b' '),
            "{case} line {} is not printable ASCII: {line}",
            line_index + 1
        );
        assert!(
            line.len() <= 110,
            "{case} line {} exceeds 110 columns: {line}",
            line_index + 1
        );
    }
}

fn assert_html_contract(case: &str, html: &str, setups: usize) {
    let lowercase = html.to_ascii_lowercase();
    for forbidden in ["<script", "@font-face", "@import"] {
        assert!(!lowercase.contains(forbidden), "{case} uses {forbidden}");
    }
    let without_namespaces = lowercase.replace("http://www.w3.org/2000/svg", "");
    for protocol in ["http://", "https://"] {
        assert!(
            !without_namespaces.contains(protocol),
            "{case} uses an external URL"
        );
    }
    for id in ["sheet-status", "overview", "tools", "checks"]
        .into_iter()
        .map(str::to_owned)
        .chain((1..=setups).map(|number| format!("setup-{number}")))
    {
        assert!(
            html.contains(&format!("id=\"{id}\"")),
            "{case} lacks the stable ID {id}"
        );
    }
    assert_eq!(
        html.matches("<article class=\"page\"").count(),
        setups + 1,
        "{case} page count"
    );
}

fn compare_golden(path: &Path, actual: &str) {
    if env::var_os("UPDATE_GOLDEN").as_deref() == Some(OsStr::new("1")) {
        fs::write(path, actual).unwrap();
    } else {
        let expected =
            fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(
            actual == expected,
            "{} differs from the rendered sheet. Run UPDATE_GOLDEN=1 cargo test -p chipwise-report --test setup_sheet",
            path.display()
        );
    }
}

#[test]
fn fixture_goldens_and_output_contracts() {
    for &(case, setups, status) in CASES {
        let path = fixture(case);
        let model = build_model(&read_input(&path));
        let html = render_html(&model);
        let text = render_text(&model);
        let json = render_json(&model);

        assert!(html.contains(status), "{case} HTML status");
        assert!(
            text.contains(&status.replace('—', "-")),
            "{case} text status"
        );
        assert_html_contract(case, &html, setups);
        assert_text_contract(case, &text);
        assert_eq!(
            serde_json::from_str::<Value>(&json).unwrap(),
            serde_json::to_value(&model).unwrap(),
            "{case} JSON must describe the model"
        );
        for (format, output) in [("html", html), ("txt", text), ("json", json)] {
            compare_golden(&path.join(format!("setup-sheet.{format}")), &output);
        }
    }
}

struct OutputDir(PathBuf);

impl OutputDir {
    fn new() -> Self {
        static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
        let base = env::temp_dir();
        loop {
            let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "chipwise-report-test-{}-{sequence}",
                std::process::id()
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", dir.display()),
            }
        }
    }
}

impl Drop for OutputDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn file_cli_writes_the_requested_formats_with_the_part_stem() {
    let path = fixture("bracket-clamps");
    let output_dir = OutputDir::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_chipwise-report"));
    command.arg("setup-sheet");
    for key in INPUTS {
        command
            .arg(format!("--{key}"))
            .arg(path.join(format!("{key}.json")));
    }
    let result = command
        .args(["--generated-at", GENERATED_AT, "--out"])
        .arg(&output_dir.0)
        .args(["--format", "html,txt,json"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );

    let model = build_model(&read_input(&path));
    for (format, expected) in [
        ("html", render_html(&model)),
        ("txt", render_text(&model)),
        ("json", render_json(&model)),
    ] {
        let path = output_dir.0.join(format!("bracket-setup-sheet.{format}"));
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn file_cli_reads_multiple_posted_programs_by_name() {
    let path = fixture("real-manifold");
    let output_dir = OutputDir::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_chipwise-report"));
    command
        .arg("setup-sheet")
        .arg("--job")
        .arg(path.join("job.json"))
        .arg("--post")
        .arg(path.join("post.json"))
        .arg("--verify")
        .arg(path.join("verify.json"));
    for program in program_files(&path) {
        command.arg("--program").arg(program);
    }
    let result = command
        .args(["--generated-at", GENERATED_AT, "--format", "json", "--out"])
        .arg(&output_dir.0)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = fs::read_to_string(output_dir.0.join("manifold-setup-sheet.json")).unwrap();
    assert_eq!(output, render_json(&build_model(&read_input(&path))));
}

#[test]
fn server_cli_skips_optional_404s_and_posts_only_on_request() {
    use std::{
        collections::BTreeSet,
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let output_dir = OutputDir::new();
    let job = fs::read_to_string(fixture("draft").join("job.json")).unwrap();
    let post = json!({
        "rev": 2,
        "files": [{"name": "draft_setup1.nc", "setup": "top", "lines": 42,
            "approachZMm": 14.5, "toolNumbers": [4]}],
        "sections": [{"setup": "top", "op": "op-1", "startLine": 10, "endLine": 20,
            "bottomZMm": -1.25, "heights": {"retract_z_mm": 3, "highest_rapid_z_mm": 15}}],
        "export": {"eligible": true}
    })
    .to_string();
    let application = thread::spawn(move || {
        let mut requests = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(8);
        while requests.len() < 7 && Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(error) => panic!("test HTTP listener: {error}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let request = line
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ");
            requests.push(request.clone());

            let mut length = 0;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            if length != 0 {
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
            }

            let (status, body) = match request.as_str() {
                "GET /api/jobs/draft" => ("200 OK", job.as_str()),
                "POST /api/jobs/draft/post" => ("200 OK", post.as_str()),
                _ => ("404 Not Found", "{}"),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            )
            .unwrap();
        }
        requests
    });

    for (post_now, status) in [(false, "DRAFT - NOT POSTED"), (true, "READY TO RUN")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_chipwise-report"));
        command
            .args(["setup-sheet", "--server", &server, "--job-id", "draft"])
            .args(["--generated-at", GENERATED_AT, "--format", "txt", "--out"])
            .arg(&output_dir.0);
        if post_now {
            command.arg("--post-now");
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let text = fs::read_to_string(output_dir.0.join("draft-setup-sheet.txt")).unwrap();
        assert!(text.contains(status), "server run with post_now={post_now}");
        if post_now {
            assert!(text.contains("Approach Z") && text.contains("14.5 mm"));
            assert!(text.contains("Highest retract Z 3 mm"));
            assert!(text.contains("Highest rapid Z (program) 15 mm"));
            assert!(text.contains("-1.25"));
            assert!(text.contains("Load T4"));
        }
    }

    let requests = application.join().unwrap();
    let gets = BTreeSet::from([
        "GET /api/jobs/draft",
        "GET /api/jobs/draft/verify",
        "GET /api/tools",
    ]);
    assert_eq!(
        requests
            .iter()
            .take(3)
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        gets
    );
    let mut with_post = gets;
    with_post.insert("POST /api/jobs/draft/post");
    assert_eq!(
        requests
            .iter()
            .skip(3)
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        with_post
    );
}
