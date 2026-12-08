//! Export the default job of each part the tests open as an authored job
//! file, before the suggested default job is removed (#173). Each planned
//! suggestion becomes an authored toolpath bound to the recognized target it
//! was made from. A generated floor rest is left out. The file is reopened
//! and planned, and every other toolpath must plan as the default job did,
//! with the same name and tool.
//!
//! Run by hand, only while the suggester still exists:
//! `cargo nextest run --cargo-profile ci -p chipwise-cam-server --lib
//! --run-ignored only -E 'test(export_sample_jobs)'`, with `CHIPWISE_PARTS`
//! naming a comma-separated subset. Writes `<dir>/jobs/<part>.chipwise.json`
//! beside each STEP file.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::*;

/// The API samples, opened by name with their sample settings.
const SAMPLES: [&str; 5] = ["bracket", "manifold", "mold", "shaft", "bearing-block"];

/// Other parts, by path from the repository root.
const PARTS: [&str; 11] = [
    "cam/fixtures/step-units/cube-mm.step",
    "cam/fixtures/challenge-16653068502039449290.step",
    "cam/fixtures/coupons/pocket.step",
    "cam/fixtures/coupons/holes.step",
    "cam/fixtures/coupons/bores.step",
    "cam/fixtures/coupons/tall-block.step",
    "cam/fixtures/coupons/flip.step",
    "cam/fixtures/coupons/underside-pocket.step",
    "cam/fixtures/coupons/profile.step",
    "cam/fixtures/coupons/drilled-plate.step",
    "cam/fixtures/coupons/blind-hole.step",
];

/// A stable UUID for an operation of a sample, so a re-export diffs cleanly.
fn stable_uuid(sample: &str, id: &str) -> String {
    let digest = Sha256::digest(format!("{sample}/{id}"));
    let bytes: [u8; 16] = digest[..16].try_into().unwrap();
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// Each enabled operation as (setup, kind, name, status, tool).
fn plan_rows(snapshot: &Value) -> Vec<(String, String, String, String, String)> {
    snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| {
            let id = setup["id"].as_str().unwrap_or_default().to_owned();
            setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|op| op["enabled"] == true)
                .map(move |op| {
                    let text = |key: &str| op[key].as_str().unwrap_or_default().to_owned();
                    (
                        id.clone(),
                        text("kind"),
                        text("name"),
                        text("status"),
                        text("toolId"),
                    )
                })
        })
        .collect()
}

/// The saved default job with every planned suggestion authored.
fn authored(sample: &str, saved: &Value) -> Value {
    let mut file = saved.clone();
    let operations = file["engine"]["operations"].as_array_mut().unwrap();
    // A generated floor rest has no authored form: its region, the stock a
    // cutter can reach, is computed by the suggester. Without it the
    // leftover shows as stock left (#149).
    operations.retain(|op| {
        op["enabled"] == true && !op["id"].as_str().unwrap().contains("-roughing-rest-")
    });
    for op in operations.iter_mut() {
        let id = op["id"].as_str().unwrap().to_owned();
        let fields = op.as_object_mut().unwrap();
        for key in [
            "calculated",
            "params",
            "readouts",
            "status",
            "reason",
            "regions",
            "tool_ids",
            "planned_order",
            "name",
        ] {
            fields.shift_remove(key);
        }
        assert!(
            fields.get("geometry").is_none_or(Value::is_null)
                && fields.get("targets").is_none_or(Value::is_null),
            "{sample}: {id} is already authored"
        );
        fields.insert("geometry".into(), json!({"template": id}));
        fields.insert("id".into(), json!(stable_uuid(sample, &id)));
    }
    file
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes cam/samples/jobs; run by hand before the suggester goes (#173)"]
async fn export_sample_jobs() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let deadline = Duration::from_secs(900);
    let app = crate::api::router(None).unwrap();
    let mut differences: Vec<String> = Vec::new();
    let only = std::env::var("CHIPWISE_PARTS").ok();
    let parts = SAMPLES
        .iter()
        .map(|sample| (true, format!("cam/samples/{sample}.step")))
        .chain(PARTS.iter().map(|path| (false, (*path).to_owned())));
    for (is_sample, path) in parts {
        let path = repo.join(path);
        let sample = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let sample = sample.as_str();
        if only
            .as_deref()
            .is_some_and(|only| !only.split(',').any(|name| name == sample))
        {
            continue;
        }
        let step = std::fs::read(&path).unwrap();
        let step = step.as_slice();
        let root = path.parent().unwrap().join("jobs");
        std::fs::create_dir_all(&root).unwrap();
        let job = if is_sample {
            let created = call(
                &app,
                "POST",
                "/api/jobs",
                json!({"sample":sample}),
                StatusCode::ACCEPTED,
            )
            .await;
            format!("/api/jobs/{}", created["jobId"].as_str().unwrap())
        } else {
            submit_step(&app, &format!("{sample}.step"), step, None).await
        };
        let default = wait_for_plan_with_deadline(&app, &job, deadline).await;
        let saved = call(
            &app,
            "GET",
            &format!("{job}/file"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let file = authored(sample, &saved);

        // While the suggester exists it adds each suggestion again beside
        // the operation authored from it; delete those for the check only.
        let mut check = file.clone();
        check["deleted"] = saved["engine"]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["id"].clone())
            .collect();
        let reopened = submit_step(&app, &format!("{sample}.step"), step, Some(&check)).await;
        let reopened = wait_for_plan_with_deadline(&app, &reopened, deadline).await;
        if let Ok(dir) = std::env::var("CHIPWISE_EXPORT_DEBUG") {
            for (name, value) in [
                ("default", &default),
                ("reopened", &reopened),
                ("saved", &saved),
            ] {
                std::fs::write(
                    format!("{dir}/{sample}-{name}.json"),
                    serde_json::to_string_pretty(value).unwrap(),
                )
                .unwrap();
            }
        }
        let mut before = plan_rows(&default);
        before.retain(|row| !row.2.starts_with("Rough floor rest"));
        let after = plan_rows(&reopened);
        eprintln!("{sample}: {} toolpaths", after.len());
        if before != after {
            for row in before.iter().filter(|row| !after.contains(row)) {
                eprintln!("{sample}: default only {row:?}");
            }
            for row in after.iter().filter(|row| !before.contains(row)) {
                eprintln!("{sample}: authored only {row:?}");
            }
            for op in reopened["setups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["ops"].as_array().unwrap())
            {
                if op["status"] == "refused" || op["status"] == "skipped" {
                    eprintln!(
                        "{sample}: {} {} reason {}",
                        op["name"], op["status"], op["reason"]
                    );
                }
            }
            differences.push(sample.to_owned());
        }
        let mut text = serde_json::to_string_pretty(&file).unwrap();
        text.push('\n');
        std::fs::write(root.join(format!("{sample}.chipwise.json")), text).unwrap();
    }
    assert!(
        differences.is_empty(),
        "authored jobs plan differently: {differences:?}"
    );
}
