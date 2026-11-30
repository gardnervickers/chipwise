use super::*;

async fn capped(job: &Job, id: &str, revision: u64, limit: f64) -> Value {
    json_request(
        "POST",
        &job.path(&format!("/ops/{id}/roughing-options")),
        json!({"maxCuttingForceN":limit}),
        Some(revision),
        StatusCode::OK,
    )
    .await
}

fn positive(report: &Value, field: &str) -> f64 {
    report[field]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.)
        .unwrap_or_else(|| panic!("expected positive {field} in {report}"))
}

fn unresolved_stock(report: &Value) -> bool {
    report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["kind"] == "left" && p["blocksPost"] == true && p["accepted"] != true)
}

async fn replay_seconds(op: &Value, snapshot: &Value) -> f64 {
    use base64::Engine;
    let machines = get("/api/machines").await;
    let machine = machines
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == snapshot["settings"]["machine"]["profileId"])
        .unwrap();
    let rapid = positive(machine, "rapid");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(op["segments"].as_str().unwrap())
        .unwrap();
    let rates = op["feedMmMin"].as_array().unwrap();
    assert_eq!(bytes.len(), 24 * rates.len());
    bytes
        .chunks_exact(24)
        .zip(rates)
        .map(|(chord, feed)| {
            let coord = |i: usize| {
                f64::from(f32::from_le_bytes(
                    chord[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            };
            let distance = (0..3)
                .map(|i| (coord(i + 3) - coord(i)).powi(2))
                .sum::<f64>()
                .sqrt();
            distance * 60. / feed.as_f64().unwrap_or(rapid)
        })
        .sum()
}

// Reconstruct F on every physical line including those that inherit it.
// lineMap is 1-based, and several display chords can map to a single arc.
async fn assert_modal_feeds(id: &str, path: &str, post: &Value) -> usize {
    let section = post["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["op"] == id)
        .unwrap();
    let file = post["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == section["file"])
        .unwrap();
    let code = String::from_utf8(program(file).await).unwrap();
    let mut modal = None;
    let by_line: Vec<_> = code
        .lines()
        .map(|line| {
            let block = line.split('(').next().unwrap();
            for word in block.split_whitespace() {
                if let Some(f) = word.strip_prefix('F') {
                    modal = Some(f.parse::<f64>().unwrap());
                }
            }
            modal
        })
        .collect();

    let path = get(path).await;
    let op = &path["ops"][0];
    assert_eq!(op["id"], id);
    let feeds = op["feedMmMin"].as_array().unwrap();
    let kinds = op["kinds"].as_array().unwrap();
    let lines = op["lineMap"].as_array().unwrap();
    assert_eq!(feeds.len(), lines.len());
    assert_eq!(feeds.len(), kinds.len());
    let mut cut_rates = std::collections::BTreeSet::new();
    for ((kind, rate), line) in kinds.iter().zip(feeds).zip(lines) {
        let n = line
            .as_u64()
            .expect("posted motion has a physical source line");
        assert!(
            n >= section["startLine"].as_u64().unwrap()
                && n <= section["endLine"].as_u64().unwrap()
        );
        if rate.is_null() {
            assert_eq!(kind, "rapid");
            continue;
        }
        let planned = rate.as_f64().unwrap();
        let actual = by_line[n as usize - 1].expect("posted cutting move has a modal feed");
        assert!(
            (actual - planned).abs() <= 0.0051,
            "line {n}: F{actual} vs planned {planned}"
        );
        if kind == "cut" {
            cut_rates.insert((actual * 100.).round() as i64);
        }
    }
    assert!(
        cut_rates.len() > 1,
        "roughing must contain different cutting rates: {cut_rates:?}"
    );
    cut_rates.len()
}

#[tokio::test]
async fn bracket_250_n_selects_fastest_qualified_schedule_and_posts_its_motion_feeds() {
    const CAP: f64 = 250.;
    let _comparison = COMPARISONS.acquire().await.unwrap();
    let (job, initial) = bracket().await;
    let op = roughing(&initial);
    let id = op["id"].as_str().unwrap();
    let r = rev(&initial);
    let op_path = format!("/ops/{id}");
    let path = job.path(&format!("/toolpaths?ops={}", op["n"]));
    let before = get(&path).await;
    let initial_file = get(&job.path("/file")).await;
    assert!(unresolved_stock(&job.verify(r).await));
    let comparison = capped(&job, id, r, CAP).await;
    assert_eq!(comparison["rev"], r);
    assert_eq!(comparison["opId"], id);
    assert_eq!(
        get(&job.path("/file")).await,
        initial_file,
        "preview must be read-only"
    );
    let winner = comparison["winner"].as_str().unwrap_or_else(|| {
        let reasons: Vec<_> = options(&comparison)
            .iter()
            .map(|o| (&o["id"], &o["reason"]))
            .collect();
        panic!("bracket has no feasible schedule at 250 N: {reasons:?}")
    });
    let chosen = option(&comparison, winner);
    let report = &chosen["forceLimit"];
    assert_eq!(chosen["eligible"], true);
    let slots = &chosen["slotting"];
    assert_eq!(slots["sustained"], false, "a full-width run cannot win");
    let catalog = get("/api/tools").await;
    let cutter = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == op["toolId"])
        .unwrap();
    let diameter = positive(cutter, "diameter");
    assert_eq!(positive(slots, "cutterDiameterMm"), diameter);
    let longest = slots["longestRunMm"].as_f64().unwrap();
    assert!(
        longest.is_finite() && (0.0..diameter).contains(&longest),
        "winning full-width run was {longest} mm with a {diameter} mm cutter"
    );
    assert_eq!(chosen["patch"]["maxCuttingForceN"], CAP);
    assert!(positive(report, "peakN") <= CAP + 1e-8);
    assert!(positive(report, "limitedMotions") > 0.);
    assert!(positive(report, "maxFeedMmMin") > positive(report, "minFeedMmMin"));
    let base = option(&comparison, "current");
    let same_geometry = option(&comparison, "scheduled-current");
    if same_geometry["eligible"] == true {
        for field in ["partial", "segments"] {
            assert_eq!(same_geometry["preview"][field], base["preview"][field]);
        }
    }
    assert_eq!(report["limitN"], CAP);
    assert!(positive(report, "samples") >= positive(report, "cuttingMotions"));
    let setups = base["verification"]["setups"].as_array().unwrap();
    assert!(!setups.is_empty());
    for candidate in options(&comparison) {
        if candidate["slotting"]["sustained"] == true {
            assert_eq!(candidate["eligible"], false, "{}", candidate["id"]);
            assert_ne!(candidate["id"], winner);
        }
        if candidate["eligible"] != true {
            continue;
        }
        assert_eq!(candidate["slotting"]["sustained"], false);
        let candidate_report = &candidate["forceLimit"];
        assert!(positive(candidate_report, "peakN") <= CAP + 1e-8);
        let posted = &candidate_report["posted"];
        assert_eq!(posted["limitN"], CAP);
        assert!(positive(posted, "peakN") <= CAP);
        assert!(positive(posted, "peakLine") >= 1.);
        assert!(positive(candidate_report, "seconds") + 1e-6 >= positive(report, "seconds"));
        let checked = &candidate["verification"];
        let candidate_setups = checked["setups"].as_array().unwrap();
        assert_eq!(candidate_setups.len(), setups.len());
        for setup in candidate_setups {
            let previous = setups
                .iter()
                .find(|s| s["setup"] == setup["setup"])
                .unwrap();
            assert!(setup["targetSha256"].is_string());
            assert_eq!(setup["targetSha256"], previous["targetSha256"]);
            assert_eq!(setup["gougeCells"], 0);
        }
        if candidate["id"] != "current" {
            assert!(checked["coverageColumns"].as_u64().unwrap() > 0);
        }
    }

    let applied = job
        .edit("PATCH", &op_path, chosen["patch"].clone(), r)
        .await;
    let applied_rev = rev(&applied);
    let after = job.plan(applied_rev).await;
    let applied_op = op_by_id(&after, id);
    assert_eq!(applied_op["targets"], op["targets"]);
    assert_eq!(applied_op["toolId"], op["toolId"]);
    assert_eq!(applied_op["forceLimit"]["peakN"], report["peakN"]);
    assert_eq!(
        applied_op["forceLimit"]["limitedMotions"],
        report["limitedMotions"]
    );
    let checked = job.verify(applied_rev).await;
    assert!(
        unresolved_stock(&checked),
        "applying a cap must retain the outstanding stock review"
    );
    let path_after = get(&path).await;
    assert_preview_geometry(&path_after, &chosen["preview"], id);
    let replay_time = replay_seconds(&path_after["ops"][0], &after).await;
    let scored_time = positive(report, "seconds");
    // Display arcs are chords of at most 22.5 degrees, underestimating the
    // arc length by at most 0.65%. Straight displayed segments agree directly.
    assert!(
        (replay_time / scored_time - 1.).abs() < 0.007,
        "replayed {replay_time}s, scored {scored_time}s"
    );
    let post = job.post(applied_rev).await;
    assert_eq!(post["export"]["eligible"], false);
    let receipt = post["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"] == id && c["source"] == "chipwise-gcode + chipwise-engagement")
        .expect("the actual posted setup has a force replay for this operation");
    assert_eq!(receipt["status"], "pass");
    assert_eq!(receipt["evidence"]["limitN"], CAP);
    assert!(positive(&receipt["evidence"], "peakN") <= CAP);
    let posted_rates = assert_modal_feeds(id, &path, &post).await;
    eprintln!(
        "Bracket {CAP} N: {winner}, {scored_time:.2} s; replay {replay_time:.2} s; peak {} N; +         {} of {} motions limited; {posted_rates} distinct posted cutting feeds",
        report["peakN"], report["limitedMotions"], report["cuttingMotions"]
    );

    for (method, tail, body) in [
        (
            "POST",
            format!("{op_path}/roughing-options"),
            json!({"maxCuttingForceN":CAP}),
        ),
        ("PATCH", op_path.clone(), chosen["patch"].clone()),
    ] {
        let stale = json_request(
            method,
            &job.path(&tail),
            body,
            Some(r),
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(stale["details"]["rev"], applied_rev);
    }
    // Remove only the budget on the winning geometry. This distinguishes a
    // per-cut change from different aggregate cycle times or slower plunges.
    let cleared = job
        .edit(
            "PATCH",
            &op_path,
            json!({"maxCuttingForceN":null}),
            applied_rev,
        )
        .await;
    let nominal_plan = job.plan(rev(&cleared)).await;
    assert!(op_by_id(&nominal_plan, id)["forceLimit"].is_null());
    let nominal_path = get(&path).await;
    let scheduled = &path_after["ops"][0];
    let nominal = &nominal_path["ops"][0];
    assert_eq!(scheduled["segments"], nominal["segments"]);
    assert_eq!(scheduled["kinds"], nominal["kinds"]);
    let kinds = nominal["kinds"].as_array().unwrap();
    let scheduled_rates = scheduled["feedMmMin"].as_array().unwrap();
    let nominal_rates = nominal["feedMmMin"].as_array().unwrap();
    assert_eq!(kinds.len(), nominal_rates.len());
    assert_eq!(kinds.len(), scheduled_rates.len());
    assert!(
        kinds
            .iter()
            .zip(scheduled_rates)
            .zip(nominal_rates)
            .any(|((kind, actual), reference)| kind == "cut"
                && actual.as_f64().unwrap() < reference.as_f64().unwrap() - 0.01),
        "at least one loaded cutting motion must slow down on unchanged geometry"
    );
    let undo = |revision| {
        json_request(
            "POST",
            "/api/undo",
            json!({"jobId":job.id}),
            Some(revision),
            StatusCode::OK,
        )
    };
    let capped_again = undo(rev(&cleared)).await;
    job.plan(rev(&capped_again)).await;
    assert_eq!(get(&path).await, path_after);
    let undo = undo(rev(&capped_again)).await;
    let restored = job.plan(rev(&undo)).await;
    assert_eq!(op_by_id(&restored, id)["params"], op["params"]);
    assert_eq!(op_by_id(&restored, id)["forceLimit"], op["forceLimit"]);
    assert_eq!(get(&path).await, before);
}

#[tokio::test]
async fn inapplicable_invalid_and_infeasible_force_caps_cannot_win() {
    let _comparison = COMPARISONS.acquire().await.unwrap();
    let (job, initial) = bracket().await;
    let id = roughing(&initial)["id"].as_str().unwrap();
    let r = rev(&initial);
    job.verify(r).await;
    let route = job.path(&format!("/ops/{id}/roughing-options"));
    for value in [json!(0), json!(-1), json!("NaN")] {
        let response = json_request(
            "POST",
            &route,
            json!({"maxCuttingForceN":value}),
            Some(r),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(response["error"].is_string());
    }
    let nan = request(
        "POST",
        &route,
        "application/json",
        r#"{"maxCuttingForceN":NaN}"#,
        Some(r),
    )
    .await;
    assert_eq!(nan.status(), StatusCode::BAD_REQUEST);
    let face = facing(&initial)["id"].as_str().unwrap();
    let incompatible = json_request(
        "POST",
        &job.path(&format!("/ops/{face}/roughing-options")),
        json!({"maxCuttingForceN":250}),
        Some(r),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(incompatible["error"].is_string());
    let impossible = capped(&job, id, r, 1e-6).await;
    assert!(impossible["winner"].is_null());
    assert!(
        options(&impossible)
            .iter()
            .all(|opt| opt["eligible"] == false
                && (opt["comparisonState"] == "reference" || opt["reason"].is_string()))
    );
    assert_eq!(rev(&get(&job.route).await), r);
    // A direct editor patch cannot turn a rejected tiny budget into a
    // generated operation or an exportable program.
    let failed = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"maxCuttingForceN":1e-6}),
            r,
        )
        .await;
    let new_rev = rev(&failed);
    let refused = job.plan(new_rev).await;
    let operation = op_by_id(&refused, id);
    assert!(
        matches!(operation["status"].as_str(), Some("refused" | "blocked")),
        "{operation}"
    );
    assert_eq!(operation["maxCuttingForceN"], 1e-6);
    let post = job.post(new_rev).await;
    assert_eq!(post["export"]["eligible"], false);
    assert!(
        post["export"]["blockedReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains("force")))
    );
    assert!(
        post["sections"].as_array().unwrap().is_empty()
            && post["files"].as_array().unwrap().is_empty(),
        "a failed force schedule must not expose uncapped NC"
    );

    // The refused saved schedule has no usable force certificate. Its original
    // geometry still establishes the stock that each proposed replacement must clear.
    let saved = get(&job.path("/file")).await;
    let replacement = capped(&job, id, new_rev, 250.).await;
    let reference = option(&replacement, "current");
    assert_eq!(reference["comparisonState"], "nominal-reference");
    assert_eq!(reference["eligible"], false);
    assert!(reference["patch"].is_null() && reference["forceLimit"].is_null());
    assert_eq!(
        reference["pathSha256"],
        option(&impossible, "current")["pathSha256"]
    );
    assert_eq!(get(&job.path("/file")).await, saved);
    assert_eq!(
        op_by_id(&get(&job.route).await, id)["maxCuttingForceN"],
        1e-6
    );
    let still_blocked = job.post(new_rev).await;
    assert!(still_blocked["files"].as_array().unwrap().is_empty());

    let selected = option(
        &replacement,
        replacement["winner"]
            .as_str()
            .expect("feasible replacement for a refused cap"),
    );
    assert_eq!(selected["comparisonState"], "verified");
    assert_eq!(selected["eligible"], true);
    assert_eq!(selected["slotting"]["sustained"], false);
    assert_eq!(selected["forceLimit"]["posted"]["limitN"], 250.);
    assert!(positive(&selected["forceLimit"]["posted"], "peakN") <= 250.);
    let op_path = format!("/ops/{id}");
    let stale = json_request(
        "PATCH",
        &job.path(&op_path),
        selected["patch"].clone(),
        Some(r),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], new_rev);
    let applied = job
        .edit("PATCH", &op_path, selected["patch"].clone(), new_rev)
        .await;
    let applied_rev = rev(&applied);
    let after = job.plan(applied_rev).await;
    let restored = op_by_id(&after, id);
    assert_eq!(restored["status"], "generated");
    assert_eq!(restored["maxCuttingForceN"], 250.);
    assert_eq!(restored["targets"], operation["targets"]);
    assert_eq!(restored["toolId"], operation["toolId"]);
    assert_eq!(
        restored["forceLimit"]["peakN"],
        selected["forceLimit"]["peakN"]
    );
    assert!(unresolved_stock(&job.verify(applied_rev).await));
}
