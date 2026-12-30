//! Inventory survives across jobs. Only complete native cutters can be
//! copied to the job library. A saved machine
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
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, put},
};
use serde_json::{Map, Value, json};

use crate::{ApiError, JsonInput, presentation, sessions::App, write_atomic};

#[path = "shop_tools.rs"]
mod shop_tools;
#[path = "tool_schema.rs"]
mod tool_schema;

pub(super) fn tool_inventory() -> Value {
    tool_schema::manifest()
}

/// The subset the native job format accepts for cutters and holders.
pub(crate) const TOOL_FIELDS: &[&str] = &[
    "name",
    "type",
    "diameter",
    "flutes",
    "flute_length",
    "corner_radius",
    "point_angle",
    "angle",
    "tip_diameter",
    "barrel",
    "taper_angle",
    "tool_material",
    "thread_form",
    "thread_hand",
    "min_pitch_mm",
    "max_pitch_mm",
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
    Router::new().route("/api/shop", get(list)).route(
        "/api/shop/{section}/{id}",
        put(save).post(create).delete(remove),
    )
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
    let mut next = store.clone();
    let out = change(&mut next)?;
    if *store != next
        && let Some(path) = file(workspace)
    {
        let bytes = serde_json::to_vec_pretty(&next).map_err(ApiError::internal)?;
        write_atomic(&path, &bytes).map_err(ApiError::internal)?;
    }
    *store = next;
    Ok(out)
}

/// The tools kept in the shop, for a job that chooses from them alone.
pub(crate) fn tools(app: &App) -> Vec<Value> {
    with_store(app, |store| {
        Ok(store["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| shop_tools::projection(record).ok().flatten())
            .collect())
    })
    .unwrap_or_default()
}

async fn list(State(app): State<Arc<App>>) -> Result<Json<Value>, ApiError> {
    with_store(&app, |store| Ok(Json(view(store))))
}

async fn create(
    State(app): State<Arc<App>>,
    Path((section, id)): Path<(String, String)>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(section.as_str(), "machines" | "tools") {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "This shop section does not accept creation",
        ));
    }
    let record = validate(&section, &id, &body).map_err(ApiError::invalid)?;
    with_store(&app, |store| {
        let list = records(store, &section)?;
        if list.iter().any(|r| r["id"] == id.as_str()) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "A saved record already uses this ID",
            ));
        }
        list.push(record);
        Ok(Json(view(store)))
    })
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
            Some(existing) => {
                if section == "machines" && existing["base"] != record["base"] {
                    return Err(ApiError::invalid(
                        "The base profile defines the machine geometry. Create another machine to use a different base.",
                    ));
                }
                if section == "tools" && existing["type"] != record["type"] {
                    return Err(ApiError::invalid("Create a new tool to change its type."));
                }
                check_version(existing, body["version"].as_str())?;
                *existing = record;
            }
            None if section == "machines" => {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "This machine was removed from the shop",
                ));
            }
            None if body.get("version").is_some() => {
                return Err(ApiError::new(
                    StatusCode::NOT_FOUND,
                    "This tool was removed from the shop",
                ));
            }
            None => list.push(record),
        }
        Ok(Json(view(store)))
    })
}

fn check_version(record: &Value, expected: Option<&str>) -> Result<(), ApiError> {
    if record["version"].as_str().unwrap_or("original") != expected.unwrap_or("original") {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "This record has changed. Reopen the Shop before editing or removing it.",
        ));
    }
    Ok(())
}

async fn remove(
    State(app): State<Arc<App>>,
    Path((section, id)): Path<(String, String)>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    if section == "machines" && is_library_machine(&id) {
        return Err(ApiError::invalid(
            "Library machine profiles cannot be deleted.",
        ));
    }
    with_store(&app, |store| {
        let list = records(store, &section)?;
        if let Some(record) = list.iter().find(|r| r["id"] == id.as_str()) {
            check_version(record, params.get("version").map(String::as_str))?;
        }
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

fn is_library_machine(id: &str) -> bool {
    library_machine(id).is_some() || chipwise_cam::cutting::machine_profile(id).is_ok()
}

/// The selected library profile and the overrides a job owns from this
/// revision onward. The Shop is never consulted for planning or reopening.
pub(crate) fn selected_machine(app: &App, id: &str) -> Result<(Value, Option<String>), ApiError> {
    if library_machine(id).is_some() {
        return Ok((machine_settings(id, &Value::Null), None));
    }
    with_store(app, |store| {
        let record = store["machines"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|machine| machine["id"] == id)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "This machine was removed from the shop",
                )
            })?;
        // Validate persisted records too. A removed base or invalid override
        // cannot silently pick a different machine.
        let record = validate_machine(id, record).map_err(ApiError::invalid)?;
        let base = record["base"].as_str().expect("validated machine base");
        let name = record["name"].as_str().expect("validated machine name");
        Ok((machine_settings(base, &record), Some(name.to_owned())))
    })
}

fn machine_settings(base: &str, record: &Value) -> Value {
    let mut settings = json!({"profileId":base});
    for &field in MACHINE_OVERRIDES {
        settings[field] = record[field].clone();
    }
    settings
}

/// Saved records as the workbench shows them: a machine carries its base
/// machine's fields under its own name and overrides.
fn view(store: &Value) -> Value {
    let machines: Vec<Value> = store["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|record| {
            let base = library_machine(record["base"].as_str()?);
            let mut shown = base.cloned().unwrap_or_else(|| json!({}));
            shown["baseAvailable"] = json!(base.is_some());
            for (key, value) in record.as_object()? {
                shown[key] = value.clone();
            }
            shown["overrides"] = Value::Object(
                MACHINE_OVERRIDES
                    .iter()
                    .filter_map(|&key| record.get(key).map(|value| (key.into(), value.clone())))
                    .collect(),
            );
            shown["mine"] = json!(true);
            Some(shown)
        })
        .collect();
    let tools: Vec<Value> = store["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|record| record.is_object())
        .map(shop_tools::view)
        .collect();
    json!({"machines": machines, "tools": tools})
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
        "tools" => shop_tools::validate(id, body),
        _ => Err(format!("The shop keeps no {section}")),
    }
    .map(|mut record| {
        record["version"] = json!(uuid::Uuid::new_v4().to_string());
        record
    })
}

fn validate_machine(id: &str, body: &Value) -> Result<Value, String> {
    if is_library_machine(id) {
        return Err(format!("{id} is a library machine. Save it under a new id"));
    }
    let fields = body.as_object().ok_or("Send the machine as an object")?;
    let name = fields
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or("Give the machine a name")?;
    if name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err("Use a machine name of up to 120 characters".into());
    }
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
        if matches!(key.as_str(), "id" | "name" | "base" | "mine" | "version") || value.is_null() {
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
    fn failed_machine_write_keeps_the_previous_limits_in_memory() {
        let workspace = tempfile::tempdir().unwrap();
        let app = App::open_with_registry(Some(workspace.path().to_owned()), None).unwrap();
        let disk = file(app.workspace()).unwrap();
        let original = validate(
            "machines",
            "my-mill",
            &json!({"name":"Original","base":base(),"maxFeed":950}),
        )
        .unwrap();
        with_store(&app, |store| {
            records(store, "machines")?.push(original.clone());
            Ok(())
        })
        .unwrap();
        let stored = std::fs::read(&disk).unwrap();
        let saved: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(saved["machines"][0], original);

        // An atomic rename cannot overwrite a directory.
        let backup = disk.with_extension("saved");
        std::fs::rename(&disk, &backup).unwrap();
        std::fs::create_dir(&disk).unwrap();
        let error = with_store(&app, |store| {
            store["machines"][0]["maxFeed"] = json!(3100);
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(selected_machine(&app, "my-mill").unwrap().0["maxFeed"], 950);
        assert_eq!(std::fs::read(&backup).unwrap(), stored);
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
                view(&json!({"machines":[record]}))["machines"][0]["overrides"]["cornerBlendMm"],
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
            &json!({"name":"6 mm flat","type":"end_mill","diameter":6,"stickout":24,"corner_radius":0,"flutes":2,"flute_length":15,"shank_diameter":6,"overall_length":50,"holder_diameter":20,"holder_length":30}),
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
