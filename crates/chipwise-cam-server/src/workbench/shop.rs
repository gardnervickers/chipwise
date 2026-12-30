//! The shop store: records the operator keeps across jobs. A saved tool is
//! a cutter and its holder, ready to add to any job's tool library. A saved machine
//! is a library machine with the overrides a job can carry (spindle power,
//! speed range, maximum feed, rigid tapping) and a name of its own. Using
//! one for a job writes its base profile and overrides into the job's
//! machine settings, so planning reads it the way it reads any override.
//!
//! The store lives in `shop.json` in the server's workspace, or in memory
//! when the server runs without one.

use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use serde_json::{Map, Value, json};

use crate::{ApiError, JsonInput, presentation, sessions::App, write_atomic};

/// Fields a saved tool keeps: what a job's tool library accepts for a cutter
/// and its holder.
pub(crate) const TOOL_FIELDS: &[&str] = &[
    "name",
    "type",
    "diameter",
    "flutes",
    "flute_length",
    "corner_radius",
    "point_angle",
    "pitch_mm",
    "lead_mm",
    "neck_length",
    "neck_diameter",
    "stickout",
    "overall_length",
    "shank_diameter",
    "holder_diameter",
    "holder_length",
    "recipe",
];

/// Machine fields a saved machine may change; the job's machine overrides.
pub(crate) const MACHINE_OVERRIDES: &[&str] = &[
    "powerKw",
    "rpmMin",
    "rpmMax",
    "maxFeed",
    "rigidTap",
    "cornerBlendMm",
];

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/shop", get(list))
        .route("/api/shop/{section}/{id}", put(save).delete(remove))
}

type Stores = Mutex<HashMap<Option<PathBuf>, Value>>;

fn stores() -> &'static Stores {
    static STORES: OnceLock<Stores> = OnceLock::new();
    STORES.get_or_init(Default::default)
}

fn file(workspace: Option<&FsPath>) -> Option<PathBuf> {
    workspace.map(|dir| dir.join("shop.json"))
}

fn load(workspace: Option<&FsPath>) -> Value {
    let empty = || json!({"machines": [], "tools": []});
    let Some(path) = file(workspace) else {
        return empty();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return empty();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(store) if store.is_object() => store,
        // A shop that cannot be read is kept aside, not overwritten by the
        // empty one the next save would write.
        _ => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            let aside = path.with_file_name(format!("shop.json.unreadable-{stamp}"));
            match std::fs::rename(&path, &aside) {
                Ok(()) => eprintln!(
                    "The shop at {} could not be read; it is kept as {}",
                    path.display(),
                    aside.display()
                ),
                Err(error) => eprintln!(
                    "The shop at {} could not be read or set aside: {error}",
                    path.display()
                ),
            }
            empty()
        }
    }
}

/// Runs `change` on the store under its lock and saves the result.
fn with_store<T>(
    app: &App,
    change: impl FnOnce(&mut Value) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let workspace = app.workspace();
    let mut stores = stores().lock().map_err(ApiError::internal)?;
    let store = stores
        .entry(workspace.map(FsPath::to_path_buf))
        .or_insert_with(|| load(workspace));
    let before = store.clone();
    let out = change(store)?;
    if *store != before
        && let Some(path) = file(workspace)
    {
        let bytes = serde_json::to_vec_pretty(store).map_err(ApiError::internal)?;
        write_atomic(&path, &bytes).map_err(ApiError::internal)?;
    }
    Ok(out)
}

/// The tools kept in the shop, for a job that chooses from them alone.
pub(crate) fn tools(app: &App) -> Vec<Value> {
    with_store(app, |store| {
        Ok(store["tools"].as_array().cloned().unwrap_or_default())
    })
    .unwrap_or_default()
}

async fn list(State(app): State<Arc<App>>) -> Result<Json<Value>, ApiError> {
    with_store(&app, |store| Ok(Json(view(store))))
}

async fn save(
    State(app): State<Arc<App>>,
    Path((section, id)): Path<(String, String)>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let record = validate(&section, &id, &body).map_err(ApiError::invalid)?;
    with_store(&app, |store| {
        let list = records(store, &section)?;
        match list.iter_mut().find(|r| r["id"] == id.as_str()) {
            Some(existing) => *existing = record,
            None => list.push(record),
        }
        Ok(Json(view(store)))
    })
}

async fn remove(
    State(app): State<Arc<App>>,
    Path((section, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    with_store(&app, |store| {
        let list = records(store, &section)?;
        let before = list.len();
        list.retain(|r| r["id"] != id.as_str());
        if list.len() == before {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                format!("No saved record {id}"),
            ));
        }
        Ok(Json(view(store)))
    })
}

fn records<'a>(store: &'a mut Value, section: &str) -> Result<&'a mut Vec<Value>, ApiError> {
    if !matches!(section, "machines" | "tools") {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("The shop keeps no {section}"),
        ));
    }
    if !store[section].is_array() {
        store[section] = json!([]);
    }
    Ok(store[section].as_array_mut().expect("array just set"))
}

fn library_machine(id: &str) -> Option<&'static Value> {
    presentation::libraries()["machines"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == id)
}

/// Saved records as the workbench shows them: a machine carries its base
/// machine's fields under its own name and overrides.
fn view(store: &Value) -> Value {
    let machines: Vec<Value> = store["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| {
            let base = library_machine(record["base"].as_str()?)?;
            let mut shown = base.clone();
            for (key, value) in record.as_object()? {
                shown[key] = value.clone();
            }
            // Keep inheritance distinct from an explicit override even when
            // the profile has a numeric tolerance.
            shown["cornerBlendMm"] = record["cornerBlendMm"].clone();
            shown["mine"] = json!(true);
            Some(shown)
        })
        .collect();
    let tools: Vec<Value> = store["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| {
            let mut shown = tool.clone();
            if let Ok(recipe) = chipwise_cam::cutting::CutRecipe::for_tool(tool) {
                shown["recipe"] = json!(recipe);
            }
            shown["mine"] = json!(true);
            shown
        })
        .collect();
    json!({"machines": machines, "tools": tools})
}

fn validate_tool(id: &str, body: &Value) -> Result<Value, String> {
    let fields = body.as_object().ok_or("Send the tool as an object")?;
    let mut record = Map::new();
    record.insert("id".into(), json!(id));
    for (key, value) in fields {
        if matches!(key.as_str(), "id" | "mine") || value.is_null() {
            continue;
        }
        if !TOOL_FIELDS.contains(&key.as_str()) {
            return Err(format!("A saved tool cannot keep {key}"));
        }
        let ok = match key.as_str() {
            "name" | "type" => value.as_str().is_some_and(|text| !text.trim().is_empty()),
            "recipe" => {
                let recipe: chipwise_cam::cutting::CutRecipe =
                    serde_json::from_value(value.clone())
                        .map_err(|e| format!("Invalid cutting recipe. {e}"))?;
                recipe.validate()?;
                true
            }
            "diameter" => value.as_f64().is_some_and(|n| n.is_finite() && n > 0.),
            _ => value.as_f64().is_some_and(|n| n.is_finite() && n >= 0.),
        };
        if !ok {
            return Err(format!("{key} is not a valid value"));
        }
        record.insert(key.clone(), value.clone());
    }
    for required in ["name", "type", "diameter"] {
        if !record.contains_key(required) {
            return Err(format!("A saved tool needs a {required}"));
        }
    }
    Ok(Value::Object(record))
}

fn validate(section: &str, id: &str, body: &Value) -> Result<Value, String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("A saved record id uses letters, digits, - and _".into());
    }
    match section {
        "machines" => validate_machine(id, body),
        "tools" => validate_tool(id, body),
        _ => Err(format!("The shop keeps no {section}")),
    }
}

fn validate_machine(id: &str, body: &Value) -> Result<Value, String> {
    if library_machine(id).is_some() {
        return Err(format!("{id} is a library machine. Save it under a new id"));
    }
    let fields = body.as_object().ok_or("Send the machine as an object")?;
    let name = fields
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or("Give the machine a name")?;
    let base_id = fields
        .get("base")
        .and_then(Value::as_str)
        .ok_or("Name the library machine it is based on")?;
    let base = library_machine(base_id).ok_or_else(|| format!("Unknown machine {base_id}"))?;
    let mut record = Map::new();
    record.insert("id".into(), json!(id));
    record.insert("name".into(), json!(name));
    record.insert("base".into(), json!(base_id));
    for (key, value) in fields {
        if matches!(key.as_str(), "id" | "name" | "base" | "mine") || value.is_null() {
            continue;
        }
        if !MACHINE_OVERRIDES.contains(&key.as_str()) {
            return Err(format!("A saved machine cannot change {key}"));
        }
        let ok = if key == "cornerBlendMm" && value == "unbounded" {
            true
        } else if key == "rigidTap" {
            value.is_boolean()
        } else {
            value.as_f64().is_some_and(|n| n.is_finite() && n > 0.)
        };
        if !ok {
            return Err(format!(
                "{key} must be {}",
                if key == "rigidTap" {
                    "true or false"
                } else if key == "cornerBlendMm" {
                    "a positive number or unbounded"
                } else {
                    "a positive number"
                }
            ));
        }
        record.insert(key.clone(), value.clone());
    }
    let rpm = |key: &str| record.get(key).or(base.get(key)).and_then(Value::as_f64);
    if let (Some(min), Some(max)) = (rpm("rpmMin"), rpm("rpmMax"))
        && min > max
    {
        return Err("The lowest spindle speed must be at most the highest".into());
    }
    Ok(Value::Object(record))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> String {
        presentation::libraries()["machines"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// An unreadable shop file is set aside with its bytes, so the empty
    /// shop the next save writes does not replace it.
    #[test]
    fn an_unreadable_shop_is_kept_aside() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("shop.json");
        std::fs::write(&path, b"{\"tools\": [").unwrap();
        assert_eq!(
            load(Some(workspace.path())),
            json!({"machines": [], "tools": []})
        );
        assert!(!path.exists());
        let aside: Vec<_> = std::fs::read_dir(workspace.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        let [kept] = aside.as_slice() else {
            panic!("{aside:?}");
        };
        assert!(
            kept.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("shop.json.unreadable-")
        );
        assert_eq!(std::fs::read(kept).unwrap(), b"{\"tools\": [");
    }

    #[test]
    fn saved_machines_keep_only_job_overrides() {
        let record = validate(
            "machines",
            "my-mill",
            &json!({"name":" My mill ","base":base(),"rpmMax":8000,"rigidTap":true,"cornerBlendMm":0.05,"mine":true}),
        )
        .unwrap();
        assert_eq!(record["name"], "My mill");
        assert_eq!(record["rpmMax"], 8000);
        assert_eq!(record["cornerBlendMm"], 0.05);
        assert!(record.get("mine").is_none());
        let view = view(&json!({"machines":[record]}));
        assert_eq!(view["machines"][0]["mine"], true);
        assert_eq!(view["machines"][0]["rpmMax"], 8000);
        assert!(view["machines"][0]["travelX"].is_number());
    }

    #[test]
    fn saved_machines_keep_corner_inheritance_and_unbounded_distinct() {
        let mut machine = json!({"name":"My mill","base":base()});
        for value in [Value::Null, json!("unbounded"), json!(0.01)] {
            machine["cornerBlendMm"] = value.clone();
            let record = validate("machines", "mill", &machine).unwrap();
            assert_eq!(
                view(&json!({"machines":[record]}))["machines"][0]["cornerBlendMm"],
                value
            );
        }
        for value in [json!("unlimited"), json!(0), json!(-1)] {
            machine["cornerBlendMm"] = value;
            assert!(validate("machines", "mill", &machine).is_err());
        }
    }

    #[test]
    fn saved_tools_keep_cutter_and_holder_fields() {
        let tool = validate(
            "tools",
            "my-6mm",
            &json!({"name":"6 mm flat","type":"end_mill","diameter":6,"stickout":24,"corner_radius":0}),
        )
        .unwrap();
        assert_eq!(tool["stickout"], 24);
        assert_eq!(view(&json!({"tools":[tool]}))["tools"][0]["mine"], true);
    }

    #[test]
    fn rejects_what_a_job_cannot_carry() {
        let b = base();
        let bad = [
            (
                "machines",
                "my-mill",
                json!({"name":"A","base":b,"travelX":900}),
            ),
            (
                "machines",
                "my-mill",
                json!({"name":"A","base":b,"rpmMin":9000,"rpmMax":100}),
            ),
            (
                "machines",
                "my-mill",
                json!({"name":"A","base":b,"maxFeed":-1}),
            ),
            ("machines", "my-mill", json!({"name":"","base":b})),
            ("machines", "my-mill", json!({"name":"A","base":"nope"})),
            ("machines", "bad id", json!({"name":"A","base":b})),
            ("machines", b.as_str(), json!({"name":"A","base":b})),
            ("tools", "t1", json!({"name":"A"})),
            ("tools", "t1", json!({"name":"A","type":"x","diameter":0})),
            (
                "tools",
                "t1",
                json!({"name":"A","type":"x","diameter":6,"holder":"BT30"}),
            ),
            ("posts", "p1", json!({"name":"A"})),
        ];
        for (section, id, body) in bad {
            assert!(
                validate(section, id, &body).is_err(),
                "{section} {id} {body}"
            );
        }
    }
}
