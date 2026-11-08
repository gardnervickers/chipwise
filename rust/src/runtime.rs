//! Immutable browser planning boundary. A task owns one stock/pose chain; setup
//! snapshots may be computed concurrently, but do not model material transferred
//! through re-fixturing. Generated results never edit the requested project plan.
use crate::{job, plan, post};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const API_VERSION: u32 = 1;

pub fn fingerprint(value: &Value) -> String {
    fn encode(value:&Value,hash:&mut Sha256) {
        match value {
            Value::Null=>hash.update(b"n"),
            Value::Bool(value)=>hash.update(if *value {b"t"}else{b"f"}),
            Value::Number(number)=> {
                // Browser JSON round-trips 1.0 as 1 and -0 as 0. Bind the
                // numeric value consumed by geometry, not serde's storage tag.
                let value=number.as_f64().expect("JSON number is finite");
                let bits=if value==0. {0u64}else{value.to_bits()};
                hash.update(b"d");hash.update(bits.to_be_bytes());
            }
            Value::String(value)=> {hash.update(b"s");hash.update((value.len() as u64).to_be_bytes());hash.update(value.as_bytes());}
            Value::Array(values)=> {hash.update(b"a");hash.update((values.len() as u64).to_be_bytes());for value in values {encode(value,hash);}}
            Value::Object(values)=> {
                hash.update(b"o");hash.update((values.len() as u64).to_be_bytes());
                let mut keys:Vec<_>=values.keys().collect();keys.sort();
                for key in keys {encode(&Value::String(key.clone()),hash);encode(&values[key],hash);}
            }
        }
    }
    let mut hash=Sha256::new();encode(value,&mut hash);format!("{:x}",hash.finalize())
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value.get(key).and_then(Value::as_array).ok_or_else(|| format!("missing array {key}"))
}

fn identity(value: &Value) -> Result<&str, String> {
    value.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| "missing nonempty id".into())
}

/// Stable detector identities are based on setup, strategy and feature refs,
/// never the operation's index. Caller-supplied durable project IDs win.
pub fn identify_operations(plan: &mut Value) -> Result<(), String> {
    let mut setup_ids = BTreeSet::new();
    let mut op_ids = BTreeSet::new();
    for setup in plan.get_mut("setups").and_then(Value::as_array_mut).ok_or("plan has no setups")? {
        let setup_id = identity(setup)?.to_string();
        if !setup_ids.insert(setup_id.clone()) { return Err(format!("duplicate setup id {setup_id}")); }
        for op in setup.get_mut("operations").and_then(Value::as_array_mut).ok_or("setup has no operations")? {
            if op.get("id").and_then(Value::as_str).is_none_or(str::is_empty) {
                let mut features=op["features"].as_array().cloned().unwrap_or_default();
                features.sort_by_key(Value::to_string);
                let key = json!({"setup":setup_id,"kind":op["kind"],"features":features,"sourceKey":op["sourceKey"]});
                let hash = fingerprint(&key);
                op["id"] = json!(format!("op-{setup_id}-{}-{}", op["kind"].as_str().unwrap_or("unknown"), &hash[..16]));
            }
            let op_id = identity(op)?.to_string();
            if !op_ids.insert(op_id.clone()) {
                return Err(format!("ambiguous detected operation identity {op_id}; supply durable project IDs"));
            }
        }
    }
    Ok(())
}

fn outcome(setup: &str, op: &Value, status: &str, reason: Option<String>) -> Value {
    json!({"id":op["id"],"setup":setup,"kind":op["kind"],"featureIds":op.get("featureIds").or_else(||op.get("features")).cloned().unwrap_or(json!([])),
           "regionIds":op.get("regionIds").cloned().unwrap_or(json!([])),"status":status,"reason":reason,"uncertain":0})
}

fn export_policy(status: &str, uncertain: u64, multiple_setups: bool) -> Value {
    let mut reasons = vec![];
    if !["complete","uncertain"].contains(&status) { reasons.push("generation is incomplete"); }
    if uncertain != 0 { reasons.push("geometry, stock or material checks remain uncertain"); }
    json!({"eligible":reasons.is_empty(),"dialect":"linuxcnc","units":"mm","blockedReasons":reasons,
      "requiredPreparation":if multiple_setups { vec!["Review each setup's declared incoming stock and re-fixturing; no continuous intersetup stock verification is performed."] } else { vec![] },
      "limitations":["Checks cover nominal geometry and the emitted restricted LinuxCNC modal subset, not controller or physical execution.",
                      "The general Python whole-program intent checker is unavailable in the browser; controller macros and machine kinematics are not verified.",
                      "Fixture boxes are exact declared nominal solids; physical measurement errors, clamping force and controller tool-change trajectories are not modeled.",
                      "Keep-outs may leave material uncut. Remaining material is unverified unless an explicit independent target report is configured.",
                      "Roughing coverage is material removal with allowances and a retaining web, not a claim that the feature is finished."]})
}

/// Plan once and create computationally independent setup snapshots. `context`
/// may contain an immutable resolved project `plan` and a project `stamp`.
pub fn create_job(analysis: &Value, mesh: &Value, library: &Value, context: &Value) -> Result<Value, String> {
    if mesh.get("binding")!=analysis.get("binding") {return Err("the mesh and analysis refer to different sources or selected parts".into());}
    let mut plan = match context.get("plan") {
        Some(value) => value.clone(),
        None => plan::plan(analysis, Some(mesh), &Default::default())?,
    };
    if plan["format"] != plan::PLAN_FORMAT || plan["units"] != "mm" { return Err("expected a millimetre specify-cam-plan".into()); }
    let source_hash=plan["source"].get("contentHash").or_else(||plan["source"].get("source_sha256")).and_then(Value::as_str);
    if source_hash.zip(analysis["binding"]["source_sha256"].as_str()).is_some_and(|(a,b)|a.strip_prefix("sha256:").unwrap_or(a)!=b) {return Err("requested plan geometry is bound to a different source file".into());}
    if let Some(part)=plan["source"].get("selectedPart").filter(|part|!part.is_null()) {
        let part=part.as_str().map(String::from).unwrap_or_else(||part.to_string());
        if analysis["binding"]["part"].to_string()!=part {return Err("requested plan geometry is bound to a different selected part".into());}
    }
    identify_operations(&mut plan)?;
    if context.get("plan").is_none() {
        let covered = plan["covered_by_roughing"].clone();
        for setup in plan["setups"].as_array_mut().into_iter().flatten() {
            for op in setup["operations"].as_array_mut().into_iter().flatten().filter(|op|op["kind"] == "roughing") {
                op["coveredFeatureIds"] = covered.clone();
            }
        }
    }
    let input_fingerprint = fingerprint(&json!({"analysis":analysis,"mesh":mesh,"library":library,"plan":plan}));
    let mut stamp = context.get("stamp").cloned().unwrap_or_else(|| json!({}));
    if !stamp.is_object() { return Err("context.stamp must be an object".into()); }
    stamp["inputFingerprint"] = json!(input_fingerprint);
    stamp["engineVersion"] = json!(env!("CARGO_PKG_VERSION"));
    stamp["engineBuildId"]=crate::cache::engine_identity()["buildId"].clone();
    stamp["apiVersion"] = json!(API_VERSION);
    let machine: post::Machine = serde_json::from_value(library["machine"].clone()).map_err(|e| format!("tool library machine: {e}"))?;
    machine.validate()?;
    let mut tasks = vec![];
    let mut outcomes = vec![];
    let mut log = vec![];
    for (setup_index, setup) in array(&plan,"setups")?.iter().enumerate() {
        let setup_id = identity(setup)?;
        let mut one = plan.clone();
        one["setups"] = json!([setup]);
        one["setups"][0]["operations"] = json!(array(setup,"operations")?.iter().filter(|op|op["enabled"] != false).collect::<Vec<_>>());
        let built = job::jobs(&one, library);
        let (mut jobs, notes, failure) = match built {
            Ok((jobs, notes)) => (jobs, notes, None),
            Err(error) => (vec![], vec![], Some(error)),
        };
        log.extend(notes.iter().cloned());
        let generated: BTreeSet<String> = jobs.iter().flat_map(|j|j.manifest["operations"].as_array().into_iter().flatten())
            .filter_map(|op|op["id"].as_str().map(String::from)).collect();
        let all_notes: Vec<String> = notes.into_iter().chain(jobs.iter().flat_map(|j|j.notes.iter().cloned())).collect();
        let mut requested = vec![];
        let mut unavailable_predecessor: Option<String> = None;
        for op in array(setup,"operations")? {
            let id = identity(op)?;
            // The imported planner does not declare which operations can restart
            // without earlier preparation. Preserve its ordered stock chain until
            // such independence is explicit, rather than guessing from strategy.
            let status = if op["enabled"] == false { "disabled" } else if unavailable_predecessor.is_some() { "blocked" } else if generated.contains(id) { "queued" } else { "refused" };
            let reason = if status == "refused" {
                Some(failure.clone().unwrap_or_else(||all_notes.iter().filter(|n| n.starts_with(&format!("{id}:"))).cloned().collect::<Vec<_>>().join("; ")))
            } else if status == "blocked" {
                Some(format!("predecessor {} was refused during preparation; independent restart is not declared",unavailable_predecessor.as_deref().unwrap_or("")))
            } else { None };
            if status == "refused" { unavailable_predecessor = Some(id.to_string()); }
            let result = outcome(setup_id, op, status, reason);
            if status == "queued" { requested.push(result.clone()); }
            outcomes.push(result);
        }
        let queued: BTreeSet<&str> = requested.iter().filter_map(|o|o["id"].as_str()).collect();
        for job in &mut jobs { job.manifest["operations"].as_array_mut().ok_or("manifest has no operations")?.retain(|op|op["id"].as_str().is_some_and(|id|queued.contains(id))); }
        for job in jobs.into_iter().filter(|job|job.manifest["operations"].as_array().is_some_and(|ops|!ops.is_empty())) {
            let task_id = format!("setup-{setup_id}-{}", &fingerprint(&job.manifest)[..16]);
            let stock_id = fingerprint(&json!({"setup":setup_id,"stock":job.manifest["stock"],"initialPose":job.manifest["initial_position_mm"]}));
            let mut task = json!({"version":API_VERSION,"id":task_id,"setup":setup_id,"stamp":stamp,"manifest":job.manifest,
                "sourceBinding":analysis["binding"],"planningFingerprint":fingerprint(&json!({"setup":setup,"library":library})),"preparationComplete":unavailable_predecessor.is_none(),
                "machine":library["machine"],"requestedOperations":requested,"log":job.notes,"cuttingData":job.cutting_data,"fixtures":setup.get("fixtures").cloned().unwrap_or(json!([])),"dependsOn":[],"independentStock":true,"stockId":stock_id,
                "stockProvenance":{"kind":"isolated_setup_bounding_box","source":"requested-plan","continuousIntersetupVerification":false,
                    "physicalSetupIndex":setup_index,"zero":setup["zero"],"rotation":setup["rotation"],"originModel":setup["origin_model"],
                    "requiredPreparation":if setup_index == 0 { json!([]) } else { json!(["Prepare and re-fixture the part to match this setup's declared stock snapshot; previous setup output is not transferred or verified."]) }}});
            task["taskFingerprint"] = json!(fingerprint(&task));
            tasks.push(task);
        }
    }
    let mut job = json!({"version":API_VERSION,"stamp":stamp,"plan":plan,"tasks":tasks,"operationOutcomes":outcomes,"log":log});
    job["jobFingerprint"] = json!(fingerprint(&job));
    Ok(job)
}

pub(crate) fn validate_task(task: &Value) -> Result<(), String> {
    if task["version"] != API_VERSION { return Err("unsupported task version".into()); }
    let mut original = task.clone();
    original.as_object_mut().ok_or("task is not an object")?.remove("taskFingerprint");
    if task["taskFingerprint"].as_str() != Some(&fingerprint(&original)) { return Err("task fingerprint does not match its immutable inputs".into()); }
    if option_env!("CHIPWISE_ENGINE_BUILD_ID").is_some_and(|build_id|task["stamp"]["engineBuildId"].as_str()!=Some(build_id)) {return Err("task belongs to a different compiled engine build".into());}
    Ok(())
}

/// Generate one ordered stock chain. If an operation refuses, regenerate only
/// the successful prefix from the original stock, never from a failed sweep.
/// Later operations remain blocked; no requested operation is removed.
pub fn run_task(task: &Value) -> Result<Value, String> {
    run_task_observed(task,None)
}

pub fn run_task_observed(task:&Value,observer:Option<&mut dyn post::PostObserver>)->Result<Value,String> {
    validate_task(task)?;
    let machine: post::Machine = serde_json::from_value(task["machine"].clone()).map_err(|e|e.to_string())?;
    let mut manifest = task["manifest"].clone();
    let requested = array(task,"requestedOperations")?;
    let mut outcomes = requested.clone();
    let mut error = None;
    let mut obstruction = None;
    let mut refused_index = None;
    let mut program = match post::post_observed_with_cutting(&manifest.to_string(), machine.clone(),&task["cuttingData"],observer) {
        Ok(program) => Some(program),
        Err(failure) => {
            refused_index = failure.operation.as_deref().and_then(|id| requested.iter().position(|o|o["id"] == id));
            obstruction=failure.obstruction;
            error = Some(failure.message);
            None
        }
    };
    if let Some(index) = refused_index.filter(|i|*i > 0) {
        manifest["operations"].as_array_mut().ok_or("manifest has no operations")?.truncate(index);
        let prefix_cutting=task["cuttingData"].as_array().into_iter().flatten().filter(|row|manifest["operations"].as_array().into_iter().flatten().any(|op|op["id"]==row["operationId"])).cloned().collect::<Vec<_>>();
        program = post::post_observed_with_cutting(&manifest.to_string(), machine,&json!(prefix_cutting),None).ok();
    }
    let ranges: BTreeMap<String, &post::OperationRange> = program.as_ref().into_iter().flat_map(|p|&p.operations).map(|r|(r.id.clone(),r)).collect();
    for (index, result) in outcomes.iter_mut().enumerate() {
        if let Some(range) = result["id"].as_str().and_then(|id|ranges.get(id)) {
            result["status"] = json!(if range.uncertain+range.uncertain_material == 0 { "generated" } else { "uncertain" });
            result["uncertain"] = json!(range.uncertain+range.uncertain_material);
            result["uncertainMotions"]=json!(range.uncertain);result["uncertainMaterialReports"]=json!(range.uncertain_material);
            result["motionRange"] = json!({"start":range.start,"end":range.end});
            let constrained=task["manifest"]["operations"].as_array().into_iter().flatten().find(|op|op["id"]==result["id"])
                .is_some_and(|op|op["limits"]["avoid"].as_array().is_some_and(|avoid|!avoid.is_empty()));
            result["coverageScope"]=json!(if constrained{"fixture_constrained_remaining_material_unverified"}else{"requested-operation"});
        } else {
            let refused = refused_index.is_none() || refused_index == Some(index);
            result["status"] = json!(if refused { "refused" } else { "blocked" });
            result["reason"] = json!(if refused { error.clone().unwrap_or_else(||"generation failed".into()) } else { "predecessor operation was refused; no later stock state is available".into() });
            if refused {result["obstruction"]=json!(obstruction);}
        }
    }
    let uncertain = program.as_ref().map_or(0,|p|p.uncertain+p.uncertain_material);
    let status = if error.is_some() { if program.is_some() { "partial" } else { "refused" } } else if uncertain > 0 { "uncertain" } else { "complete" };
    let program = program.map(|p|json!({"setup":task["setup"],"nc":p.nc,"motions":p.motions,"operations":p.operations,"uncertain":p.uncertain,"uncertainMaterialReports":p.uncertain_material,"checks":p.checks,"verification":p.verification,"motionFeedAdjustments":p.motion_feed_adjustments,"stamp":task["stamp"],"taskFingerprint":task["taskFingerprint"]}));
    let mut result = json!({"version":API_VERSION,"id":task["id"],"setup":task["setup"],"stamp":task["stamp"],"taskFingerprint":task["taskFingerprint"],
              "status":status,"program":program,"operationOutcomes":outcomes,"cuttingData":task["cuttingData"],"log":task["log"],"error":error,"obstruction":obstruction,"export":export_policy(status,uncertain,false)});
    result["resultFingerprint"] = json!(fingerprint(&result));
    Ok(result)
}

/// Reject stale, missing, duplicate, or foreign task results before combining
/// programs. Result order does not change the authoritative setup order.
pub fn finish_job(job: &Value, results: &[Value]) -> Result<Value, String> {
    let mut original = job.clone();
    original.as_object_mut().ok_or("job is not an object")?.remove("jobFingerprint");
    if job["jobFingerprint"].as_str() != Some(&fingerprint(&original)) { return Err("job fingerprint does not match its immutable inputs".into()); }
    let tasks = array(job,"tasks")?;
    if tasks.len() != results.len() { return Err("every planned task needs exactly one result".into()); }
    let mut by_id = BTreeMap::new();
    for result in results {
        let mut original = result.clone();
        original.as_object_mut().ok_or("result is not an object")?.remove("resultFingerprint");
        if result["resultFingerprint"].as_str() != Some(&fingerprint(&original)) { return Err("result fingerprint does not match its generated content".into()); }
        let id = identity(result)?;
        if by_id.insert(id,result).is_some() { return Err(format!("duplicate task result {id}")); }
    }
    let mut outcomes = array(job,"operationOutcomes")?.clone();
    let mut programs = vec![];
    let mut log = job["log"].as_array().cloned().unwrap_or_default();
    let mut errors = vec![];
    let mut cutting_data=vec![];
    for task in tasks {
        validate_task(task)?;
        let id = identity(task)?;
        let result = by_id.get(id).ok_or_else(||format!("missing task result {id}"))?;
        if result["stamp"] != job["stamp"] || task["stamp"] != job["stamp"] || result["taskFingerprint"] != task["taskFingerprint"] || result["setup"] != task["setup"] {
            return Err(format!("stale or foreign task result {id}"));
        }
        let expected: BTreeSet<&str> = array(task,"requestedOperations")?.iter().map(identity).collect::<Result<_,_>>()?;
        let actual: BTreeSet<&str> = array(result,"operationOutcomes")?.iter().map(identity).collect::<Result<_,_>>()?;
        if actual != expected || array(result,"operationOutcomes")?.len() != expected.len() { return Err(format!("operation result set mismatch in {id}")); }
        for update in array(result,"operationOutcomes")? {
            let original = outcomes.iter_mut().find(|o|o["id"] == update["id"]).ok_or("unknown operation result")?;
            *original = update.clone();
        }
        if !result["program"].is_null() { programs.push(result["program"].clone()); }
        log.extend(result["log"].as_array().into_iter().flatten().cloned());
        cutting_data.extend(result["cuttingData"].as_array().into_iter().flatten().cloned());
        if let Some(error) = result["error"].as_str() { errors.push(format!("setup {}: {error}",task["setup"])); }
    }
    let has_refused = outcomes.iter().any(|o|matches!(o["status"].as_str(),Some("refused"|"blocked"|"queued")));
    let uncertain: u64 = programs.iter().map(|p|p["uncertain"].as_u64().unwrap_or(0)+p["uncertainMaterialReports"].as_u64().unwrap_or(0)).sum();
    let status = if has_refused { if programs.is_empty() { "refused" } else { "partial" } } else if uncertain > 0 { "uncertain" } else { "complete" };
    let coverage = coverage(&job["plan"],&outcomes);
    let mut out = json!({"version":API_VERSION,"stamp":job["stamp"],"plan":job["plan"],"programs":programs,"operationOutcomes":outcomes,"coverage":coverage,
        "status":status,"cuttingData":cutting_data,"log":log,"post_error":if errors.is_empty(){Value::Null}else{json!(errors.join("; "))},"export":export_policy(status,uncertain,tasks.len()>1)});
    if programs.is_empty() { out["export"]["eligible"] = json!(false); out["export"]["blockedReasons"].as_array_mut().unwrap().push(json!("no generated program")); }
    out["resultFingerprint"] = json!(fingerprint(&out));
    Ok(out)
}

/// Read-only diagnostic of a proposed move against the exact task fixture scene
/// and full selected tool assembly. It neither mutates stock nor emits a program.
pub fn verify_motion(task:&Value,motion:&Value)->Result<Value,String> {
    validate_task(task)?;
    let manifest:camlib::stream::StreamManifest=serde_json::from_value(task["manifest"].clone()).map_err(|e|e.to_string())?;
    let motion_typed:camlib::motion::Motion=serde_json::from_value(motion.clone()).map_err(|e|e.to_string())?;
    let check=manifest.verification.as_ref().and_then(|config|config.scene.as_ref()).ok_or("task has no declared fixture verification scene")?;
    let tool=manifest.tools.iter().find(|tool|tool.id==motion_typed.tool).ok_or("proposed motion tool is not in the immutable task")?.prepare()?;
    let report=check.scene.prepare(check.options)?.verify_motion(&tool,&motion_typed,&std::sync::atomic::AtomicBool::new(false))?;
    let status=match report.status {camlib::verification::Status::Clear=>"clear",camlib::verification::Status::Violation=>"refused",camlib::verification::Status::Uncertain=>"uncertain"};
    let mut result=json!({"version":API_VERSION,"stamp":task["stamp"],"taskFingerprint":task["taskFingerprint"],"motionFingerprint":fingerprint(motion),"status":status,"report":report,
        "export":{"eligible":false,"reason":"diagnostic motion only; stock removal and NC are not generated"}});
    result["resultFingerprint"]=json!(fingerprint(&result));Ok(result)
}

fn coverage(plan: &Value, outcomes: &[Value]) -> Vec<Value> {
    let mut coverage = vec![];
    for outcome in outcomes {
        for feature in outcome["featureIds"].as_array().into_iter().flatten() {
            coverage.push(json!({"featureId":feature,"operationId":outcome["id"],"setup":outcome["setup"],"status":outcome["status"],"scope":outcome.get("coverageScope").cloned().unwrap_or(json!("requested-operation"))}));
        }
    }
    let mut roughing_features = BTreeSet::new();
    for op in plan["setups"].as_array().into_iter().flatten().flat_map(|s|s["operations"].as_array().into_iter().flatten()) {
        let outcome = outcomes.iter().find(|outcome|outcome["id"]==op["id"]);
        for feature in op["coveredFeatureIds"].as_array().into_iter().flatten() {
            roughing_features.insert(feature.to_string());
            let status = match outcome.and_then(|r|r["status"].as_str()) { Some("generated") if outcome.is_some_and(|r|r["coverageScope"]=="fixture_constrained_remaining_material_unverified")=>"roughing_only_fixture_constrained",Some("generated") => "roughing_only",Some("uncertain") => "uncertain",_=>"uncovered" };
            coverage.push(json!({"featureId":feature,"operationId":op["id"],"setup":outcome.map(|r|&r["setup"]),"status":status,"scope":"roughing-with-allowances-and-web"}));
        }
    }
    for feature in plan["covered_by_roughing"].as_array().into_iter().flatten().filter(|feature|!roughing_features.contains(&feature.to_string())) {
        coverage.push(json!({"featureId":feature,"status":"uncovered","reason":"no explicit generated roughing operation coverage binding","scope":"roughing-binding"}));
    }
    for skipped in plan["skipped"].as_array().into_iter().flatten() {
        let current = outcomes.iter().filter(|outcome|outcome["featureIds"].as_array().is_some_and(|features|features.contains(&skipped["feature"]))).collect::<Vec<_>>();
        coverage.push(json!({"featureId":skipped["feature"],"status":if current.is_empty(){"uncovered"}else{"recognition_omission"},"currentOperations":current.iter().map(|o|json!({"id":o["id"],"status":o["status"]})).collect::<Vec<_>>(),"reason":skipped["reason"],"scope":"planning"}));
    }
    coverage
}
