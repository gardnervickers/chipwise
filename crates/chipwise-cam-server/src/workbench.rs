//! The viewport workbench (`cam/workbench`) and the contracts it reads.
//!
//! The workbench is a generic renderer: everything it knows about a kind of
//! toolpath, entity or feature arrives here, in the manifest. It never
//! branches on a kind id.

use std::sync::{Arc, OnceLock};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chipwise_cam::Planned;
use serde_json::{Value, json};

use crate::{ApiError, JsonInput, draft::Draft, presentation, sessions::App};

#[path = "workbench/proposals.rs"]
mod proposals;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/manifest", get(|| async { Json(manifest()) }))
        .route("/api/jobs/{id}/proposals", post(proposals::proposals))
        .route("/api/jobs/{id}/commands", post(commands))
        .route("/wb", get(|| async { Redirect::permanent("/wb/") }))
        .route("/wb/", get(|| async { asset("index.html") }))
        .route(
            "/wb/{*path}",
            get(|Path(path): Path<String>| async move { asset(&path) }),
        )
}

/// Several edits applied as one revision and one undo step. Each command
/// names an edit the job routes already accept: `{action, target?, body}`.
async fn commands(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    super::mutate(
        app,
        id,
        headers,
        super::Edit {
            action: "batch",
            label: "Apply changes",
            target: None,
            body,
        },
    )
    .await
}

const BATCH_ACTIONS: &[&str] = &[
    "settings",
    "fixtures",
    "add",
    "edit",
    "delete",
    "duplicate",
    "reorder",
    "setup",
];

fn batch_commands(body: &Value) -> Result<&Vec<Value>, String> {
    let commands = body["commands"]
        .as_array()
        .ok_or("commands must be a list")?;
    if commands.is_empty() {
        return Err("commands must not be empty".into());
    }
    Ok(commands)
}

/// Whether any command refers to geometry of a finished plan.
pub(super) fn batch_needs_plan(body: &Value) -> bool {
    batch_commands(body).is_ok_and(|commands| {
        commands.iter().any(|command| {
            matches!(command["action"].as_str(), Some("add" | "edit"))
                && crate::draft::has_explicit_targets(&command["body"]["targets"])
        })
    })
}

pub(super) fn apply_batch(
    draft: &mut Draft,
    body: &Value,
    prior: Option<&Planned>,
    part: &chipwise_cam::Part,
) -> Result<Value, String> {
    let mut results = Vec::new();
    let mut op_id = Value::Null;
    for command in batch_commands(body)? {
        let action = command["action"].as_str().unwrap_or_default();
        if !BATCH_ACTIONS.contains(&action) {
            return Err(format!("unknown command {action:?}"));
        }
        let target = command["target"].as_str();
        let empty = json!({});
        let result = draft.edit(
            action,
            target,
            command.get("body").unwrap_or(&empty),
            prior,
            part,
        )?;
        if op_id.is_null() {
            op_id = result["opId"].clone();
        }
        results.push(result);
    }
    Ok(json!({"opId":op_id, "results":results}))
}

macro_rules! workbench_assets {
    ($($file:literal),+ $(,)?) => {
        fn bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                $($file => Some(include_bytes!(concat!("../../../cam/workbench/", $file))),)+
                _ => None,
            }
        }
        #[cfg(test)]
        pub(crate) const ASSETS: &[&str] = &[$($file),+];
    };
}

workbench_assets!(
    "index.html",
    "workbench.css",
    "main.js",
    "api.js",
    "sim.js",
    "format.js",
    "contracts/manifest.js",
    "contracts/document.js",
    "contracts/timeline.js",
    "contracts/status.js",
    "contracts/proposals.js",
    "view/viewport.js",
    "view/volume.js",
    "view/paths.js",
    "ui/tree.js",
    "ui/inspector.js",
    "ui/fields.js",
    "ui/card.js",
    "ui/scrubber.js",
    "ui/menus.js",
    "vendor/three.module.min.js",
    "vendor/GLTFLoader.js",
    "vendor/BufferGeometryUtils.js",
    "vendor/LICENSE",
    "vendor/fonts/barlow-latin-400-normal.woff2",
    "vendor/fonts/barlow-latin-500-normal.woff2",
    "vendor/fonts/barlow-latin-600-normal.woff2",
    "vendor/fonts/barlow-condensed-latin-500-normal.woff2",
    "vendor/fonts/barlow-condensed-latin-600-normal.woff2",
    "vendor/fonts/jetbrains-mono-latin-400-normal.woff2",
    "vendor/fonts/jetbrains-mono-latin-500-normal.woff2",
    "vendor/fonts/Barlow-OFL.txt",
    "vendor/fonts/BarlowCondensed-OFL.txt",
    "vendor/fonts/JetBrainsMono-OFL.txt",
);

fn asset(path: &str) -> Response {
    let Some(contents) = bytes(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    ([(header::CONTENT_TYPE, kind)], contents).into_response()
}

/// A settings field on a non-toolpath entity. `read` is a dotted path into
/// the entity's snapshot record, `write` names the edit route and the dotted
/// path of the value in its body. `scope: "job"` marks a field that a setup
/// row shows but that the job applies to every setup.
fn field(key: &str, label: &str, kind: &str, read: &str, write: Value) -> Value {
    json!({"key":key,"label":label,"type":kind,"unit":"","read":read,"write":write,
        "tier":"essential","editable":!write.is_null(),"scope":"setup"})
}

fn with(mut value: Value, extra: Value) -> Value {
    if let (Some(target), Some(source)) = (value.as_object_mut(), extra.as_object()) {
        for (k, v) in source {
            target.insert(k.clone(), v.clone());
        }
    }
    value
}

fn settings(path: &str) -> Value {
    json!({"route":"settings","path":path})
}

fn fixtures(path: &str) -> Value {
    json!({"route":"fixtures","path":path})
}

fn choices(pairs: &[(&str, &str)]) -> Value {
    pairs
        .iter()
        .map(|(value, label)| json!({"value":value,"label":label}))
        .collect()
}

fn entity_kinds() -> Value {
    let mm = json!({"unit":"mm","type":"number"});
    let job = json!({"scope":"job"});
    json!({
        "stock": {
            "label": "Stock",
            "summary": "{size.0} × {size.1} × {size.2} mm · {material}",
            "fields": [
                with(field("material","Material","choice","material",settings("material")),
                    json!({"library":"materials","scope":"job"})),
                with(field("sides","Sides","number","stock.sides",settings("stock.sides")), with(mm.clone(), job.clone())),
                with(field("top","Top allowance","number","stock.top",settings("stock.top")), with(mm.clone(), job.clone())),
                with(field("bottom","Bottom allowance","number","stock.bottom",settings("stock.bottom")), with(mm.clone(), job.clone())),
            ],
            "proposals": ["auto-stock"],
        },
        "machine": {
            "label": "Machine",
            "summary": "{profile}",
            "fields": [
                with(field("profile","Machine","choice","machine.profileId",settings("machine.profileId")),
                    json!({"library":"machines","scope":"job"})),
                with(field("post","Post","choice","post",settings("post")), json!({"library":"posts","scope":"job"})),
                with(field("coolant","Coolant","choice","coolant",settings("coolant")), json!({"scope":"job",
                    "choices":choices(&[("auto","Auto"),("flood","Flood (M8)"),("mist","Mist (M7)"),("air","Air blast"),("off","Off")])})),
                with(field("wcs","First work offset","choice","wcs",settings("wcs")), json!({"scope":"job",
                    "choices":choices(&[("G54","G54"),("G55","G55"),("G56","G56"),("G57","G57"),("G58","G58"),("G59","G59")])})),
            ],
        },
        "fixture": {
            "label": "Workholding",
            "summary": "{kind} · grips {gripDepth} mm",
            "fields": [
                with(field("kind","Type","choice","workholding.value",settings("workholding")), json!({"scope":"job",
                    "choices":choices(&[("vise","Vise"),("clamps","Clamps"),("plate","Fixture plate"),("none","None")])})),
                with(field("gripDepth","Grip depth","number","fixtures.vise.gripDepth",fixtures("vise.gripDepth")),
                    with(mm.clone(), json!({"scope":"job","source":"fixtures.vise.gripDepthSource","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("jawWidth","Jaw width","number","fixtures.vise.jawWidth",fixtures("vise.jawWidth")),
                    with(mm.clone(), json!({"scope":"job","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("jawThickness","Jaw thickness","number","fixtures.vise.jawThickness",fixtures("vise.jawThickness")),
                    with(mm.clone(), json!({"scope":"job","tier":"standard","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("clearance","Clearance above jaws","number","fixtures.vise.clearance",fixtures("vise.clearance")),
                    with(mm.clone(), json!({"scope":"job","tier":"standard","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("underStockClearance","Clearance under stock","number","fixtures.vise.underStockClearance",fixtures("vise.underStockClearance")),
                    with(mm.clone(), json!({"scope":"job","tier":"standard","source":"fixtures.vise.underStockClearanceSource","visibleWhen":{"key":"kind","in":["vise"]}}))),
            ],
            "proposals": ["auto-fixture"],
        },
        "setup": {
            "label": "Setup",
            "fields": [
                with(field("wcs","Work offset","text","wcs",Value::Null), json!({"tier":"essential"})),
                with(field("touchOff","Touch off","text","touchOff",Value::Null), json!({"tier":"essential","wide":true})),
                with(field("operatorNote","Operator note","text","operatorNote",Value::Null), json!({"tier":"standard","wide":true})),
            ],
        },
    })
}

/// Labels and dimension templates for recognized features. `address` says how
/// a toolpath targets one (by feature id, by its faces, or as an edge);
/// `generic` kinds lose to a specific feature when both own the picked face.
fn feature_kinds() -> Value {
    let kind = |id: &str, label: &str, dimensions: &str| json!({"id":id,"label":label,"dimensions":dimensions,"address":"features","generic":false});
    let generic = |id: &str, label: &str, dimensions: &str, address: &str| json!({"id":id,"label":label,"dimensions":dimensions,"address":address,"generic":true});
    json!([
        kind("hole", "Hole", "Ø{dia} · {depth} deep"),
        kind("pocket", "Pocket", "{depth} deep"),
        kind("slot", "Slot", "{size} wide · {depth} deep"),
        kind("boss", "Boss", "{size}"),
        kind("step_level", "Step", "floor at Z{z}"),
        kind("through_step", "Through step", "floor at Z{z}"),
        kind("riser", "Riser", "top at Z{z}"),
        kind("chamfer", "Chamfer", "at Z{z}"),
        kind("fillet", "Fillet", "at Z{z}"),
        generic("face", "Face", "at Z{z}", "faces"),
        generic("edge", "Edge", "", "edges"),
    ])
}

fn layer_types() -> Value {
    json!([
        {"id":"part","format":"glb","label":"Part","default":true},
        {"id":"stock","format":"volume","label":"Stock left","default":true,"accent":"amber"},
        {"id":"paths","format":"segments","label":"Toolpath","default":true},
        {"id":"fixtures","format":"glb","label":"Workholding","default":true},
        {"id":"lens","format":"scalar","label":"Depth lens","default":true},
    ])
}

fn providers() -> Value {
    json!([
        {"id":"machine-feature","selection":["features","faces"],"status":"route","route":"/api/jobs/{id}/proposals"},
        {"id":"fix-issue","selection":["issue"],"status":"route","route":"/api/jobs/{id}/proposals"},
        {"id":"index-setup","selection":["faces","tool"],"status":"route","route":"/api/jobs/{id}/setups/suggest-indexes"},
        {"id":"auto-stock","selection":["part"],"status":"future"},
        {"id":"auto-fixture","selection":["setup"],"status":"future"},
    ])
}

pub(crate) fn manifest() -> &'static Value {
    static MANIFEST: OnceLock<Value> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        let libraries = presentation::libraries();
        json!({
            "version": 1,
            "toolpathKinds": libraries["operationKinds"],
            "entityKinds": entity_kinds(),
            "featureKinds": feature_kinds(),
            "layerTypes": layer_types(),
            "providers": providers(),
            "libraries": {
                "materials": libraries["materials"],
                "machines": libraries["machines"],
                "posts": libraries["posts"],
                "tools": libraries["tools"],
            },
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_asset_exists_and_every_module_is_listed() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/workbench");
        for asset in ASSETS {
            assert!(
                root.join(asset).is_file(),
                "missing workbench asset {asset}"
            );
        }
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let relative = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if relative.starts_with("tests") || relative.starts_with("node_modules") {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else if relative.ends_with(".js")
                    || relative.ends_with(".css")
                    || relative.ends_with(".html")
                {
                    assert!(
                        ASSETS.contains(&relative.as_str()),
                        "{relative} is not served"
                    );
                }
            }
        }
    }

    #[test]
    fn entity_fields_read_and_write_declared_paths() {
        for (kind, entity) in entity_kinds().as_object().unwrap() {
            for field in entity["fields"].as_array().unwrap() {
                assert!(
                    field["read"].is_string(),
                    "{kind}.{} has no read path",
                    field["key"]
                );
                let write = &field["write"];
                assert!(
                    write.is_null() || write["route"].is_string(),
                    "{kind}.{} write",
                    field["key"]
                );
                assert_eq!(field["editable"], json!(!write.is_null()));
            }
        }
    }
}
