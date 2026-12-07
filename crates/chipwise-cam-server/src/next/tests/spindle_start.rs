use super::*;

/// Every posted feed move of the default Bracket program runs with the
/// spindle on at a positive speed (#115). The rest kinds are covered at
/// the path level in the engine's rest tests.
#[tokio::test]
async fn every_posted_cut_runs_with_the_spindle_on() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server);
    let plan = |job: String| {
        let app = app.clone();
        async move { wait_for_plan_with_deadline(&app, &job, Duration::from_secs(900)).await }
    };
    let job = submit_step(&app, "bracket.step", BRACKET, None).await;
    plan(job.clone()).await;
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({"programNumber":1150,"split":"perSetup"}),
        StatusCode::OK,
    )
    .await;
    let files = posted["files"].as_array().unwrap();
    assert!(!files.is_empty(), "{posted}");
    for file in files {
        let text = request(
            &app,
            "GET",
            file["url"].as_str().unwrap(),
            "",
            Body::empty(),
            StatusCode::OK,
        )
        .await;
        spindle_on_for_every_cut(&String::from_utf8(text.to_vec()).unwrap());
    }
}

fn spindle_on_for_every_cut(program: &str) {
    let (mut on, mut speed, mut motion, mut cuts) = (false, 0.0, "G0", 0);
    for (number, line) in program.lines().enumerate() {
        let code = line.split(['(', ';']).next().unwrap_or("");
        let words: Vec<&str> = code.split_ascii_whitespace().collect();
        for word in &words {
            match *word {
                "M3" | "M03" | "M4" | "M04" => on = true,
                "M5" | "M05" | "M6" | "M06" => on = false,
                "G0" | "G00" => motion = "G0",
                "G1" | "G01" | "G2" | "G02" | "G3" | "G03" => motion = "G1",
                _ => {}
            }
            if let Some(s) = word.strip_prefix('S').and_then(|s| s.parse::<f64>().ok()) {
                speed = s;
            }
        }
        let moves = words
            .iter()
            .any(|word| matches!(word.as_bytes().first(), Some(b'X' | b'Y' | b'Z')));
        if moves && motion == "G1" {
            cuts += 1;
            assert!(
                on && speed > 0.0,
                "line {}: feed move with the spindle off: {line}",
                number + 1
            );
        }
    }
    assert!(cuts > 0, "{program}");
}
