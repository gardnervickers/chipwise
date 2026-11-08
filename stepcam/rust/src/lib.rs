//! step2cam: a STEP part's recognised features -> camlib toolpaths and G-code, with no Python and
//! no server, so that it can run in a browser.
//!
//! specify-core's analysis and mesh -> [`plan::plan`] -> [`job::jobs`] -> [`post::post`].
pub mod job;
pub mod plan;
pub mod post;
pub mod strategy;

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// What an operation was cut with, as the page shows and edits it: the tool and the numbers
/// that can be changed, under the names `overrides` takes, whatever camlib calls them.
fn settings(op: &Value, library: &Value) -> Value {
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
    strategy::decorate_settings(op,library,&mut out);
    out
}

/// A refusal preserves every requested operation and never retries a different plan.
/// Programs are returned only when the complete requested plan posts successfully.
pub fn process(analysis: &Value, mesh: &Value, library: &Value) -> Result<Value, String> {
    if analysis.get("binding") != mesh.get("binding") {
        return Err("mesh and analysis belong to different sources or selected parts".into());
    }
    let mut options = plan::Options::default();
    let o = library.get("plan").cloned().unwrap_or(json!({}));
    let declared = o.as_object().ok_or("planning options must be an object")?;
    for (key, value) in declared {
        match key.as_str() {
            "margin" | "top_stock" | "bottom_stock" | "skin" => {
                let n = value.as_f64().filter(|n| n.is_finite() && *n >= 0.)
                    .ok_or_else(|| format!("{key} must be a finite nonnegative millimetre value"))?;
                match key.as_str() { "margin" => options.margin=n, "top_stock" => options.top_stock=n,
                    "bottom_stock" => options.bottom_stock=n, _ => options.skin=n }
            }
            "second_side" => options.second_side=value.as_bool().ok_or("second_side must be boolean")?,
            "rough_from" => {
                let side=value.as_str().filter(|side|["top","bottom","front","back","left","right"].contains(side))
                    .ok_or("rough_from must name a supported setup side")?;
                options.rough_from=side.to_string();
            }
            _ => return Err(format!("unknown planning option {key}")),
        }
    }
    let mut plan = plan::plan(analysis, Some(mesh), &options)?;
    let mut outcomes: Vec<Value> = plan["setups"].as_array().into_iter().flatten().flat_map(|setup| {
        setup["operations"].as_array().into_iter().flatten().enumerate().map(move |(n, op)| {
            json!({"id":format!("{}-{}-{}",setup["id"].as_str().unwrap_or(""),n+1,op["kind"].as_str().unwrap_or("")),
                "setup":setup["id"],"kind":op["kind"],"status":"blocked","reason":"complete requested program has not been generated"})
        })
    }).collect();
    // Editor-facing request projection, including rejected authored values.
    // Only programs[].settings represents successfully emitted cutting data.
    let mut operation_settings:Vec<Value>=outcomes.iter().map(strategy::editor_row).collect();
    let (mut programs, mut log, mut failure, mut failed_operation, mut uncertain) = (vec![], vec![], None, None, 0u64);
    match job::jobs(&plan, library) {
            Err(error) => failure=Some(error),
            Ok((jobs, notes)) => {
                log.extend(notes);
                for job in &jobs { log.extend(job.notes.iter().cloned()); }
                for operation in jobs.iter().flat_map(|job|job.manifest["operations"].as_array().into_iter().flatten()) {
                    if let Some(row)=operation_settings.iter_mut().find(|row|row["id"]==operation["id"]) {*row=settings(operation,library);}
                }
                let built: std::collections::BTreeSet<&str> = jobs.iter().flat_map(|job|
                    job.manifest["operations"].as_array().into_iter().flatten().filter_map(|op|op["id"].as_str())).collect();
                let missing: Vec<String> = outcomes.iter().filter_map(|op|op["id"].as_str()).filter(|id|!built.contains(id)).map(String::from).collect();
                if !missing.is_empty() {
                    for outcome in &mut outcomes {
                        if missing.iter().any(|id|outcome["id"]==*id) {
                            let id=outcome["id"].as_str().unwrap();
                            let reason=log.iter().filter(|note|note.starts_with(&format!("{id}:"))).cloned().collect::<Vec<_>>().join("; ");
                            outcome["status"]=json!("refused");
                            outcome["reason"]=json!(if reason.is_empty(){"no supported operation could be prepared".to_string()}else{reason});
                        }
                    }
                    failure=Some(format!("requested operations could not be prepared: {}",missing.join(", ")));
                } else {
                    for job in jobs {
                        match post::post(&job.manifest.to_string(), job.machine.clone()) {
                            Ok(program) => {
                                uncertain+=program.uncertain;
                                let actual:Vec<Value>=job.manifest["operations"].as_array().into_iter().flatten().map(|operation|settings(operation,library)).collect();
                                programs.push(json!({"setup":job.setup,"nc":program.nc,"operations":program.operations,"motions":program.motions,"settings":actual,"uncertain":program.uncertain,"machine":library.get("setup_profiles").and_then(|profiles|profiles.get(&job.setup)).unwrap_or(library).get("machine")}));
                            }
                            Err(error) => { failed_operation=error.operation; failure=Some(format!("setup {}: {}",job.setup,error.message)); break; }
                        }
                    }
                }
            }
    }
    if failure.is_none() {
        let posted:Vec<&str>=programs.iter().flat_map(|program|program["operations"].as_array().into_iter().flatten().filter_map(|op|op["id"].as_str())).collect();
        let unique:std::collections::BTreeSet<&str>=posted.iter().copied().collect();
        if posted.len()!=outcomes.len() || unique.len()!=posted.len() || outcomes.iter().any(|op|!unique.contains(op["id"].as_str().unwrap_or(""))) {
            failure=Some("posted operation identities do not match every requested operation exactly once".into());
        }
    }
    if let Some(error)=&failure {
        programs.clear();
        let failed=failed_operation.clone().or_else(||outcomes.iter().filter_map(|op|op["id"].as_str()).find(|id|error.starts_with(&format!("{id}:"))).map(String::from));
        if let Some(id)=failed.as_deref() {
            if let Some(op)=outcomes.iter_mut().find(|op|op["id"]==id) {op["status"]=json!("refused");op["reason"]=json!(error);}
        }
        for op in &mut outcomes {if op["status"]=="blocked" {op["reason"]=json!(format!("requested program blocked: {error}"));}}
    } else {
        for op in &mut outcomes {op["status"]=json!(if uncertain>0{"uncertain"}else{"generated"});op["reason"]=if uncertain>0{json!("stock-contact checks did not clear every motion")}else{Value::Null};}
    }
    if programs.is_empty() && failure.is_none() {failure=Some("no requested program was generated".into());}
    let status=if failure.is_some(){"refused"}else if uncertain>0{"uncertain"}else{"complete"};
    let mut blocked:Vec<String>=failure.iter().cloned().collect();
    if uncertain>0 {blocked.push(format!("stock-contact checks did not clear {uncertain} motions"));}
    for row in &mut operation_settings {
        if let Some(wanted)=library["overrides"].get(row["id"].as_str().unwrap_or("")).and_then(Value::as_object) {
            for (key,value) in wanted {row[key]=value.clone();}
        }
    }
    // Recognition geometry is already in the worker; do not repeat large meshes in the plan.
    for setup in plan["setups"].as_array_mut().into_iter().flatten() {
        for op in setup["operations"].as_array_mut().into_iter().flatten() {
            if let Some(o)=op.as_object_mut() {o.remove("positions");o.remove("indices");}
        }
    }
    Ok(json!({"plan":plan,"programs":programs,"log":log,"post_error":failure,"status":status,"operationOutcomes":outcomes,"operationSettings":operation_settings,"strategyCapabilities":strategy::capabilities(),
        "export":{"eligible":blocked.is_empty(),"blockedReasons":blocked,"limitations":[
            "Cutting data is user-supplied or illustrative static library data; automatic Chipwise cutting-data integration is not active.",
            "Travel checks constrain nominal source tool-tip motion span only; absolute machine reach, work offsets, M6 trajectories and measured tool-table entries are unverified.",
            "Checks cover nominal stock contact and emitted motion readback; fixture collisions and independent finished-target agreement are not checked.",
            "Each setup starts from its declared bounding-box stock; no continuous intersetup stock transfer is verified.",
            "Browser simulation is a visual estimate; controller execution and physical machining are not checked."
        ]}}))
}

/// For the browser: JSON strings in, a JSON string out.
#[wasm_bindgen(js_name = process)]
pub fn process_json(analysis: &str, mesh: &str, library: &str) -> Result<String, JsError> {
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|e| JsError::new(&e.to_string()));
    let (analysis, mesh, library) = (parse(analysis)?, parse(mesh)?, parse(library)?);
    let out = process(&analysis, &mesh, &library).map_err(|e| JsError::new(&e))?;
    Ok(out.to_string())
}
