//! The published matrix retains the measurements to seven significant digits.
//! Solver settings are preserved at full precision for `all --retime`.

use super::{Path, Value, fs, put_json};
use serde_json::json;
use std::collections::BTreeMap;

fn round(value: &mut Value) {
    match value {
        Value::Number(n) if n.is_f64() => {
            if let Some(f) = n.as_f64()
                && let Ok(rounded) = format!("{f:.6e}").parse::<f64>()
                && let Some(rounded) = serde_json::Number::from_f64(rounded)
            {
                *n = rounded;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(round),
        Value::Object(items) => {
            for (key, value) in items {
                if key != "settings" {
                    round(value);
                }
            }
        }
        _ => {}
    }
}

fn trim_redundancy(value: &mut Value) {
    let diagnostic_maps: &[(&str, &str)] = if value["case"] == "mold" {
        // The separate boundary map has the pre-bridge counts and the
        // individual edge receipts. Keep active counts and stitch results.
        &[
            ("/mesh/working_mesh", "original_seam_mask"),
            ("/uniform_cusp/fit", "interior_by_face"),
        ]
    } else {
        &[("/mesh/source_resolution", "per_face")]
    };
    for &(path, key) in diagnostic_maps {
        if let Some(object) = value.pointer_mut(path).and_then(Value::as_object_mut) {
            object.remove(key);
        }
    }
    if value["case"] == "mold"
        && value["solver"] != "mesh"
        && let Some(object) = value
            .pointer_mut("/weighted_cusp/fit")
            .and_then(Value::as_object_mut)
    {
        // Preserve full face breakdowns on the mesh controls and retain
        // spatial patch receipts and fit-class distributions for all rows.
        object.remove("interior_by_face");
    }
}

fn retain_worker_receipts(value: &mut Value) {
    if let Some(trials) = value
        .pointer_mut("/timing/trials")
        .and_then(Value::as_array_mut)
    {
        for trial in trials {
            // Phase medians are recorded separately. Keep each sample of the
            // whole planner and its resource and ambient load measurements.
            if let Some(trial) = trial.as_object_mut() {
                trial.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "planner_ms" | "load_before" | "peak_rss_bytes"
                    )
                });
            }
        }
    }
}

pub(crate) fn compact(root: &Path) -> Result<(), String> {
    for directory in fs::read_dir(root).map_err(|e| e.to_string())? {
        let directory = directory.map_err(|e| e.to_string())?.path();
        if !directory.is_dir() {
            continue;
        }
        let catalogue_path = directory.join("geometry.json");
        let mut catalogue: BTreeMap<String, Value> = if catalogue_path.exists() {
            serde_json::from_slice(&fs::read(&catalogue_path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?
        } else {
            BTreeMap::new()
        };
        let mut ids: BTreeMap<String, String> = catalogue
            .iter()
            .map(|(key, mesh)| (mesh.to_string(), key.clone()))
            .collect();
        let mut paths = fs::read_dir(&directory)
            .map_err(|e| e.to_string())?
            .map(|entry| entry.map(|entry| entry.path()).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        paths.sort();
        for path in paths {
            if path == catalogue_path || path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let bytes = fs::read(&path).map_err(|e| e.to_string())?;
            let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            // Settings are a rerun receipt. Preserve their decimal spellings
            // even on serde configurations without float-roundtrip parsing.
            let settings = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|document| document.lines().find(|l| l.starts_with("  \"settings\": ")))
                .map(str::to_owned);
            trim_redundancy(&mut value);
            retain_worker_receipts(&mut value);
            round(&mut value);
            if let Some(mesh) = value.get_mut("mesh")
                && mesh.get("geometry_key").is_none()
            {
                let encoded = mesh.to_string();
                let id = ids.entry(encoded).or_insert_with(|| {
                    let id = format!("mesh-{:02}", catalogue.len() + 1);
                    catalogue.insert(id.clone(), mesh.clone());
                    id
                });
                *mesh = json!({"geometry_key":id, "topology":{
                    "triangles":mesh["topology"]["triangles"], "vertices":mesh["topology"]["vertices"]
                }});
            }
            put_json(&path, &value)?;
            if let Some(settings) = settings {
                let document = fs::read_to_string(&path).map_err(|e| e.to_string())?;
                let mut updated = String::new();
                for line in document.lines() {
                    updated.push_str(if line.starts_with("  \"settings\": ") {
                        &settings
                    } else {
                        line
                    });
                    updated.push('\n');
                }
                fs::write(&path, updated).map_err(|e| e.to_string())?;
            }

            // Keep all primary and stitched mold comparisons, and retain
            // representative mesh pictures for the other successful controls.
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let mold_control = value["case"] == "mold"
                && (["true-", "work-true-", "bridged-"]
                    .iter()
                    .any(|prefix| stem.starts_with(prefix))
                    || (stem.starts_with("work-")
                        && !stem.starts_with("work-bridged-")
                        && stem != "work-mesh")
                    || matches!(stem, "refined" | "refined-mesh" | "h1-half-edge")
                    || stem.ends_with("-source-zero"));
            let strip_control =
                stem.starts_with("strip-closed-work-") && stem != "strip-closed-work-mesh";
            let tilted_control = value["case"] == "ramp-tilted"
                && stem.ends_with("-envelope")
                && stem != "mesh-envelope";
            if value["status"] == "ok"
                && value.get("error").is_none()
                && (mold_control || strip_control || tilted_control)
            {
                let picture = path.with_extension("svg");
                if picture.exists() {
                    fs::remove_file(&picture).map_err(|e| e.to_string())?;
                }
            }
        }
        if !catalogue.is_empty() {
            put_json(&catalogue_path, &json!(catalogue))?;
        }
        for entry in fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|s| s.to_str()) == Some("svg") {
                let original = fs::read_to_string(&path).map_err(|e| e.to_string())?;
                let shorter = super::compact_svg::compact(&original);
                fs::write(&path, shorter).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_preserves_settings_and_small_measurements() {
        let mut input = serde_json::json!({
            "settings": {"exact_edge": 0.4898979485566356},
            "error": [0.000_000_000_012_345_678, 1.234_567_891, 3, null]
        });
        round(&mut input);
        assert_eq!(input["settings"]["exact_edge"], 0.4898979485566356);
        assert_eq!(
            input["error"],
            serde_json::json!([0.000_000_000_012_345_68, 1.234_568, 3, null])
        );
    }
}
