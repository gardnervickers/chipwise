//! step2cam: a STEP part's recognised features -> camlib toolpaths and G-code, with no Python and
//! no server, so that it can run in a browser.
//!
//! specify-core's analysis and mesh -> [`plan::plan`] -> [`job::jobs`] -> [`post::post`].
pub mod job;
pub mod plan;
pub mod post;

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn post_all(plan: &Value, library: &Value, machine: &post::Machine, programs: &mut Vec<Value>, log: &mut Vec<String>) -> Result<(), post::Failure> {
    let (jobs, notes) = job::jobs(plan, library)?;
    log.extend(notes);
    for job in jobs {
        log.extend(job.notes.iter().map(|n| format!("note: {n}")));
        let program = post::post(&job.manifest.to_string(), machine.clone()).map_err(|f| post::Failure {
            message: format!("setup {}: {}", job.setup, f.message),
            ..f
        })?;
        if program.uncertain > 0 {
            log.push(format!("note: setup {}: camlib's stock-contact check could not clear {} motions", job.setup, program.uncertain));
        }
        let settings: Vec<Value> = job.manifest["operations"].as_array().into_iter().flatten().map(settings).collect();
        programs.push(json!({"setup": job.setup, "nc": program.nc, "operations": program.operations, "motions": program.motions, "settings": settings}));
    }
    Ok(())
}

/// What an operation was cut with, as the page shows and edits it: the tool and the numbers
/// that can be changed, under the names `overrides` takes, whatever camlib calls them.
fn settings(op: &Value) -> Value {
    let mut out = json!({"id": op["id"], "kind": op["kind"], "tool": op["tool"]});
    let pick = |names: &[&str]| names.iter().find_map(|n| op.pointer(n).filter(|v| v.is_number()).cloned());
    for (key, names) in [
        ("stepdown_mm", &["/stepdown_mm"][..]),
        ("stepover_mm", &["/stepover_mm", "/radial_stepover_mm", "/clearing/stepover_mm"]),
        ("radial_allowance_mm", &["/radial_allowance_mm"]),
        ("bottom_allowance_mm", &["/bottom_allowance_mm"]),
        ("peck_mm", &["/peck_mm"]),
        ("radial_passes", &["/radial_passes"]),
        ("spring_passes", &["/spring_passes"]),
        ("spindle_rpm", &["/spindle_rpm"]),
        ("feed_mm_min", &["/feed_mm_min"]),
        ("plunge_mm_min", &["/plunge_mm_min", "/entry_feed_mm_min"]),
    ] {
        if let Some(v) = pick(names) {
            out[key] = v;
        } else if key == "peck_mm" && op.get("peck_mm").is_some() {
            out[key] = json!(0);
        }
    }
    out
}

/// Takes an operation named as job::jobs names them (`top-2-roughing`) out of the plan.
fn remove_operation(plan: &mut Value, id: &str) -> Option<Value> {
    let mut parts = id.splitn(3, '-');
    let (setup_id, number) = (parts.next()?, parts.next()?.parse::<usize>().ok()?);
    let setup = plan["setups"].as_array_mut()?.iter_mut().find(|s| s["id"] == setup_id)?;
    let ops = setup["operations"].as_array_mut()?;
    (number >= 1 && number <= ops.len()).then(|| ops.remove(number - 1))
}

/// Everything the page draws, from specify-core's analysis and mesh and a tool library. An
/// operation camlib refuses is left out with a warning, so the rest of the part can still be
/// seen; a part that plans but cannot post at all still comes back, with `post_error`.
pub fn process(analysis: &Value, mesh: &Value, library: &Value) -> Result<Value, String> {
    // Planning options can ride in the tool library: {"plan": {"bottom_stock": 1, "second_side": true}}.
    let mut options = plan::Options::default();
    let o = library.get("plan").cloned().unwrap_or(Value::Null);
    let f = |k: &str| o.get(k).and_then(Value::as_f64);
    if let Some(v) = f("margin") { options.margin = v; }
    if let Some(v) = f("top_stock") { options.top_stock = v; }
    if let Some(v) = f("bottom_stock") { options.bottom_stock = v; }
    if let Some(v) = f("skin") { options.skin = v; }
    if let Some(v) = o.get("second_side").and_then(Value::as_bool) { options.second_side = v; }
    if let Some(v) = o.get("rough_from").and_then(Value::as_str) { options.rough_from = v.to_string(); }
    let mut plan = plan::plan(analysis, Some(mesh), &options)?;
    let machine: post::Machine = serde_json::from_value(library.get("machine").cloned().unwrap_or(Value::Null)).map_err(|e| format!("tool library machine: {e}"))?;
    let (mut programs, mut log, mut post_error) = (vec![], vec![], None);
    loop {
        programs.clear();
        log.clear();
        let Err(failure) = post_all(&plan, library, &machine, &mut programs, &mut log) else {
            break;
        };
        let removed = failure.operation.as_deref().and_then(|id| remove_operation(&mut plan, id));
        let (Some(operation), Some(removed)) = (failure.operation, removed) else {
            post_error = Some(failure.message);
            break;
        };
        // Nothing is covered by roughing that does not run.
        if operation.ends_with("-roughing") {
            let covered = plan["covered_by_roughing"].as_array_mut().map(std::mem::take).unwrap_or_default();
            if let Some(skipped) = plan["skipped"].as_array_mut() {
                skipped.extend(covered.into_iter().map(|id| json!({"feature": id, "reason": "no operation of its own, and roughing was refused"})));
            }
        }
        let brief: String = failure.message.chars().take(160).collect();
        // Its features say why they were not cut.
        if let Some(skipped) = plan["skipped"].as_array_mut() {
            for feature in removed["features"].as_array().into_iter().flatten() {
                skipped.push(json!({"feature": feature, "reason": format!("left out: {brief}")}));
            }
        }
        if let Some(warnings) = plan["warnings"].as_array_mut() {
            warnings.push(json!(format!("{operation} left out: {brief}")));
        }
    }
    // The page has the mesh already; the plan's copy of it is not needed.
    for setup in plan["setups"].as_array_mut().into_iter().flatten() {
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            if let Some(o) = op.as_object_mut() {
                o.remove("positions");
                o.remove("indices");
            }
        }
    }
    Ok(json!({"plan": plan, "programs": programs, "log": log, "post_error": post_error}))
}

/// For the browser: JSON strings in, a JSON string out.
#[wasm_bindgen(js_name = process)]
pub fn process_json(analysis: &str, mesh: &str, library: &str) -> Result<String, JsError> {
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|e| JsError::new(&e.to_string()));
    let (analysis, mesh, library) = (parse(analysis)?, parse(mesh)?, parse(library)?);
    let out = process(&analysis, &mesh, &library).map_err(|e| JsError::new(&e))?;
    Ok(out.to_string())
}
