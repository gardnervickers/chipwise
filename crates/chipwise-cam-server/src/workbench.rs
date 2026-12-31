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
use chipwise_cam::{
    Planned,
    spec::{
        SettingFamily,
        picker::{self, Stage},
    },
};
use serde_json::{Value, json};

use crate::{ApiError, JsonInput, draft::Draft, presentation, sessions::App};

#[path = "workbench/help.rs"]
mod help;
#[path = "workbench/issues.rs"]
mod issues;
pub(crate) use issues::{collect as collect_issues, round_numbers};
#[path = "workbench/shop.rs"]
pub(crate) mod shop;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/manifest", get(|| async { Json(manifest()) }))
        .route("/api/jobs/{id}/commands", post(commands))
        .route("/api/jobs/{id}/issues", get(issues::issues))
        .merge(shop::router())
        // The workbench is the app. The old UI stays at /index.html until it
        // is removed.
        .route("/", get(|| async { Redirect::temporary("/wb/") }))
        .route("/wb", get(|| async { Redirect::permanent("/wb/") }))
        .route("/wb/", get(|| async { asset("index.html") }))
        .route(
            "/wb/{*path}",
            get(|Path(path): Path<String>| async move { asset(&path) }),
        )
}

/// Several edits applied as one revision and one undo step. Each command
/// names an edit the job routes already accept: `{action, target?, body}`.
/// An edit can use `targetFrom` instead of `target` to name an operation
/// created earlier in the batch, by zero-based command index.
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
    "setupSettings",
    "setupEdit",
    "setupDelete",
    "bodies",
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

/// An edit can change the interpretation of existing picks without resending them.
pub(super) fn needs_pick_plan(
    draft: &Draft,
    action: &str,
    target: Option<&str>,
    body: &Value,
) -> bool {
    matches!(action, "add" | "edit") && crate::draft::has_explicit_targets(&body["targets"])
        || action == "edit" && target.is_some_and(|id| draft.edits_contour_depth(id, body))
}

/// Whether any command refers to geometry of a finished plan.
pub(super) fn batch_needs_plan(draft: &Draft, body: &Value) -> bool {
    batch_commands(body).is_ok_and(|commands| {
        commands.iter().any(|command| {
            // Adds supply their own picks. Duplicates inherit the source's.
            let target = command["target"].as_str().or_else(|| {
                let index = usize::try_from(command["targetFrom"].as_u64()?).ok()?;
                commands.get(index)?["target"].as_str()
            });
            needs_pick_plan(
                draft,
                command["action"].as_str().unwrap_or_default(),
                target,
                &command["body"],
            )
        })
    })
}

/// Direct edits, commands in a batch and proposal trials use the same
/// option checks. Each command sees the operations the earlier ones made.
pub(super) fn apply_edit(
    draft: &mut Draft,
    action: &str,
    target: Option<&str>,
    body: &Value,
    prior: Option<&Planned>,
    part: &chipwise_cam::Part,
) -> Result<Value, ApiError> {
    draft
        .check_options(action, target, body)
        .map_err(ApiError::options)?;
    draft
        .edit(action, target, body, prior, part)
        .map_err(|error| {
            let labels = presentation::DiagnosticLabels::new(Some(draft), prior);
            ApiError::invalid(labels.edit_text(&error))
        })
}

pub(super) fn apply_batch(
    draft: &mut Draft,
    body: &Value,
    prior: Option<&Planned>,
    part: &chipwise_cam::Part,
) -> Result<Value, ApiError> {
    let commands = batch_commands(body).map_err(ApiError::invalid)?;
    let mut results: Vec<Value> = Vec::new();
    let mut op_id = Value::Null;
    for command in commands {
        let action = command["action"].as_str().unwrap_or_default();
        if !BATCH_ACTIONS.contains(&action) {
            return Err(ApiError::invalid(format!("unknown command {action:?}")));
        }
        if command["body"].get("groupOverrides").is_some() {
            return Err(ApiError::invalid(
                "Edit geometry group overrides on the current operation outside the batch.",
            ));
        }
        let target = if let Some(index) = command.get("targetFrom") {
            if action != "edit" || command.get("target").is_some() {
                return Err(ApiError::invalid(
                    "Only an edit without a target can use targetFrom.",
                ));
            }
            let created = index
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .filter(|&i| i < results.len())
                .filter(|&i| matches!(commands[i]["action"].as_str(), Some("add" | "duplicate")))
                .and_then(|i| results[i]["opId"].as_str())
                .ok_or_else(|| {
                    ApiError::invalid("targetFrom must identify an earlier add or duplicate.")
                })?;
            Some(created)
        } else {
            command["target"].as_str()
        };
        let empty = json!({});
        let result = apply_edit(
            draft,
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

// The workbench is the page, the bundle esbuild makes of its TypeScript
// (build.rs), three.js (loaded once through the page's import map) and the
// fonts.
macro_rules! workbench_assets {
    ($($file:literal),+ $(,)?) => {
        fn bytes(path: &str) -> Option<&'static [u8]> {
            match path {
                "app.js" => Some(include_bytes!(concat!(env!("OUT_DIR"), "/workbench/app.js"))),
                "app.css" => Some(include_bytes!(concat!(env!("OUT_DIR"), "/workbench/app.css"))),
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
    // The simulation worker: sim.js starts itself in a Worker from its own
    // URL, so it is served as well as bundled.
    "sim.js",
    "vendor/three.module.min.js",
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

/// A setup's own value, written with the `setupSettings` command on that setup.
fn setup_setting(path: &str) -> Value {
    json!({"route":"command","action":"setupSettings","path":path})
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

        },
        "machine": {
            "label": "Machine",
            "summary": "{profile}",
            "fields": [
                with(field("machineProfile","Machine","choice","machine.profileId",settings("machine.profileId")),
                    json!({"library":"machines","scope":"job"})),
                with(field("post","Post","choice","post",settings("post")), json!({"library":"posts","scope":"job"})),
                with(field("coolant","Coolant","choice","coolant",settings("coolant")), json!({"scope":"job",
                    // Modes the job's post or machine cannot drive, with why.
                    "unsupported":"coolantStatus.unsupported",
                    "choices":choices(&[("auto","Auto"),("flood","Flood (M8)"),("mist","Mist (M7)"),("air","Air blast"),("off","Off")])})),
            ],
        },
        "job": {
            "label": "Job",
            "summary": "Stock grid {stockAccuracy}",
            "fields": [
                with(field("stockAccuracy","Stock grid","choice","simulation.accuracy",settings("simulation.accuracy")), json!({"scope":"job",
                    "default":"normal",
                    "choices":choices(&[("normal","Normal"),("fine","Fine"),("finest","Finest"),("custom","Custom")])})),
            ],
        },
        "fixture": {
            "label": "Workholding",
            "summary": "{kind} · grips {gripDepth} mm",
            // Each setup has its own workholding: the type and the vise
            // are that setup's settings, never shared with another setup.
            "fields": [
                with(field("kind","Type","choice","workholding.value",setup_setting("fixture")), json!({"scope":"setup",
                    "source":"workholding.source",
                    "choices":choices(&[("vise","Vise"),("clamps","Clamps"),("plate","Fixture plate"),("none","None")])})),
                with(field("gripDepth","Grip depth","number","fixtures.vise.gripDepth",setup_setting("vise.gripDepth")),
                    with(mm.clone(), json!({"scope":"setup","source":"fixtures.vise.gripDepthSource","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("jawWidth","Jaw width","number","fixtures.vise.jawWidth",setup_setting("vise.jawWidth")),
                    with(mm.clone(), json!({"scope":"setup","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("jawThickness","Jaw thickness","number","fixtures.vise.jawThickness",setup_setting("vise.jawThickness")),
                    with(mm.clone(), json!({"scope":"setup","tier":"standard","visibleWhen":{"key":"kind","in":["vise"]}}))),
                with(field("clearance","Clearance above jaws","number","fixtures.vise.clearance",setup_setting("vise.clearance")),
                    with(mm.clone(), json!({"scope":"setup","tier":"standard","visibleWhen":{"key":"kind","in":["vise"]}}))),
                // Every tool keeps this far from the setup's fixtures, and
                // the replay checks the posted program against it.
                with(field("fixtureClearance","Keep tools this far from fixtures","number","fixtureClearance",setup_setting("fixtureClearance")),
                    with(mm.clone(), json!({"scope":"setup","default":0}))),
                with(field("underStockClearance","Clearance under stock","number","fixtures.vise.underStockClearance",setup_setting("vise.underStockClearance")),
                    with(mm.clone(), json!({"scope":"setup","tier":"standard","source":"fixtures.vise.underStockClearanceSource","visibleWhen":{"key":"kind","in":["vise"]}}))),
            ],

        },
        "setup": {
            "label": "Setup",
            // Each setup keeps its own origin, offset, workholding and keep-out
            // items; `group` names the section of the settings pane.
            "fields": [
                with(field("originX","X zero","choice","origin.x",setup_setting("origin.x")), json!({"group":"Work origin",
                    "choices":choices(&[("min","Left edge"),("center","Centre"),("max","Right edge")])})),
                with(field("originY","Y zero","choice","origin.y",setup_setting("origin.y")), json!({"group":"Work origin",
                    "choices":choices(&[("min","Front edge"),("center","Centre"),("max","Back edge")])})),
                with(field("originZ","Z zero","choice","origin.z",setup_setting("origin.z")), json!({"group":"Work origin",
                    "choices":choices(&[("stockTop","Top of stock"),("partTop","Top of part"),("center","Middle"),("bottom","Bottom")])})),
                with(field("originRef","Measured from","choice","origin.reference",setup_setting("origin.ref")), json!({"group":"Work origin",
                    "choices":choices(&[("stock","Stock"),("part","Part")])})),
                // A shift of the zero from the point chosen above, along the setup's axes.
                with(field("originShiftX","Shift X","number","origin.offset.0",setup_setting("origin.offset.0")),
                    with(mm.clone(), json!({"group":"Work origin","default":0}))),
                with(field("originShiftY","Shift Y","number","origin.offset.1",setup_setting("origin.offset.1")),
                    with(mm.clone(), json!({"group":"Work origin","default":0}))),
                with(field("originShiftZ","Shift Z","number","origin.offset.2",setup_setting("origin.offset.2")),
                    with(mm.clone(), json!({"group":"Work origin","default":0}))),
                with(field("wcs","Work offset","choice","wcs",setup_setting("wcs")), json!({"group":"Work origin",
                    "choices":choices(&[("G54","G54"),("G55","G55"),("G56","G56"),("G57","G57"),("G58","G58"),("G59","G59"),
                        ("G59.1","G59.1"),("G59.2","G59.2"),("G59.3","G59.3")])})),
                with(field("touchOff","Touch off","text","touchOff",Value::Null), json!({"group":"Work origin","wide":true})),
                with(field("keepOut","Keep clear of","items","fixtures.items",fixtures("items")), json!({"group":"Things to avoid",
                    "widget":"items","wide":true})),
                with(field("operatorNote","Operator note","text","operatorNote",setup_setting("note")), json!({"group":"Notes","wide":true})),
                // Only a setup on a machine with a table rotary carries an axis.
                with(field("rotaryAxis","Rotary axis","axis","rotaryAxis",setup_setting("rotaryAxis")), json!({"group":"Rotary",
                    "widget":"axis","wide":true,"needs":"rotaryAxis"})),
            ],
            // A new setup is named by the side of the part facing the spindle.
            "create": {"route":"setup","field":"side","label":"Add a setup","choices":choices(&[
                ("top","Top"),("bottom","Bottom"),("front","Front"),("back","Back"),("left","Left"),("right","Right"),
            ])},
        },
    })
}

/// Labels and dimension templates for recognized features. A kind whose name
/// a toolpath kind shares is named by its analysis family instead, mapped the
/// same way the feature list maps it. `address` says how a toolpath targets one (by
/// feature id, by its faces, or as an edge); `generic` kinds lose to a
/// specific feature when both own the picked face.
fn feature_kinds() -> Value {
    // `plural` is only given when adding "s" to the label is wrong.
    let kind = |name: &str, label: &str, plural: Option<&str>, dimensions: &str| {
        let id = crate::geometry::feature_kind(name).unwrap_or(name);
        let plural = plural.map_or_else(|| format!("{}s", label.to_lowercase()), str::to_owned);
        json!({"id":id,"label":label,"plural":plural,"dimensions":dimensions,"address":"features","generic":false})
    };
    let generic = |id: &str, label: &str, dimensions: &str, address: &str| json!({"id":id,"label":label,"dimensions":dimensions,"address":address,"generic":true});
    json!([
        kind(
            "hole",
            "Hole",
            None,
            "Ø{dia} · {depth} long · starts {opening.recess} from rim",
        ),
        kind("open_pockets", "Pocket", None, "{depth} deep"),
        kind("slots", "Slot", None, "{size} wide · {depth} deep"),
        kind("bosses", "Boss", Some("bosses"), "{size}"),
        kind("step_level", "Step", None, "floor at Z{z}"),
        kind("through_step", "Through step", None, "floor at Z{z}"),
        kind("riser", "Riser", None, "top at Z{z}"),
        kind("oriented_chamfers", "Chamfer", None, "at Z{z}"),
        kind("fillet", "Fillet", None, "at Z{z}"),
        generic(crate::geometry::FACE, "Face", "at Z{z}", "faces"),
        generic(crate::geometry::EDGE, "Edge", "", "edges"),
    ])
}

/// The Shop: what the operator has on hand. Each section lists records from
/// a library or from the job, shows them with grouped fields, and says how a
/// record is chosen for the job (`use`) or edited (`write`). The workbench
/// draws every section from this description.
fn shop_sections() -> Value {
    let f = |key: &str, label: &str, unit: &str| json!({"key":key,"label":label,"unit":unit,"type":"number"});
    let text = |key: &str, label: &str| json!({"key":key,"label":label,"unit":"","type":"text"});
    // Tool types are the ones the job's tools already carry, so the list
    // follows the catalog instead of a second copy here.
    let tool_types = json!({"from": "records"});
    let machine_fields: Vec<&str> = std::iter::once("name")
        .chain(shop::MACHINE_OVERRIDES.iter().copied())
        .collect();
    json!([
        {
            "id": "machines", "label": "Machines", "new": "New machine",
            "list": {"library": "machines", "store": "machines"}, "title": "{name}",
            "summary": "{travelX} × {travelY} × {travelZ} · {toolSlots} tools",
            "current": "machine.profileId",
            "use": {"route": "settings", "path": "machine.select", "label": "Use for this job"},
            "store": {"route": "/api/shop/machines/{id}", "base": "base",
                "fields": machine_fields,
                "copy": "Customize a copy", "delete": "Delete machine",
                "mine": "Jobs save a snapshot of the base profile and these limits."},
            "drawing": "machine",
            "note": "Jobs check travel, spindle and tool slots against this machine.",
            "groups": [
                {"label": "Travel", "fields": [f("travelX","X","mm"), f("travelY","Y","mm"), f("travelZ","Z","mm")]},
                {"label": "Spindle", "fields": [f("rpmMax","Max speed","rpm"), f("rpmMin","Min speed","rpm"), f("powerKw","Power","kW"),
                    json!({"key":"rigidTap","label":"Rigid tapping","unit":"","type":"bool"})]},
                {"label": "Motion", "fields": [f("rapid","Rapid","mm/min"), f("maxFeed","Max cutting feed","mm/min"),
                    // Programs set no G64, so the controller's own setting rounds corners.
                    with(f("cornerBlendMm","Corner blending","mm"), json!({"empty":"G64, no limit"}))]},
                {"label": "Tool change", "fields": [f("toolSlots","Slots",""), f("toolChangeSeconds","Change time","s")]},
                {"label": "About", "fields": [with(text("name","Name"), json!({"wide":true})), with(text("description","Description"), json!({"wide":true}))]},
            ],
        },
        {
            "id": "tools", "label": "Tools", "new": "New tool",
            "inventory": shop::tool_inventory(),
            "list": {"job": "toolLibrary", "store": "tools"}, "title": "T{number} · {name}", "summary": "{description}",
            "write": {"route": "tool"},
            // A draft is copied only when the operator clicks New tool.
            // It never enters the shop or bundled inventory automatically.
            "newByType":{"slot_mill":{
                "name":"Example slot mill · check dimensions","type":"slot_mill",
                "diameter":10.,"flutes":4,"flute_length":2.,"neck_diameter":4.,
                "neck_length":10.,"shank_diameter":10.,"stickout":20.,
                "overall_length":50.,"holder_diameter":25.,"holder_length":40.
            }},
            // Tools kept in the shop are not in any job until added to one.
            "store": {"route": "/api/shop/tools/{id}", "fields": shop::TOOL_FIELDS, "title": "{name}",
                "copy": "Keep in my shop", "add": "Add to this job", "delete": "Remove from the shop",
                "heading": "In your shop", "mine": "Kept in your shop for any job. Adding it puts a copy in this job's library."},
            "drawing": "tool", "rack": true,
            "note": "Tools belong to this job's library. Toolpaths pick from here.",
            "groups": [
                {"label": "Cutter", "fields": [
                    with(text("name","Name"), json!({"wide":true})),
                    with(text("type","Type"), json!({"type":"choice","choices":tool_types})),
                    f("diameter","Diameter","mm"), f("flutes","Flutes",""),
                    with(f("flute_length","Flute length","mm"),json!({"except":["slot_mill"]})),
                    with(f("corner_radius","Corner radius","mm"),json!({"except":["slot_mill"]})),
                    f("point_angle","Point angle","°"),
                ]},
                {"label": "Default cutting recipe", "section":"recipe", "fields": [
                    f("rpm","Spindle","rpm"),
                    with(f("feed","Cutting","mm/min"),json!({"except":["tap"]})),
                    with(f("plunge","Plunge / ramp","mm/min"),json!({"except":["tap","drill","spot_drill","reamer","thread_mill"]})),
                    with(f("stepdown","Stepdown / peck","mm"),json!({"except":["tap","spot_drill","reamer","thread_mill"]})),
                    with(f("stepover","Stepover","mm"),json!({"except":["tap","drill","spot_drill","reamer","thread_mill"]})),
                ]},
                {"label": "Head and neck", "types":["slot_mill"], "fields": [
                    f("flute_length","Head thickness","mm"),
                    f("neck_diameter","Neck diameter","mm"), f("neck_length","Length above head","mm"),
                ]},
                {"label": "In the holder", "fields": [
                    f("stickout","Stickout","mm"), f("overall_length","Overall length","mm"),
                    f("shank_diameter","Shank","mm"),
                    f("holder_diameter","Holder diameter","mm"), f("holder_length","Holder length","mm"),
                ]},
                // A plug tap's longer lead takes its tip further past the last full thread.
                {"label": "Thread", "types": [chipwise_tools::ToolKind::Tap.label()], "fields": [
                    f("pitch_mm","Pitch","mm"), f("lead_mm","Lead","mm"),
                ]},
            ],
        },
        {
            "id": "materials", "label": "Materials", "new": null,
            "list": {"library": "materials"}, "title": "{name}", "summary": "{group}",
            "current": "material",
            "use": {"route": "settings", "path": "material", "label": "Use for this job"},
            "note": "The cutting calculator uses this material when requested.",
            "groups": [
                {"label": "Material", "fields": [text("group","Family"), text("recommendedCoolant","Coolant"),
                    with(text("description","Notes"), json!({"wide":true}))]},
            ],
        },
        {
            "id": "posts", "label": "Posts", "new": null,
            "list": {"library": "posts"}, "title": "{name}", "summary": "{ext} · {source}",
            "current": "post",
            "use": {"route": "settings", "path": "post", "label": "Use for this job"},
            "note": "The post turns toolpaths into the program your controller runs.",
            "groups": [
                {"label": "Post", "fields": [text("ext","File type"), text("version","Version"), text("source","Source")]},
            ],
        },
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

/// The steps of the Setup stage, in the order a machinist takes them. The
/// workbench lists them for each setup and opens one at a time; the last,
/// Zero, is the gate: a setup's toolpaths stay locked until its zero is set.
fn setup_route() -> Value {
    json!([
        {"id":"part","label":"Part","hint":"Which bodies are the part","shows":"file"},
        {"id":"stock","label":"Stock","hint":"Size, allowances and material"},
        {"id":"fixture","label":"Fixture","hint":"What holds the part, and what to keep clear of"},
        {"id":"placement","label":"Placement","hint":"Whether everything clears the workholding","shows":"checks"},
        {"id":"rotary","label":"Rotary axis","hint":"The line the part turns about on the rotary table","needs":"rotaryAxis"},
        {"id":"zero","label":"Zero","hint":"Where the work offset sits on the part","gate":true},
    ])
}

/// Which setup step shows each entity field. `machine` lives in the top bar
/// for the whole job; fields with no step stay where they are.
const FIELD_STEPS: &[(&str, &str, &str)] = &[
    ("stock", "material", "stock"),
    ("stock", "sides", "stock"),
    ("stock", "top", "stock"),
    ("stock", "bottom", "stock"),
    ("machine", "machineProfile", "machine"),
    ("fixture", "kind", "fixture"),
    ("fixture", "jawWidth", "fixture"),
    ("fixture", "jawThickness", "fixture"),
    // A setup's vise is set up in one place, with what else holds it.
    ("fixture", "gripDepth", "fixture"),
    ("fixture", "clearance", "fixture"),
    ("fixture", "underStockClearance", "fixture"),
    ("fixture", "fixtureClearance", "fixture"),
    ("setup", "keepOut", "fixture"),
    ("setup", "operatorNote", "placement"),
    ("setup", "originX", "zero"),
    ("setup", "originY", "zero"),
    ("setup", "originZ", "zero"),
    ("setup", "originRef", "zero"),
    ("setup", "originShiftX", "zero"),
    ("setup", "originShiftY", "zero"),
    ("setup", "originShiftZ", "zero"),
    ("setup", "wcs", "zero"),
    ("setup", "touchOff", "zero"),
    ("setup", "rotaryAxis", "rotary"),
];

fn with_steps(mut kinds: Value) -> Value {
    for (entity, key, step) in FIELD_STEPS {
        let field = kinds[*entity]["fields"]
            .as_array_mut()
            .and_then(|fields| fields.iter_mut().find(|field| field["key"] == *key))
            .unwrap_or_else(|| panic!("{entity}.{key} names no entity field"));
        field["step"] = json!(step);
    }
    kinds
}

/// The steps of a toolpath, in the order a programmer thinks in. `targets`
/// marks the step that holds what the toolpath cuts.
fn operation_route() -> Value {
    json!([
        {"id":"tool","label":"Tool","hint":"The cutter, its stickout and its speeds"},
        {"id":"geometry","label":"Geometry","hint":"What it cuts, and where it stays","targets":true},
        {"id":"heights","label":"Heights","hint":"Where it starts, stops and retracts"},
        {"id":"passes","label":"Passes","hint":"Stepover, stepdown and stock to leave"},
        {"id":"linking","label":"Linking","hint":"Leads, ramps and moves between cuts"},
    ])
}

/// The toolpath step for each field family, matched on the spec's own
/// families so a new family has to choose a step. Hole fields that say how
/// deep go with Heights; the rest of a hole cycle goes with Passes.
fn family_step(family: SettingFamily) -> &'static str {
    use SettingFamily as F;
    match family {
        F::Tool | F::Feeds | F::Coolant => "tool",
        F::FinishLimits | F::Rest | F::Tabs | F::Geometry => "geometry",
        F::Heights => "heights",
        F::Cut | F::Allowances | F::Threads | F::Swarf | F::Orientation | F::Holes => "passes",
        F::Leads | F::Links => "linking",
    }
}

const FAMILIES: [SettingFamily; 16] = {
    use SettingFamily as F;
    [
        F::Cut,
        F::Feeds,
        F::Heights,
        F::Leads,
        F::Links,
        F::Orientation,
        F::Coolant,
        F::Tool,
        F::Allowances,
        F::Holes,
        F::Threads,
        F::Tabs,
        F::FinishLimits,
        F::Rest,
        F::Swarf,
        F::Geometry,
    ]
};
const DEPTH_FIELDS: &[&str] = &[
    "depthZ",
    "drillDepth",
    "drillTipZ",
    "holeEntryZ",
    "boreEntryZ",
    "fullDiameterDepth",
    "modelBoreDepth",
    "modelBoreEndZ",
];

/// Tags every toolpath field with its step, and with `core` when its value
/// sums up a folded step. Every field the inspector keeps is shown in its
/// step; nothing is tucked behind a fold.
fn with_operation_steps(mut kinds: Value) -> Value {
    for kind in kinds.as_array_mut().into_iter().flatten() {
        let id = kind["id"].as_str().unwrap_or_default().to_owned();
        let display = chipwise_cam::spec::client_display(&id);
        let picked_envelope = chipwise_cam::spec::spec_for_client(&id)
            .or_else(|| chipwise_cam::spec::spec(&id))
            .is_some_and(|strategy| {
                use chipwise_cam::spec::OpKind;
                matches!(
                    strategy.native_kind,
                    OpKind::FlatFinish | OpKind::SwarfFinish
                ) || chipwise_cam::finish_selection::supports_kind(strategy.native_kind.as_str())
            });
        if let Some(fields) = kind["schema"]["fields"].as_array_mut() {
            feed_rows(&id, fields);
            linking_rows(fields);
            automatic_rows(fields);
        }
        height_band(kind);
        let exit = kind["schema"]["heights"]["throughBottom"]
            .as_str()
            .map(str::to_owned);
        use chipwise_cam::spec::settings::{
            ALLOW_FINISH_RAMPS, FINISH_END, FINISH_START, RAMP, RAMP_ANGLE, STOCK_TO_LEAVE,
        };
        let finish_ramps = kind["schema"]["fields"].as_array().is_some_and(|fields| {
            fields
                .iter()
                .any(|field| field["key"] == ALLOW_FINISH_RAMPS.client)
        });
        for field in kind["schema"]["fields"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let name = field["family"].as_str().unwrap_or_default();
            let key = field["key"].as_str().unwrap_or_default().to_owned();
            let key = key.as_str();
            let family = FAMILIES
                .into_iter()
                .find(|family| family.as_str() == name)
                .unwrap_or_else(|| panic!("field family {name:?} ({key}) is not a spec family"));
            let finishing_ramp_feed = finish_ramps && key == RAMP.client;
            if finish_ramps && key == RAMP_ANGLE.client {
                field["family"] = json!(SettingFamily::Links.as_str());
            }
            let step = if finishing_ramp_feed {
                "linking"
            } else if family == SettingFamily::Holes && DEPTH_FIELDS.contains(&key) {
                "heights"
            } else if key == chipwise_cam::spec::settings::LINKING.client
                || (finish_ramps && key == STOCK_TO_LEAVE.client)
            {
                "passes"
            } else {
                family_step(family)
            };
            let core = finishing_ramp_feed
                || matches!(field["tier"].as_str(), Some("essential" | "panel"));
            field["step"] = json!(step);
            field["core"] = json!(core);
            if field["native"].as_str().is_some_and(|native| {
                chipwise_cam::cutting::CutRecipe::supplies_parameter(
                    native,
                    display.feed_from_pitch,
                )
            }) {
                field["fromToolRecipe"] = json!(true);
            }
            use chipwise_cam::spec::settings::{
                BOUNDARY, BREAKTHROUGH, CONTAINMENT, HEIGHTS, LEAVE_FLOORS, TOTAL_DEPTH,
            };
            if key == BOUNDARY.client || key == CONTAINMENT.client && picked_envelope {
                field["pickList"] = json!(true);
            }
            // The exit control already carries the extra depth. The scalar
            // below it is a projection of that same request.
            if exit.is_some() && key == BREAKTHROUGH.client && field["editable"] != true {
                field["tier"] = json!("hidden");
            }
            if key == HEIGHTS.client || key == LEAVE_FLOORS.client {
                field["showCutDepth"] = json!(true);
            }
            if key == TOTAL_DEPTH.client {
                // The bottom reference owns depth. A saved stock-removal
                // limit remains editable until the operator clears it.
                field["visibleWhen"] = json!({"authored": true});
            }
            if key == chipwise_cam::spec::settings::SIDE.client {
                field["inherits"] = json!("contourSide");
            }
            help::annotate(&id, key, exit.as_deref(), field);
            // Geometric values read off the part (#83): rows laid along a
            // picked edge, a slope or radius read off a picked face, and
            // depths kept linked to a picked point, written to `pickKey`.
            {
                use chipwise_cam::spec::settings::{
                    CHAMFER_WIDTH, CROSSOVER_SLOPE, CUT_OVER_HOLES, PASS_ANGLE, REACH_POINT,
                    REFERENCE_CORNER_RADIUS, REFERENCE_DIAMETER, REST_SLOPE, SLOPE_MAX, SLOPE_MIN,
                    START_POINT, STICKOUT, TRACE_DEPTH, TRACE_DEPTH_TO,
                };
                if key == PASS_ANGLE.client {
                    field["pick"] = json!("edgeAngle");
                } else if key == START_POINT.client {
                    // A closed pass can start at a point picked on an edge.
                    field["pick"] = json!("startPoint");
                } else if key == chipwise_cam::spec::settings::PREPARED_START.client {
                    field["pick"] = json!("finishPoint");
                    field["pointRole"] = json!("start");
                    field["precisePoint"] = json!(true);
                } else if key == FINISH_START.client || key == FINISH_END.client {
                    field["pick"] = json!("finishPoint");
                    field["pointRole"] = json!(if key == FINISH_START.client {
                        "start"
                    } else {
                        "end"
                    });
                } else if [&SLOPE_MIN, &SLOPE_MAX, &REST_SLOPE, &CROSSOVER_SLOPE]
                    .iter()
                    .any(|s| key == s.client)
                {
                    field["pick"] = json!("faceSlope");
                } else if key == REFERENCE_CORNER_RADIUS.client {
                    field["pick"] = json!("faceRadius");
                } else if [&REFERENCE_DIAMETER, &CUT_OVER_HOLES]
                    .iter()
                    .any(|s| key == s.client)
                {
                    field["pick"] = json!("faceDiameter");
                } else if key == CHAMFER_WIDTH.client {
                    field["pick"] = json!("chamferFace");
                } else if key == TRACE_DEPTH.client {
                    field["pick"] = json!("depthBelow");
                    field["pickKey"] = json!(TRACE_DEPTH_TO.client);
                } else if key == STICKOUT.client {
                    field["pick"] = json!("reachPoint");
                    field["pickKey"] = json!(REACH_POINT.client);
                }
            }
            // Feeds read as one table under the cutter, always shown; next
            // to the spindle, the plain feed is the cutting feed.
            if family == SettingFamily::Feeds && !finishing_ramp_feed {
                field["table"] = json!("feeds");
                field["core"] = json!(true);
                if key == "feed" && field["label"] == "Feed" {
                    field["label"] = json!("Cutting");
                }
            }
        }
    }
    kinds
}

/// A toolpath's heights are picks on the part plus an offset. Where a height
/// can be set that way, the typed absolute Z it writes is left out, and a
/// toolpath whose top and bottom can both be set drops the typed band.
fn height_band(kind: &mut Value) {
    use chipwise_cam::spec::settings::{CLEARANCE, FLOOR_Z, HEIGHT, RETRACT};
    // A rotating path uses radii. A disabled Z coordinate inherited from
    // the shared inspector is unrelated to its actual retract or cut.
    let radial = kind["id"]
        .as_str()
        .and_then(chipwise_cam::spec::spec_for_client)
        .is_some_and(|strategy| strategy.turns_during_cut);
    let settable = |slot: &str| {
        kind["schema"]["heights"]["heights"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["key"] == slot && row["supported"] == true)
    };
    let mut typed = Vec::new();
    for (slot, setting) in [
        ("clearance", &CLEARANCE),
        ("retract", &RETRACT),
        ("bottom", &FLOOR_Z),
    ] {
        if radial || settable(slot) {
            typed.push(setting.client);
        }
    }
    if settable("top") && settable("bottom") {
        typed.push(HEIGHT.client);
    }
    if let Some(fields) = kind["schema"]["fields"].as_array_mut() {
        fields.retain(|field| !typed.iter().any(|key| field["key"] == *key));
    }
}

/// Tuning the planner sets well on its own is left out of the inspector
/// rather than folded away. A job that sets one still plans with it.
fn automatic_rows(fields: &mut Vec<Value>) {
    use chipwise_cam::spec::settings::{MAX_FANNING, MAX_SEGMENT, MIN_REST_VOLUME, REST_TOLERANCE};
    let automatic = [
        &MAX_SEGMENT,
        &MAX_FANNING,
        &REST_TOLERANCE,
        &MIN_REST_VOLUME,
    ];
    fields.retain(|field| {
        !automatic
            .iter()
            .any(|setting| field["key"] == setting.client)
    });
}

/// Keep the explicit linking controls offered by each strategy. Surface
/// finishing puts the ramp angle and feed beside the ramp permission.
fn linking_rows(fields: &mut Vec<Value>) {
    use chipwise_cam::spec::settings::{
        ALLOW_FINISH_RAMPS, ENTRY, FINISH_END, FINISH_LEADS, FINISH_START, FLOOR_ENTRY, LEADS,
        LINK_ORDER, LINKING, NO_ENGAGEMENT_FEED, OUTSIDE_ONLY, PATTERN, PREPARED_START, RAMP,
        RAMP_ANGLE, REQUIRE_PREPARED_START, START_POINT, STAY_DOWN,
    };
    let linking = [SettingFamily::Leads.as_str(), SettingFamily::Links.as_str()];
    // Rows run one way or zig-zag; where a pattern holds zig-zag, that is
    // the one control for it.
    let rows = !fields.iter().any(|field| field["key"] == PATTERN.client);
    fields.retain(|field| {
        !linking.contains(&field["family"].as_str().unwrap_or_default())
            || [
                &STAY_DOWN,
                &NO_ENGAGEMENT_FEED,
                &ENTRY,
                &FLOOR_ENTRY,
                &PREPARED_START,
                &REQUIRE_PREPARED_START,
                &OUTSIDE_ONLY,
                &RAMP_ANGLE,
                &LINK_ORDER,
                &START_POINT,
                &ALLOW_FINISH_RAMPS,
                &FINISH_LEADS,
                &FINISH_START,
                &FINISH_END,
            ]
            .iter()
            .chain(LEADS)
            .any(|setting| field["key"] == setting.client)
            || rows && field["key"] == LINKING.client
    });
    for key in [&RAMP, &RAMP_ANGLE] {
        let ramp_toggle = fields
            .iter()
            .position(|field| field["key"] == ALLOW_FINISH_RAMPS.client);
        let row = fields.iter().position(|field| field["key"] == key.client);
        if let (Some(toggle), Some(row)) = (ramp_toggle, row) {
            let field = fields.remove(row);
            fields.insert(toggle + usize::from(row > toggle), field);
        }
    }
    for field in fields.iter_mut() {
        if linking.contains(&field["family"].as_str().unwrap_or_default())
            && field["tier"] != "hidden"
        {
            field["tier"] = json!("essential");
        }
    }
}

/// Keeps only the feeds a toolpath really uses. A feed the toolpath can't
/// take is dropped rather than shown off. A drill cycle feeds straight down,
/// so its feed is its plunge and it has no separate plunge or ramp.
fn feed_rows(kind: &str, fields: &mut Vec<Value>) {
    use chipwise_cam::spec::{HoleCycle, operation_report};
    let cycle = matches!(
        operation_report(kind).hole_cycle,
        HoleCycle::Drill | HoleCycle::Peck | HoleCycle::Spot | HoleCycle::Ream
    );
    fields.retain(|field| {
        field["family"] != SettingFamily::Feeds.as_str()
            || field["editable"] == true && !(cycle && field["key"] == "plunge")
    });
    if cycle {
        for field in fields.iter_mut().filter(|field| field["key"] == "feed") {
            field["label"] = json!("Plunge");
        }
    }
    // Next to a cutting feed, a typed share of a ramp or plunge row is a
    // share of the cutting feed.
    if !cycle && fields.iter().any(|field| field["key"] == "feed") {
        for field in fields
            .iter_mut()
            .filter(|field| matches!(field["key"].as_str(), Some("ramp" | "plunge")))
        {
            field["shareOf"] = json!("feed");
        }
    }
    // With its own Ramp row, the plunge feed is only the plunge, and the rows
    // read spindle, the cutting feeds, then ramp and plunge.
    if fields.iter().any(|field| field["key"] == "ramp") {
        for field in fields.iter_mut().filter(|field| field["key"] == "plunge") {
            field["label"] = json!("Plunge");
        }
        let mut entry = Vec::new();
        for key in ["ramp", "plunge"] {
            if let Some(at) = fields.iter().position(|field| field["key"] == key) {
                entry.push(fields.remove(at));
            }
        }
        let after = fields
            .iter()
            .rposition(|field| field["family"] == SettingFamily::Feeds.as_str())
            .map_or(0, |at| at + 1);
        fields.splice(after..after, entry);
    }
}

/// Adds what the "Add a toolpath" picker shows for each kind: its stage,
/// what it is for, a path picture and whether it is experimental. Kinds come
/// out in picker order.
fn with_picker(mut kinds: Value) -> Value {
    for kind in kinds.as_array_mut().into_iter().flatten() {
        let id = kind["id"].as_str().unwrap_or_default().to_owned();
        // The authored command and method the kind carries out, so the
        // picker and inspector group kinds by command.
        if let Some((command, method)) = chipwise_cam::authoring::method_for_client(&id) {
            kind["command"] = json!(command);
            kind["method"] = json!(method.id);
        }
        // Only the kinds an authored method offers get picker cards.
        if !picker::offers_kind(&id) {
            continue;
        }
        let Some(info) = picker::picker_info(&id) else {
            continue;
        };
        kind["picker"] = json!({
            "stage": info.stage.as_str(),
            "name": info.name,
            "summary": info.summary,
            "goodFor": info.good_for,
            "avoid": info.avoid,
            "glyph": info.glyph,
            "maturity": info.maturity.as_str(),
            "keywords": info.keywords,
        });
    }
    if let Some(list) = kinds.as_array_mut() {
        list.sort_by_key(|kind| picker::picker_order(kind["id"].as_str().unwrap_or_default()));
    }
    kinds
}

/// The picker's groups, in the order a job runs them.
fn toolpath_stages() -> Value {
    Stage::ALL
        .iter()
        .map(|stage| json!({"id":stage.as_str(),"label":stage.label(),"note":stage.note()}))
        .collect()
}

/// The nine authored commands and the methods that carry each out.
fn authored_commands() -> Value {
    chipwise_cam::authoring::commands()
        .iter()
        .map(|command| {
            json!({
                "id": command.id,
                "label": command.label,
                "search": command.search,
                "methods": command.methods.iter().map(|method| json!({
                    "id": method.id,
                    "label": method.label,
                    "kind": method.kind,
                    "search": method.search,
                    "available": method.available(),
                    "cycles": method.cycles().iter().map(|choice| json!({
                        "value": choice.value,
                        "label": choice.label,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// Multi-tool hole processes. Each step adds an ordinary toolpath.
fn hole_recipes() -> Value {
    chipwise_cam::authoring::recipes()
        .iter()
        .filter(|recipe| recipe.available())
        .map(|recipe| {
            json!({
                "id": recipe.id,
                "label": recipe.label,
                "featureKind": crate::geometry::feature_kind("hole").unwrap_or("hole"),
                "threads": recipe.threads(),
                "reamerPilot": recipe.reamer_pilot().map(|pilot| json!({
                    "drillStep": pilot.drill,
                    "drillTool": pilot.drill_tool,
                    "reamStep": pilot.ream,
                    "reamTool": pilot.ream_tool,
                    "maxStockMm": 2.0 * chipwise_cam::authoring::MAX_REAM_STOCK_MM,
                })),
                "steps": recipe.steps.iter().zip(recipe.kinds()).map(|((command, method), kind)| json!({
                    "command": command,
                    "method": method,
                    "kind": kind,
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

pub(crate) fn manifest() -> &'static Value {
    static MANIFEST: OnceLock<Value> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        let libraries = presentation::libraries();
        json!({
            "version": 1,
            "toolpathKinds": with_picker(with_operation_steps(libraries["operationKinds"].clone())),
            "toolpathStages": toolpath_stages(),
            "commands": authored_commands(),
            "recipes": hole_recipes(),
            "operationRoute": operation_route(),
            "entityKinds": with_steps(entity_kinds()),
            "setupRoute": setup_route(),
            "featureKinds": feature_kinds(),
            "layerTypes": layer_types(),
            "shop": shop_sections(),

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
    fn indexed_finish_containment_declares_model_pick_support() {
        use chipwise_cam::spec::settings::{BOUNDARY, CONTAINMENT};
        let picks = |id| {
            manifest()["toolpathKinds"]
                .as_array()
                .unwrap()
                .iter()
                .find(|kind| kind["id"] == id)
                .unwrap()["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|field| field["pickList"] == true)
                .filter_map(|field| field["key"].as_str())
                .collect::<Vec<_>>()
        };
        for id in ["parallel", "waterline", "scallop", "flatFinish"] {
            let fields = picks(id);
            assert!(fields.contains(&BOUNDARY.client), "{id}: {fields:?}");
            assert!(fields.contains(&CONTAINMENT.client), "{id}: {fields:?}");
        }
        assert!(!picks("adaptive").contains(&CONTAINMENT.client));
        assert!(!picks("contour").contains(&CONTAINMENT.client));
    }

    #[test]
    fn scallop_height_and_maximum_spacing_follow_the_finish_method() {
        use chipwise_cam::spec::settings::SCALLOP_HEIGHT;
        let manifest = manifest();
        let kinds = manifest["toolpathKinds"].as_array().unwrap();
        for kind in kinds {
            let fields = kind["schema"]["fields"].as_array().unwrap();
            let field = |key| fields.iter().find(|f| f["key"] == key);
            let id = kind["id"].as_str().unwrap();
            let height = field(SCALLOP_HEIGHT.client);
            let spacing: &[(&str, &str)] = match id {
                "guided" => {
                    let step = field("stepover").unwrap();
                    assert_eq!(step["label"], "Maximum stepover");
                    assert!(step["presentationWhen"].is_null());
                    &[]
                }
                "parallel" => &[("stepover", "Maximum stepover")],
                "waterline" => &[
                    ("stepover", "Max flat stepover"),
                    ("stepdown", "Maximum stepdown"),
                ],
                _ => {
                    assert!(height.is_none(), "{id}");
                    continue;
                }
            };
            let height = height.unwrap();
            assert_eq!(height["step"], "passes");
            assert_eq!(height["core"], true);
            assert_eq!(height["editable"], true);
            assert_eq!(height["unit"], "mm");
            assert_eq!(height["numberFormat"], "roundTrip");
            assert_eq!(
                height["unsetLabel"],
                if id == "guided" {
                    "Stepover only"
                } else {
                    "Fixed spacing"
                }
            );
            assert_eq!(height["native"], SCALLOP_HEIGHT.native);
            assert!(height["default"].is_null());
            assert!(height["visibleWhen"].is_null());
            assert!(
                height["help"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("ball nose")
            );
            for &(key, label) in spacing {
                let when = &field(key).unwrap()["presentationWhen"];
                assert_eq!(
                    when["when"],
                    json!({"key":SCALLOP_HEIGHT.client, "truthy":true})
                );
                assert_eq!(when["label"], label);
            }
        }
    }

    #[test]
    fn explanations_follow_the_physical_meaning_of_shared_settings() {
        use chipwise_cam::spec::settings::*;
        let field = |id: &str, key: &str| {
            let kind = manifest()["toolpathKinds"]
                .as_array()
                .unwrap()
                .iter()
                .find(|k| k["id"] == id)
                .unwrap();
            kind["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["key"] == key)
                .unwrap()
        };
        let figure = |kind, key| &field(kind, key)["help"]["figure"];
        assert_eq!(figure("flatFinish", FLOOR_OPENINGS.client), "floorOpenings");
        assert_eq!(figure("flatFinish", CUT_OVER_HOLES.client), "floorOpenings");
        assert_eq!(figure("adaptive", STEPDOWN.client), "levelDrop");
        assert_eq!(figure("flatFinish", LEAVE_WALLS.client), "wallFoot");
        assert_eq!(figure("contour", LEAVE_FLOORS.client), "floorFoot");
        assert_eq!(figure("adaptive", LEAVE_FLOORS.client), "floorSkin");
        assert_eq!(figure("wrapped_pocket", LEAVE_FLOORS.client), "floorSkin");
        assert!(
            field("wrapped_pocket", LEAVE_FLOORS.client)["help"]["text"]
                .as_str()
                .unwrap()
                .contains("rounded end")
        );
        assert!(
            field("adaptive", LEAVE_FLOORS.client)["help"]["text"]
                .as_str()
                .unwrap()
                .contains("previous")
        );
        assert_eq!(figure("bore", STEPDOWN.client), "turnDrop");
        assert_eq!(figure("wrapped_trace", STEPDOWN.client), "radialDrop");
        assert_ne!(
            figure("adaptive", STEPOVER.client),
            figure("adaptive", ENGAGEMENT.client)
        );
        assert_ne!(
            figure("flatFinish", PATTERN.client),
            figure("facing", PATTERN.client)
        );
        assert!(
            field("contour", STARTING_STOCK.client)["help"]["text"]
                .as_str()
                .unwrap()
                .contains("previous cut")
        );
        let between = |kind| &field(kind, HEIGHTS.client)["partHelp"]["retraction"];
        let limit = field("adaptive", chipwise_cam::spec::settings::STAY_DOWN.client);
        let feed = field(
            "adaptive",
            chipwise_cam::spec::settings::NO_ENGAGEMENT_FEED.client,
        );
        assert_eq!(limit["step"], "linking");
        assert_eq!(limit["editable"], true);
        assert_eq!(limit["help"]["figure"], "sameDepthReturn");
        assert_eq!(feed["step"], "linking");
        assert_eq!(feed["editable"], true);
        assert_eq!(feed["unit"], "mm/min");
        assert!(feed["default"].is_null());
        assert_eq!(feed["help"]["figure"], "sameDepthReturn");
        assert_eq!(between("adaptive")["figure"], "sameDepthOrRetract");
        assert_ne!(between("adaptive")["text"], between("flatFinish")["text"]);
        assert_eq!(
            field("drill", HEIGHTS.client)["partHelp"]["tip"]["figure"],
            "drillPoint"
        );
        for kind in ["bore", "drill", "counterbore", "peck"] {
            let length = field(kind, DEPTH.client);
            assert_eq!(length["label"], "Model bore length", "{kind}");
            assert_eq!(length["help"]["figure"], "boreLength");
        }
        assert_eq!(field("drill", BREAKTHROUGH.client)["tier"], "hidden");
        for key in ["tip", "breakThrough"] {
            assert_eq!(
                field("bore", HEIGHTS.client)["partHelp"][key]["figure"],
                "boreExit"
            );
            assert!(field("counterbore", HEIGHTS.client)["partHelp"][key].is_null());
        }
        for key in [HEIGHTS.client, LEAVE_FLOORS.client] {
            assert_eq!(field("adaptive", key)["showCutDepth"], true);
        }
        assert!(field("adaptive", STEPDOWN.client)["showCutDepth"].is_null());
        assert_eq!(
            field("adaptive", BOUNDARY.client)["partHelp"]["cutter"]["figure"],
            "cutterLimit"
        );
    }

    #[test]
    fn tab_help_uses_the_offered_shapes_and_stays_off_other_widths() {
        use chipwise_cam::spec::settings::{
            FLOOR_ENTRY, TAB_HEIGHT, TAB_PLANE, TAB_SHAPE, TAB_WIDTH,
        };
        let fields: Vec<_> = manifest()["toolpathKinds"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|kind| kind["schema"]["fields"].as_array().unwrap())
            .collect();
        let field = |key: &str| *fields.iter().find(|f| f["key"] == key).unwrap();
        let shapes = field(TAB_SHAPE.client);
        let help = &shapes["help"];
        assert_eq!(help["figure"], "tabSections");
        assert_eq!(field(TAB_WIDTH.client)["help"], *help);
        for choice in shapes["choices"].as_array().unwrap() {
            assert_eq!(
                help["labels"][choice["value"].as_str().unwrap()],
                choice["label"]
            );
        }
        assert!(fields.iter().all(|f| f["help"]["figure"] != "tabSections"
            || f["key"] == TAB_SHAPE.client
            || f["key"] == TAB_WIDTH.client));
        let height = field(TAB_HEIGHT.client);
        assert_eq!(height["help"]["figure"], "bridgeHeight");
        let centered = &height["presentationWhen"];
        assert_eq!(
            centered["when"],
            json!({"key":TAB_PLANE.client,"equals":"center"})
        );
        assert_eq!(centered["label"], "Total thickness");
        assert_eq!(centered["help"]["figure"], "centeredBridgeThickness");
        assert!(
            centered["help"]["text"]
                .as_str()
                .unwrap()
                .contains("1 mm to each side")
        );
        assert_eq!(field(FLOOR_ENTRY.client)["help"]["figure"], "rampDirection");
    }

    #[test]
    fn operation_fields_follow_the_available_controls() {
        let kinds = manifest()["toolpathKinds"].as_array().unwrap();
        let fields = |kind: &str| {
            kinds
                .iter()
                .find(|entry| entry["id"] == kind)
                .unwrap_or_else(|| panic!("missing toolpath {kind}"))["schema"]["fields"]
                .as_array()
                .unwrap()
        };
        for (kind, withdrawn) in [
            ("chamfer", &["angle", "cutDirection"][..]),
            ("trace", &["cutDirection", "leadOverlap"]),
            ("waterline", &["cutDirection"]),
            ("bore", &["stepover"]),
            ("counterbore", &["stepover", "dwell"]),
            ("spot", &["peck"]),
            ("slot", &["stepover"]),
            ("facing", &["linking"]),
            ("flatFinish", &["linking"]),
            (
                chipwise_cam::spec::adaptive::KIND,
                &["strategy", "cutDirection"],
            ),
        ] {
            for field in fields(kind) {
                let key = field["key"].as_str().unwrap();
                assert!(!withdrawn.contains(&key), "{kind} still exposes {key}");
            }
        }

        let field = |kind: &str, key: &str| {
            fields(kind)
                .iter()
                .find(|field| field["key"] == key)
                .unwrap_or_else(|| panic!("{kind} must expose {key}"))
        };
        assert_eq!(
            field("waterline", "stepover")["label"],
            "Flat-area stepover"
        );
        assert_eq!(field("contour", "side")["inherits"], "contourSide");
        // A contour has no slot guide mode. Its extensions depend only on
        // the open chain, with existing overrides still available to clear.
        for key in ["stockExit", "tangentialExtension", "tangentialEndDifferent"] {
            assert_eq!(
                field("contour", key)["visibleWhen"],
                json!({"authoredOr":{"key":"openChain","truthy":true}}),
                "{key}"
            );
        }
        for kind in ["contour", "trace", "wrapped_trace"] {
            let mode = field(kind, "multipleDepths");
            assert_eq!(mode["default"], false, "{kind}");
            assert_eq!(mode["editable"], true, "{kind}");
            assert_eq!(mode["step"], "passes", "{kind}");
            assert_eq!(
                field(kind, "stepdown")["visibleWhen"],
                json!({"key":"multipleDepths","truthy":true}),
                "{kind}"
            );
        }
        assert_eq!(field("flatFinish", "stepdown")["tier"], "hidden");
        for kind in ["facing", "flatFinish"] {
            assert_eq!(field(kind, "pattern")["default"], "zigzag");
        }
        assert_eq!(
            field("flatFinish", "passAngle")["visibleWhen"],
            json!({"key":"pattern","in":["parallel","zigzag"]})
        );
        assert_eq!(
            field("contour", "startingStock")["visibleWhen"],
            json!({"authoredOr":{"key":"contourMode","equals":"wall"}})
        );
        assert_eq!(
            field("contour", "breakthrough")["visibleWhen"],
            json!({"authoredOr":{"all":[
                {"key":"contourMode","equals":"profile"},
                {"not":{"all":[{"key":"holdingTabs","truthy":true},{"key":"tabPlane","equals":"center"}]}}
            ]}})
        );
        for key in ["holdingTabs", "rampAngle"] {
            assert_eq!(
                field("contour", key)["visibleWhen"],
                json!({"authoredOr":{"key":"contourMode","equals":"profile"}}),
                "{key}"
            );
        }
        let roughing = json!({"key":"roughingPasses","truthy":true});
        let supported = json!({"key":"contourRoughing","truthy":true});
        assert_eq!(field("contour", "roughingPasses")["visibleWhen"], supported);
        let profile = json!({"key":"contourMode","equals":"profile"});
        for key in ["roughingStepover", "roughingFeed"] {
            assert_eq!(
                field("contour", key)["visibleWhen"],
                json!({"all":[roughing, supported, profile]}),
                "{key}"
            );
            assert_eq!(field("contour", key)["step"], "passes");
        }
        assert_eq!(
            field("contour", "roughingStepdown")["visibleWhen"],
            json!({"all":[roughing, supported, profile, {"key":"multipleDepths","truthy":true}]})
        );
        for (kind, toggle, children) in [
            (
                "facing",
                "finishSkimEnabled",
                ["finishSkim", "finishSkimFeed"],
            ),
            (
                "contour",
                "finishPassesEnabled",
                ["finishPasses", "finishStepover"],
            ),
        ] {
            assert_eq!(field(kind, toggle)["default"], false);
            for child in children {
                assert_eq!(field(kind, child)["step"], field(kind, toggle)["step"]);
                assert_eq!(
                    field(kind, child)["visibleWhen"],
                    json!({"key":toggle,"truthy":true})
                );
            }
        }
        assert_eq!(
            field("flatFinish", "pattern")["choices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|choice| choice["value"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["parallel", "zigzag", "offset", "offset-outside-in"]
        );
    }

    /// Every toolpath field has a step from the route, and every kind shows
    /// at least one core field in its first step that has fields.
    #[test]
    fn every_toolpath_field_has_a_step_from_the_route() {
        let manifest = manifest();
        let route: Vec<&str> = manifest["operationRoute"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["id"].as_str().unwrap())
            .collect();
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            for field in kind["schema"]["fields"].as_array().unwrap() {
                let step = field["step"].as_str().unwrap_or_default();
                assert!(route.contains(&step), "{} {}", kind["id"], field["key"]);
                assert!(
                    field["core"].is_boolean(),
                    "{} {}",
                    kind["id"],
                    field["key"]
                );
            }
        }
    }

    #[test]
    fn rotary_finish_offers_explicit_extent_and_direction() {
        let manifest = manifest();
        let finish = manifest["toolpathKinds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|kind| kind["id"] == chipwise_cam::spec::targets::ROTARY_FINISH)
            .unwrap();
        let fields = finish["schema"]["fields"].as_array().unwrap();
        for key in ["rotaryExtent", "sectorStart", "sectorEnd", "sectorSense"] {
            let field = fields.iter().find(|field| field["key"] == key).unwrap();
            assert_ne!(field["tier"], "hidden", "{field}");
        }
    }

    /// Every listed kind names the command and method it carries out, and
    /// every available method's kind is in the list.
    #[test]
    fn toolpath_kinds_name_their_command_and_method() {
        let manifest = manifest();
        let kinds = manifest["toolpathKinds"].as_array().unwrap();
        for kind in kinds {
            assert!(kind["command"].is_string(), "{}", kind["id"]);
            assert!(kind["method"].is_string(), "{}", kind["id"]);
        }
        let commands = manifest["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 9);
        for command in commands {
            for method in command["methods"].as_array().unwrap() {
                if method["available"] != true {
                    continue;
                }
                let kind = kinds.iter().find(|kind| kind["id"] == method["kind"]);
                let kind = kind.unwrap_or_else(|| panic!("{}", method["kind"]));
                assert_eq!(kind["command"], command["id"]);
                assert_eq!(kind["method"], method["id"]);
            }
        }
    }

    #[test]
    fn picker_and_recipes_only_offer_available_authored_methods() {
        let manifest = manifest();
        let commands = manifest["commands"].as_array().unwrap();
        let methods = commands
            .iter()
            .flat_map(|command| command["methods"].as_array().unwrap());
        let kinds = manifest["toolpathKinds"].as_array().unwrap();
        for id in ["restRough", "steepShallow", "scallop", "rotary_rough"] {
            let kind = kinds.iter().find(|kind| kind["id"] == id).unwrap();
            assert!(kind["schema"].is_object(), "{id}");
            assert_eq!(kind["available"], false, "{id}");
            assert!(kind.get("picker").is_none(), "{id}");
            let method = methods.clone().find(|method| method["kind"] == id).unwrap();
            assert_eq!(method["available"], false, "{id}");
        }
        for recipe in manifest["recipes"].as_array().unwrap() {
            for step in recipe["steps"].as_array().unwrap() {
                // One picker method may have more than one dispatch kind.
                // Check the actual kind and the method that owns it.
                let kind = kinds.iter().find(|k| k["id"] == step["kind"]).unwrap();
                assert!(kind["schema"].is_object());
                assert_ne!(kind["available"], false);
                assert_eq!(kind["command"], step["command"]);
                assert_eq!(kind["method"], step["method"]);
                let command = commands
                    .iter()
                    .find(|c| c["id"] == step["command"])
                    .unwrap();
                assert!(
                    command["methods"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|m| { m["id"] == step["method"] && m["available"] == true }),
                    "{step}"
                );
            }
        }
        let drill = kinds.iter().find(|kind| kind["id"] == "drill").unwrap();
        let fixed_drill = kinds.iter().find(|kind| kind["id"] == "drilling").unwrap();
        assert!(drill["picker"].is_object());
        assert!(fixed_drill["schema"].is_object());
        assert!(fixed_drill.get("picker").is_none());
    }

    /// A toolpath that sets its top and bottom heights has no typed band of
    /// absolute Z levels as well.
    #[test]
    fn the_height_band_comes_from_the_top_and_bottom_heights() {
        let manifest = manifest();
        let mut banded = 0;
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let settable = |slot: &str| {
                kind["schema"]["heights"]["heights"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|row| row["key"] == slot && row["supported"] == true)
            };
            if !(settable("top") && settable("bottom")) {
                continue;
            }
            banded += 1;
            let fields = kind["schema"]["fields"].as_array().unwrap();
            assert!(
                !fields.iter().any(|field| field["key"] == "height"),
                "{}",
                kind["id"]
            );
        }
        assert!(banded >= 5, "the 3D finishing kinds set top and bottom");
    }

    #[test]
    fn turning_cuts_show_radial_heights_without_planar_z_fields() {
        let mut seen = 0;
        for kind in manifest()["toolpathKinds"].as_array().unwrap() {
            let Some(strategy) = kind["id"]
                .as_str()
                .and_then(chipwise_cam::spec::spec_for_client)
                .filter(|spec| spec.turns_during_cut)
            else {
                continue;
            };
            seen += 1;
            assert!(strategy.heights.clearance);
            let fields = kind["schema"]["fields"].as_array().unwrap();
            assert!(fields.iter().any(|f| f["key"] == "heights"));
            assert!(
                !fields
                    .iter()
                    .any(|f| matches!(f["key"].as_str(), Some("clearance" | "retract" | "floorZ"))),
                "{}",
                kind["id"]
            );
        }
        assert!(seen >= 4);
    }

    /// Feeds are one table in the Tool step, always shown, and every
    /// toolpath has its spindle and cutting feed there.
    #[test]
    fn feeds_are_a_table_in_the_tool_step() {
        let manifest = manifest();
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let rows: Vec<&Value> = kind["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|field| field["table"] == "feeds")
                .collect();
            for row in &rows {
                assert_eq!(row["step"], "tool", "{} {}", kind["id"], row["key"]);
                assert_eq!(row["core"], true, "{} {}", kind["id"], row["key"]);
            }
            let labels: Vec<&str> = rows
                .iter()
                .filter_map(|row| row["label"].as_str())
                .collect();
            assert_eq!(labels.first(), Some(&"Spindle"), "{}", kind["id"]);
            for row in &rows {
                assert_eq!(row["editable"], true, "{} {}", kind["id"], row["key"]);
            }
        }
    }

    /// A drill cycle shows its spindle and its plunge; a tap only its
    /// spindle, since its feed follows the pitch; milling shows cutting and
    /// plunge.
    #[test]
    fn each_toolpath_shows_only_the_feeds_it_uses() {
        use chipwise_cam::spec::{HoleCycle, operation_report};
        let manifest = manifest();
        let mut seen = [false; 4];
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let id = kind["id"].as_str().unwrap();
            let labels: Vec<&str> = kind["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|field| field["table"] == "feeds")
                .filter_map(|field| field["label"].as_str())
                .collect();
            match operation_report(id).hole_cycle {
                HoleCycle::Drill | HoleCycle::Peck | HoleCycle::Spot | HoleCycle::Ream => {
                    assert_eq!(labels, ["Spindle", "Plunge"], "{id}");
                    seen[0] = true;
                }
                HoleCycle::Tap => {
                    assert_eq!(labels, ["Spindle"], "{id}");
                    seen[1] = true;
                }
                HoleCycle::None
                    if kind["schema"]["fields"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|field| field["key"] == "allowFinishRamps") =>
                {
                    assert_eq!(labels, ["Spindle", "Cutting", "Plunge"], "{id}");
                }
                HoleCycle::None if labels.contains(&"Ramp") => {
                    assert_eq!(labels.first(), Some(&"Spindle"), "{id}");
                    assert!(labels.ends_with(&["Ramp", "Plunge"]), "{id}: {labels:?}");
                    seen[2] = true;
                }
                HoleCycle::None if labels.contains(&"Cutting") => {
                    assert!(labels.contains(&"Plunge / ramp"), "{id}: {labels:?}");
                    seen[3] = true;
                }
                _ => {}
            }
        }
        assert_eq!(seen, [true; 4]);
    }

    #[test]
    fn tool_recipe_fields_follow_the_operation_schema() {
        use chipwise_cam::spec::OpKind;
        let data = manifest();
        let kinds = data["toolpathKinds"].as_array().unwrap();
        let marked = |native: OpKind| {
            kinds
                .iter()
                .find(|kind| kind["nativeKind"] == native)
                .unwrap_or_else(|| panic!("Missing schema for {}", native.as_str()))["schema"]
                ["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|field| field["tier"] != "hidden" && field["fromToolRecipe"] == true)
                .filter_map(|field| field["key"].as_str())
                .collect::<Vec<_>>()
        };
        let wrapped = marked(OpKind::WrappedPocket);
        for key in ["rpm", "feed", "stepdown", "stepover"] {
            assert!(wrapped.contains(&key), "{wrapped:?}");
        }
        let contour = marked(OpKind::OutsideProfile);
        assert!(contour.contains(&"roughingStepdown"), "{contour:?}");
        assert!(contour.contains(&"roughingStepover"), "{contour:?}");
        assert_eq!(marked(OpKind::Tap), ["rpm"]);
    }

    /// Only explicit, supported linking controls belong on the tab.
    #[test]
    fn linking_shows_supported_controls() {
        use chipwise_cam::spec::settings::{
            ALLOW_FINISH_RAMPS, ENTRY, FINISH_END, FINISH_LEADS, FINISH_START, FLOOR_ENTRY, LEADS,
            LINK_ORDER, NO_ENGAGEMENT_FEED, OUTSIDE_ONLY, PREPARED_START, RAMP, RAMP_ANGLE,
            REQUIRE_PREPARED_START, START_POINT, STAY_DOWN,
        };
        let manifest = manifest();
        let mut seen = 0;
        let mut leads = 0;
        let mut no_engagement_feeds = 0;
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let mut previous = None;
            for field in kind["schema"]["fields"].as_array().unwrap() {
                if field["step"] != "linking" || field["tier"] == "hidden" {
                    continue;
                }
                let key = field["key"].as_str().unwrap();
                let lead = LEADS.iter().any(|setting| setting.client == key);
                assert!(
                    lead || [
                        STAY_DOWN.client,
                        NO_ENGAGEMENT_FEED.client,
                        ENTRY.client,
                        FLOOR_ENTRY.client,
                        PREPARED_START.client,
                        REQUIRE_PREPARED_START.client,
                        OUTSIDE_ONLY.client,
                        RAMP_ANGLE.client,
                        LINK_ORDER.client,
                        START_POINT.client,
                        ALLOW_FINISH_RAMPS.client,
                        FINISH_LEADS.client,
                        FINISH_START.client,
                        FINISH_END.client,
                        RAMP.client,
                    ]
                    .contains(&key),
                    "{} {}",
                    kind["id"],
                    field["key"]
                );
                if key == NO_ENGAGEMENT_FEED.client {
                    assert_eq!(kind["id"], chipwise_cam::spec::adaptive::KIND);
                    assert_eq!(previous, Some(STAY_DOWN.client));
                    no_engagement_feeds += 1;
                }
                previous = Some(key);
                leads += usize::from(lead);
                assert_eq!(field["core"], true, "{} {}", kind["id"], field["key"]);
                seen += 1;
            }
        }
        assert!(seen > 0);
        assert!(leads > 0);
        assert_eq!(no_engagement_feeds, 1);
    }

    #[test]
    fn surface_finishing_links_expose_preferences_and_conditional_ramps() {
        use chipwise_cam::spec::OpKind;
        let manifest = manifest();
        let mut seen = 0;
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let surface = [
                OpKind::GuidedFinish,
                OpKind::ParallelFinish,
                OpKind::WaterlineFinish,
                OpKind::ScallopFinish,
                OpKind::SteepShallowFinish,
            ]
            .iter()
            .any(|op| kind["nativeKind"] == op.as_str());
            let fields = kind["schema"]["fields"].as_array().unwrap();
            let field = |key| fields.iter().find(|field| field["key"] == key);
            let label = &kind["id"];
            assert_eq!(field("allowFinishRamps").is_some(), surface, "{label}");
            if !surface {
                continue;
            }
            seen += 1;
            assert_eq!(
                field("allowFinishRamps").unwrap()["default"],
                false,
                "{label}"
            );
            assert_eq!(field("finishLeads").unwrap()["default"], "auto", "{label}");
            let custom = json!({"key":"finishLeads", "equals":"custom"});
            assert_eq!(
                field("leadInRadius").unwrap()["visibleWhen"],
                custom,
                "{label}"
            );
            assert_eq!(
                field("leadOutRadius").unwrap()["visibleWhen"],
                json!({"all":[custom, {"key":"leadOutDifferent", "truthy":true}]}),
                "{label}"
            );
            for (key, role) in [("finishStart", "start"), ("finishEnd", "end")] {
                if kind["nativeKind"] == OpKind::GuidedFinish.as_str() {
                    assert!(field(key).is_none(), "the first guide fixes the start");
                    continue;
                }
                let point = field(key).unwrap();
                assert_eq!(point["pointRole"], role, "{label}");
                assert_eq!(point["pick"], "finishPoint", "{label}");
                assert_eq!(point["step"], "linking", "{label}");
            }
            for key in ["rampAngle", "ramp"] {
                let ramp = field(key).unwrap();
                assert_eq!(ramp["step"], "linking", "{label}");
                assert_eq!(
                    ramp["visibleWhen"],
                    json!({"key":"allowFinishRamps", "truthy":true}),
                    "{label}"
                );
            }
            assert_eq!(field("rampAngle").unwrap()["default"], 3.0, "{label}");
        }
        assert!(seen >= 4);
    }

    #[test]
    fn toolpath_picker_leaves_retraction_automatic() {
        for kind in manifest()["toolpathKinds"].as_array().unwrap() {
            let retraction = &kind["picker"]["initialParams"]["heights"]["retraction"];
            assert!(retraction.is_null(), "{kind}");
        }
    }

    /// Adaptive Roughing offers hole reservation under Geometry and
    /// outside entry under Linking, both editable checkboxes that start off.
    /// No other toolpath offers either.
    #[test]
    fn roughing_offers_reserve_holes_and_outside_entry_only() {
        use chipwise_cam::spec::settings::{OUTSIDE_ONLY, RESERVE_HOLES};
        let manifest = manifest();
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            for (setting, step) in [(&RESERVE_HOLES, "geometry"), (&OUTSIDE_ONLY, "linking")] {
                let field = kind["schema"]["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|field| field["key"] == setting.client);
                if kind["nativeKind"] != chipwise_cam::spec::targets::ROUGHING {
                    assert!(
                        field.is_none_or(|field| field["tier"] == "hidden"),
                        "{} {}",
                        kind["id"],
                        setting.client
                    );
                    continue;
                }
                let field = field.unwrap_or_else(|| panic!("adaptive {}", setting.client));
                assert_eq!(field["native"], setting.native, "{field}");
                assert_eq!(field["type"], "bool", "{field}");
                assert_eq!(field["default"], false, "{field}");
                assert_eq!(field["editable"], true, "{field}");
                assert_eq!(field["step"], step, "{field}");
                assert_ne!(field["tier"], "hidden", "{field}");
                assert!(field.get("visibleWhen").is_none(), "{field}");
            }
        }
    }

    #[test]
    fn surface_finishes_offer_machine_over_openings_under_geometry() {
        use chipwise_cam::spec::{OpKind, settings::MACHINE_OVER_OPENINGS as setting};
        let manifest = manifest();
        let mut found = Vec::new();
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            let field = kind["schema"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|field| field["key"] == setting.client);
            let native: OpKind = serde_json::from_value(kind["nativeKind"].clone()).unwrap();
            if !matches!(
                native,
                OpKind::ParallelFinish
                    | OpKind::WaterlineFinish
                    | OpKind::ScallopFinish
                    | OpKind::SteepShallowFinish
            ) {
                assert!(field.is_none(), "{native}");
                continue;
            }
            found.push(native);
            let field = field.unwrap_or_else(|| panic!("{native} lacks {}", setting.client));
            assert_eq!(field["native"], setting.native);
            assert_eq!(field["type"], "bool");
            assert_eq!(field["default"], true);
            assert_eq!(field["editable"], true);
            assert_eq!(field["step"], "geometry");
            assert_ne!(field["tier"], "hidden");
            assert_eq!(field["help"]["figure"], "machineOverOpenings");
        }
        assert!(found.contains(&OpKind::ParallelFinish));
        assert!(found.contains(&OpKind::WaterlineFinish));
    }

    /// Every toolpath the picker lists says what it is for, and its stage is
    /// one the manifest lists.
    #[test]
    fn picker_info_matches_the_available_authored_methods() {
        let manifest = manifest();
        let stages: Vec<&str> = manifest["toolpathStages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stage| stage["id"].as_str().unwrap())
            .collect();
        let offered: std::collections::BTreeSet<_> = manifest["commands"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|command| command["methods"].as_array().unwrap())
            .filter(|method| method["available"] == true)
            .map(|method| method["kind"].as_str().unwrap())
            .collect();
        assert_eq!(offered.len(), 25);
        assert!(offered.contains("guided"));
        assert!(offered.contains("groove"));
        assert!(offered.contains(chipwise_cam::spec::adaptive::KIND));
        assert!(offered.contains("contour"));
        assert!(!offered.contains("wallFinish"));
        for kind in manifest["toolpathKinds"].as_array().unwrap() {
            if !offered.contains(kind["id"].as_str().unwrap()) {
                assert!(kind.get("picker").is_none(), "{}", kind["id"]);
                continue;
            }
            let picker = &kind["picker"];
            assert!(picker.is_object(), "{} has no picker info", kind["id"]);
            assert!(stages.contains(&picker["stage"].as_str().unwrap()));
            assert!(!picker["summary"].as_str().unwrap().is_empty());
        }
    }

    #[test]
    fn every_listed_asset_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/workbench");
        for asset in ASSETS {
            assert!(
                root.join(asset).is_file(),
                "missing workbench asset {asset}"
            );
        }
        assert!(bytes("app.js").is_some_and(|js| !js.is_empty()));
        assert!(bytes("app.css").is_some_and(|css| !css.is_empty()));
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

    #[test]
    fn the_shop_store_keeps_every_field_the_tools_form_edits() {
        let tools = shop_sections()
            .as_array()
            .unwrap()
            .iter()
            .find(|s| {
                s["store"]["route"]
                    .as_str()
                    .is_some_and(|r| r.contains("/tools/"))
            })
            .cloned()
            .unwrap();
        for group in tools["groups"].as_array().unwrap() {
            for field in group["fields"].as_array().unwrap() {
                let key = group
                    .get("section")
                    .unwrap_or(&field["key"])
                    .as_str()
                    .unwrap();
                assert!(shop::TOOL_FIELDS.contains(&key), "{key}");
            }
        }
    }

    #[test]
    fn shop_sections_name_their_source_and_how_they_change_the_job() {
        let libraries = presentation::libraries();
        for section in shop_sections().as_array().unwrap() {
            let id = section["id"].as_str().unwrap();
            let list = &section["list"];
            if let Some(name) = list["library"].as_str() {
                assert!(
                    libraries[name].is_array(),
                    "{id} lists unknown library {name}"
                );
            } else {
                assert_eq!(list["job"], "toolLibrary", "{id}");
            }
            assert!(
                section["use"].is_null() || section["use"]["route"] == "settings",
                "{id} use"
            );
            for group in section["groups"].as_array().unwrap() {
                for field in group["fields"].as_array().unwrap() {
                    assert!(
                        field["key"].is_string() && field["label"].is_string(),
                        "{id}"
                    );
                }
            }
        }
    }
}
