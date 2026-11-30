use super::*;

#[path = "force_limited.rs"]
mod force_limited;

// The native router runs one comparison worker at a time across jobs.
static COMPARISONS: Semaphore = Semaphore::const_new(1);

fn roughing(snapshot: &Value) -> &Value {
    ops(snapshot)
        .find(|op| op["kind"] == "rough3d" && op["status"] == "generated")
        .expect("sample has a generated roughing operation")
}

async fn compare(job: &Job, op: &str, revision: u64) -> Value {
    job.verify(revision).await;
    json_request(
        "POST",
        &job.path(&format!("/ops/{op}/roughing-options")),
        json!({}),
        Some(revision),
        StatusCode::OK,
    )
    .await
}

fn options(comparison: &Value) -> &[Value] {
    comparison["options"]
        .as_array()
        .expect("comparison options")
}

fn option<'a>(comparison: &'a Value, id: &str) -> &'a Value {
    options(comparison)
        .iter()
        .find(|opt| opt["id"] == id)
        .expect("named comparison option")
}

fn metric(opt: &Value, field: &str) -> f64 {
    let v = opt["score"][field].as_f64().unwrap();
    assert!(
        v.is_finite() && v >= 0.,
        "{} has invalid {field}",
        opt["id"]
    );
    v
}

fn assert_public_ranking(comparison: &Value) {
    let qualified: Vec<_> = options(comparison)
        .iter()
        .filter(|e| e["eligible"] == true)
        .collect();
    let minimum = qualified
        .iter()
        .map(|e| metric(e, "peakChipAreaMm2"))
        .fold(f64::INFINITY, f64::min);
    for entry in options(comparison) {
        if entry["slotting"]["sustained"] == true {
            assert_eq!(entry["eligible"], false, "{}", entry["id"]);
        }
        if entry["eligible"] != true {
            assert!(
                !entry["reason"].as_str().unwrap_or_default().is_empty(),
                "{entry}"
            );
            continue;
        }
        assert_eq!(entry["slotting"]["sustained"], false);
        assert!(entry["score"]["samples"].as_u64().unwrap() > 0);
        assert!(metric(entry, "seconds") > 0.);
        assert!(metric(entry, "peakChipAreaMm2") > 0.);
        assert!(metric(entry, "peakAngleDeg") <= 360.);
        assert!(!entry["preview"]["segments"].as_array().unwrap().is_empty());
        assert_eq!(entry["pathSha256"].as_str().unwrap().len(), 64);
        let setups = entry["verification"]["setups"].as_array().unwrap();
        assert!(!setups.is_empty());
        for setup in setups {
            assert_eq!(setup["gougeCells"], 0);
            assert!(setup["toleranceMm"].as_f64().unwrap() > 0.);
        }
        if entry["id"] != "current" {
            assert!(entry["verification"]["coverageColumns"].as_u64().unwrap() > 0);
            let base = option(comparison, "current")["verification"]["setups"]
                .as_array()
                .unwrap();
            assert_eq!(setups.len(), base.len());
            for setup in setups {
                let baseline = base.iter().find(|s| s["setup"] == setup["setup"]).unwrap();
                assert_eq!(setup["targetSha256"], baseline["targetSha256"]);
            }
        }
    }
    let current = option(comparison, "current");
    let speed_pool: Vec<_> = qualified
        .iter()
        .copied()
        .filter(|e| {
            current["slotting"]["sustained"] == true
                || current["score"]["peakChipAreaMm2"]
                    .as_f64()
                    .is_some_and(|reference| {
                        metric(e, "peakChipAreaMm2") <= reference * (1. + 1e-9)
                    })
        })
        .collect();
    let load_pool: Vec<_> = qualified
        .into_iter()
        .filter(|e| metric(e, "peakChipAreaMm2") <= minimum * 1.01 + 1e-12)
        .collect();
    for (field, pool) in [("winner", speed_pool), ("lightest", load_pool)] {
        if pool.is_empty() {
            assert!(comparison[field].is_null(), "no eligible {field}");
        } else {
            let chosen = option(comparison, comparison[field].as_str().unwrap());
            assert!(
                pool.contains(&chosen),
                "{field} must respect the load bound"
            );
            assert!(
                pool.iter()
                    .all(|e| metric(e, "seconds") >= metric(chosen, "seconds"))
            );
        }
    }
}

// Every preview pair must be one actual non-rapid segment, in order, in the
// normal simulation endpoint. In particular a decimated preview cannot join
// unrelated endpoints across an omitted retract.
fn assert_preview_geometry(paths: &Value, preview: &Value, id: &str) {
    use base64::Engine;
    let op = &paths["ops"][0];
    assert_eq!(op["id"], id);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(op["segments"].as_str().unwrap())
        .unwrap();
    let kinds = op["kinds"].as_array().unwrap();
    assert_eq!(bytes.len(), 24 * kinds.len());
    let mut cuts = bytes
        .chunks_exact(24)
        .zip(kinds)
        .filter(|(_, k)| *k != "rapid")
        .map(|(pair, _)| pair);
    let pairs = preview["segments"].as_array().unwrap();
    assert!(!pairs.is_empty());
    let partial = preview["partial"].as_bool().unwrap();
    for pair in pairs {
        let xyz = pair.as_array().unwrap();
        assert_eq!(xyz.len(), 6);
        let matches = |raw: &[u8]| {
            raw.chunks_exact(4).zip(xyz).all(|(v, p)| {
                let coordinate = f64::from(f32::from_le_bytes(v.try_into().unwrap()));
                (coordinate - p.as_f64().unwrap()).abs() < 0.0006
            })
        };
        if partial {
            assert!(
                cuts.any(matches),
                "partial preview chord absent from full toolpath: {xyz:?}"
            );
        } else {
            assert!(
                matches(cuts.next().expect("full toolpath chord")),
                "preview chord mismatch: {xyz:?}"
            );
        }
    }
    if !partial {
        assert!(cuts.next().is_none());
    }
}

#[tokio::test]
async fn sample_preview_preserves_draft_and_applies_the_scored_path() {
    let _comparison = COMPARISONS.acquire().await.unwrap();
    let (job, initial) = bracket().await;
    let id = roughing(&initial)["id"].as_str().unwrap();
    let op_path = format!("/ops/{id}");
    // Pin an unrelated cutting parameter to prove preview work and the subsequent
    // strategy patch respect the user's current operation, including overrides.
    let edited = job
        .edit(
            "PATCH",
            &op_path,
            json!({"params":{"feed":900.0,"strategy":"raster","stepover":6.0}}),
            rev(&initial),
        )
        .await;
    let r = rev(&edited);
    job.plan(r).await;
    job.verify(r).await;
    let before = get(&job.route).await;
    let draft = get(&job.path("/file")).await;
    let op = op_by_id(&before, id);
    let paths = job.path(&format!("/toolpaths?ops={}", op["n"]));
    let original_path = get(&paths).await;
    // The untouched bracket already has a residual-stock review; exploring
    // roughing does not accept that outstanding manufacturing decision.
    let unchanged_review = job.verify(r).await;
    assert!(
        unchanged_review["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["kind"] == "left" && p["accepted"] != true)
    );
    let compared = compare(&job, id, r).await;
    assert_eq!(
        option(&compared, "current")["verification"]["stockReviewRequired"],
        true
    );
    assert_eq!(compared["rev"], r);
    assert_eq!(compared["opId"], id);
    assert_eq!(option(&compared, "current")["patch"], Value::Null);
    assert!(options(&compared).len() >= 2);
    assert_public_ranking(&compared);
    let adaptive = &option(&compared, "adaptive")["patch"]["params"];
    let measured_diameter = option(&compared, "current")["slotting"]["cutterDiameterMm"]
        .as_f64()
        .unwrap();
    assert_eq!(measured_diameter, 12.);
    let adaptive_cap = adaptive["radialEngagementPct"].as_f64().unwrap();
    assert!(adaptive_cap <= 20.);
    assert_eq!(
        adaptive["stepover"].as_f64(),
        Some((measured_diameter * adaptive_cap / 100.).min(6.))
    );
    assert!(option(&compared, "offset")["patch"]["params"]["stepover"].is_null());
    assert_eq!(
        option(&compared, "narrower")["patch"]["params"]["stepover"].as_f64(),
        Some(3.)
    );
    assert_preview_geometry(&original_path, &option(&compared, "current")["preview"], id);
    let base_score = &option(&compared, "current")["score"];
    assert!(metric(option(&compared, "current"), "maxSampledMeanTangentialN") > 0.);
    // For this three-flute cutter, the sum of positive radial chip-thickness
    // factors never exceeds one at a given spindle phase. This bounds the
    // level side-cut section without requiring a fully engaged transverse link.
    let tools = get("/api/tools").await;
    let tool = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == op["toolId"])
        .unwrap();
    let rpm = op["params"]["rpm"]["value"].as_f64().unwrap();
    let ap = op["params"]["stepdown"]["value"].as_f64().unwrap();
    let fz = 900. / (rpm * tool["flutes"].as_f64().unwrap());
    assert_eq!(tool["flutes"], 3);
    let comparison_step = option(&compared, "shallower");
    for (candidate, depth) in [
        (option(&compared, "current"), ap),
        (comparison_step, ap / 2.),
    ] {
        let peak = metric(candidate, "peakChipAreaMm2");
        assert!(
            peak > 0. && peak <= 1.025 * fz * depth,
            "bracket chip section at fz={fz}, ap={depth} was {peak}"
        );
    }
    assert!(
        metric(comparison_step, "peakChipAreaMm2")
            < metric(option(&compared, "current"), "peakChipAreaMm2")
    );
    assert_eq!(base_score["forceSource"]["operationId"], id);
    assert_eq!(base_score["forceSource"]["toolId"], op["toolId"]);
    assert!(base_score["trace"].as_array().unwrap().iter().any(|v| {
        (v.as_f64().unwrap() - base_score["peakChipAreaMm2"].as_f64().unwrap()).abs() < 1e-12
    }));
    let current_after = get(&job.route).await;
    assert_eq!(rev(&current_after), r);
    assert_eq!(op_by_id(&current_after, id), op);
    assert_eq!(get(&job.path("/file")).await, draft);
    assert_eq!(
        job.verify(r).await["problems"],
        unchanged_review["problems"]
    );
    assert_eq!(get(&paths).await, original_path);

    let winner = compared["winner"]
        .as_str()
        .expect("bracket has an eligible speed recommendation");
    // Even a smaller chip section cannot qualify a path that left extra
    // solid above the verifier's resolution. This also allows improvements
    // to the native strategies to qualify once they clear the same stock.
    let base = option(&compared, "current");
    let tolerance = base["verification"]["setups"][0]["toleranceMm"]
        .as_f64()
        .unwrap();
    for proposal in options(&compared) {
        if proposal["verification"]["maxAddedThicknessMm"]
            .as_f64()
            .is_some_and(|d| d > tolerance + 1e-8)
        {
            assert_eq!(proposal["eligible"], false);
            assert_ne!(compared["winner"], proposal["id"]);
            assert_ne!(compared["lightest"], proposal["id"]);
        }
    }
    let selected = option(&compared, winner);
    assert_ne!(
        selected["id"], "current",
        "sample must exercise applying a recommended change"
    );
    assert_ne!(
        selected["pathSha256"],
        option(&compared, "current")["pathSha256"]
    );
    let patch = &selected["patch"];
    assert!(patch["params"].is_object());
    // The regular preview can return immediately from the response cache.
    // Use a new cap to start an in-flight comparison before editing the revision.
    let comparing = job.path(&format!("{op_path}/roughing-options"));
    let (stale_preview, updated) = tokio::join!(biased;
        json_request("POST", &comparing, json!({"maxCuttingForceN":275}), Some(r), StatusCode::CONFLICT),
        job.edit("PATCH", &op_path, patch.clone(), r),
    );
    assert_eq!(stale_preview["details"]["rev"], rev(&updated));
    let after = job.plan(rev(&updated)).await;
    let changed = op_by_id(&after, id);
    assert_eq!(changed["targets"], op["targets"]);
    assert_eq!(changed["toolId"], op["toolId"]);
    assert_eq!(changed["params"]["feed"], op["params"]["feed"]);
    assert_eq!(changed["status"], "generated");
    let applied_path = get(&paths).await;
    assert_preview_geometry(&applied_path, &selected["preview"], id);
    assert_ne!(
        applied_path["ops"][0]["segments"],
        original_path["ops"][0]["segments"]
    );
    let reapplied = compare(&job, id, rev(&after)).await;
    let regenerated = option(&reapplied, "current");
    assert_eq!(regenerated["pathSha256"], selected["pathSha256"]);
    assert_eq!(regenerated["score"], selected["score"]);
    assert_eq!(regenerated["preview"], selected["preview"]);
    assert_eq!(regenerated["eligible"], true);
    // A relative recommendation is not stock acceptance: the normal post
    // gate still asks the operator to review the unchanged downstream stock.
    assert_eq!(job.post(rev(&after)).await["export"]["eligible"], false);

    for (method, route) in [
        ("POST", format!("{op_path}/roughing-options")),
        ("PATCH", op_path),
    ] {
        let body = if method == "POST" {
            json!({})
        } else {
            patch.clone()
        };
        let stale = json_request(
            method,
            &job.path(&route),
            body,
            Some(r),
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(stale["details"]["rev"], rev(&after));
    }
    // A preview neither writes history nor consumes a prior undo entry.
    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id}),
        Some(rev(&after)),
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undo)).await;
    assert_eq!(op_by_id(&restored, id)["targets"], op["targets"]);
    assert_eq!(op_by_id(&restored, id)["params"], op["params"]);
    assert_eq!(
        get(&paths).await["ops"][0]["segments"],
        original_path["ops"][0]["segments"]
    );
}

#[tokio::test]
async fn empty_recut_and_unsupported_operations_cannot_recommend_themselves() {
    let _comparison = COMPARISONS.acquire().await.unwrap();
    let (job, initial) = bracket().await;
    let id = roughing(&initial)["id"].as_str().unwrap();
    let r = rev(&initial);
    job.verify(r).await;
    let unsupported = format!(
        "/ops/{}/roughing-options",
        facing(&initial)["id"].as_str().unwrap()
    );
    for (tail, expected) in [
        (unsupported.as_str(), StatusCode::UNPROCESSABLE_ENTITY),
        (
            "/ops/no-such-operation/roughing-options",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = json_request("POST", &job.path(tail), json!({}), Some(r), expected).await;
        assert!(response["error"].is_string());
    }
    let copied = job
        .edit("POST", &format!("/ops/{id}/duplicate"), json!({}), r)
        .await;
    let copy_id = copied["op"]["id"].as_str().unwrap();
    let copy = job.plan(rev(&copied)).await;
    let current = compare(&job, copy_id, rev(&copy)).await;
    let original = option(&current, "current");
    assert_eq!(
        original["eligible"], false,
        "an already-cut copy cannot claim a lower force: {original}"
    );
    assert!(original["score"].is_null());
    assert!(current["winner"].is_null() && current["lightest"].is_null());
    assert_public_ranking(&current);
    assert_eq!(rev(&get(&job.route).await), rev(&copy));
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{copy_id}"),
            json!({"enabled":false}),
            rev(&copy),
        )
        .await;
    job.plan(rev(&disabled)).await;
    job.verify(rev(&disabled)).await;
    let unavailable = json_request(
        "POST",
        &job.path(&format!("/ops/{copy_id}/roughing-options")),
        json!({}),
        Some(rev(&disabled)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(unavailable["error"].is_string());
}
