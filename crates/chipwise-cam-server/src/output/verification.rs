//! Locate and group lowered replay findings while retaining their IDs.
//!
//! Planning leftovers explain intentional residual stock alongside replay findings.

pub(crate) use chipwise_cam::verification::stock_review;
use chipwise_cam::verification::{fixture_leftover_message, leftover_count};
use chipwise_cam::{Bounds, NO_TOOLPATHS, Part, Planned};
use chipwise_finding::{Class, Finding, Severity, code};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

use crate::{
    draft::Draft,
    geometry::{self, Vec3},
    presentation::{DiagnosticLabels, rounded},
    simulation::{SimulationError, Simulations},
};

use chipwise::release;

const ADAPTIVE_STOCK_LEFT: &str = "adaptiveStockLeft";

/// A problem row as the library's release rule reads it.
pub(crate) fn release_problem(problem: &Value) -> release::Problem<'_> {
    let mut read = release::Problem::default();
    read.severity = serde_json::from_value(problem["severity"].clone()).ok();
    read.kind = problem["kind"].as_str();
    read.code = problem["code"].as_str();
    read.accepted = problem["accepted"] == true;
    read.review_blocks = problem["blocksPost"] == true;
    read.region_fingerprint = problem["regionFingerprint"].as_str();
    read
}

pub(crate) fn blocks_post(problem: &Value) -> bool {
    release::blocks_post(&release_problem(problem))
}

pub(crate) fn can_accept(problem: &Value) -> bool {
    release::can_accept(&release_problem(problem))
}

pub(crate) fn region_review_key(problem: &Value) -> Option<String> {
    release::region_review_key(&release_problem(problem))
}

pub(crate) fn simulation_evidence(
    part: &Part,
    planned: &Planned,
    simulations: &Simulations,
    rev: u64,
    progress: impl Fn(u8) + Sync,
) -> Option<Value> {
    let programs: Vec<_> = planned
        .programs
        .iter()
        .filter(|setup| !setup.toolpaths.is_empty())
        .collect();
    let mut setups = Vec::new();
    // Each setup's key covers what its findings consumed, including the
    // stock it received from the setup before.
    let mut incoming: Option<String> = None;
    for (index, setup) in programs.iter().enumerate() {
        if !simulations.is_current() {
            return None;
        }
        let result = simulations.get(rev, &setup.setup, part, planned);
        if !simulations.is_current() {
            return None;
        }
        let mut problems: Vec<_> = planned
            .operation_outcomes
            .iter()
            .filter(|outcome| outcome["setup"] == setup.setup)
            .flat_map(|outcome| {
                outcome.fixture_leftovers().map(|fixture| {
                    json!({
                        "kind":"left", "severity":"note", "source":"fixtureTrim",
                        "message":fixture_leftover_message(fixture),
                        "op":outcome["id"], "fixture":fixture, "contact_body":"stock", "what":"",
                    })
                }).chain(outcome.wall_leftovers().map(|leftover| {
                    json!({
                        "kind":"left", "severity":"note", "source":"wallFinish",
                        "message":leftover["text"], "wallLeftover":leftover["name"],
                        "xyz":leftover["xyz"], "depth":leftover["remainingMm"], "radiusMm":leftover["radiusMm"],
                        "op":outcome["id"], "contact_body":"stock", "what":"",
                    })
                })).chain(outcome.adaptive_gaps().iter().map(|gap| {
                    json!({
                        "kind":"left", "severity":"note", "source":ADAPTIVE_STOCK_LEFT,
                        "message":gap.note(), "gapReason":gap.reason, "areaMm2":gap.area_mm2,
                        "levelDepthMm":gap.level_depth_mm, "xyzPart":gap.location(),
                        "regionRingsPart":gap.rings,
                        "op":outcome["id"], "contact_body":"stock", "what":"",
                    })
                }))
            })
            .collect();
        let evidence = match result {
            Ok(simulation) => {
                problems.extend(simulation.issues.iter().cloned());
                let key = evidence_key(
                    part,
                    planned,
                    &setup.setup,
                    &simulation,
                    simulation
                        .transferred
                        .then_some(incoming.as_deref())
                        .flatten(),
                );
                incoming = Some(key.clone());
                json!({
                    "setup":setup.setup, "problems":problems, "program":simulation.program,
                    "evidenceKey":key,
                    "leftover":{"tolerance_mm":simulation.tolerance},
                    "finalStock":simulation.flip_stock,
                })
            }
            Err(error) => {
                incoming = None;
                let unavailable = |reason: String| {
                    crate::simulation::issue(&Finding {
                        setup: Some(setup.setup.clone()),
                        t: Some(0.),
                        detail: Some(reason),
                        ..Finding::new(code::UNAVAILABLE, Class::Inconclusive, Severity::Error)
                    })
                };
                match &error {
                    SimulationError::MissingPredecessorStock { predecessor } => {
                        problems.push(json!({
                            "kind":"missing_predecessor_stock", "severity":"error", "t":0.,
                            "code":"missing_predecessor_stock", "predecessor":predecessor,
                            "message":error.to_string(),
                        }));
                    }
                    SimulationError::Unavailable(message) => {
                        problems.push(unavailable(message.clone()));
                    }
                    // Each toolpath says why it cannot run; one more row
                    // says the setup has no simulation.
                    SimulationError::NothingToReplay { issues } => {
                        problems.extend(issues.iter().cloned());
                        problems.push(unavailable(error.to_string()));
                    }
                }
                json!({"setup":setup.setup, "problems":problems})
            }
        };
        setups.push(evidence);
        progress((95 * (index + 1) / programs.len()) as u8);
    }
    simulations
        .is_current()
        .then_some(json!({"setups": setups}))
}

/// Identity of one setup's replay evidence: the part, the resolved setup
/// (frame, stock, fixtures), machine, post, tolerance, the replayed program
/// and the key of the setup whose stock it received. Evidence whose key
/// differs was not produced from these inputs.
fn evidence_key(
    part: &Part,
    planned: &Planned,
    setup: &str,
    simulation: &crate::simulation::SetupSimulation,
    incoming: Option<&str>,
) -> String {
    let resolved = geometry::display_setup(planned, Some(setup))
        .cloned()
        .unwrap_or(Value::Null);
    let inputs = json!({
        "build": env!("CARGO_PKG_VERSION"), "part": part.sha256, "setup": resolved,
        "stock": planned.job.stock, "machine": planned.job.machine,
        "post": planned.job.postprocessor, "toleranceMm": simulation.tolerance,
        "program": simulation.program, "incoming": incoming,
    });
    format!("{:x}", Sha256::digest(inputs.to_string()))
}

#[cfg(test)]
#[test]
fn automatic_flip_requires_its_predecessor_stock() {
    use chipwise_cam::{Planner, analyse_step};

    let bracket = include_bytes!("../../../../cam/samples/bracket.step");
    let part = analyse_step(bracket).unwrap();
    let draft = Draft::new("bracket.step", "");
    let mut planned = Planner::default()
        .plan_preview(&part, draft.prepare(&part).unwrap())
        .unwrap();
    let primary = planned.programs[0].setup.clone();
    let flip = planned.programs[1].setup.clone();
    assert!(!planned.programs[1].toolpaths.is_empty());
    planned.programs[0].toolpaths.clear();

    let simulations = Simulations::default();
    let evidence = simulation_evidence(&part, &planned, &simulations, 1, |_| {}).unwrap();
    let report = format_verification(&part, &planned, &draft, 1, "", &evidence);
    let problems = report["problems"].as_array().unwrap();
    let problem = problems
        .iter()
        .find(|problem| problem["code"] == "missing_predecessor_stock")
        .expect("mandatory transfer has a typed finding");
    assert_eq!(problem["setup"], flip);
    assert_eq!(problem["predecessor"], primary);
    assert!(blocks_post(problem));
}

#[cfg(test)]
#[test]
fn a_refused_flip_cleanup_cut_is_not_offered_for_deferral() {
    use chipwise_cam::{Planner, analyse_step};

    let bracket = include_bytes!("../../../../cam/samples/bracket.step");
    let part = analyse_step(bracket).unwrap();
    let draft = Draft::new("bracket.step", "");
    let planned = Planner::default()
        .plan_preview(&part, draft.prepare(&part).unwrap())
        .unwrap();
    let flip = planned.programs[1].setup.clone();
    let ops_in = |setup: &str| -> Vec<(String, bool)> {
        values(&planned.plan["setups"])
            .iter()
            .filter(|plan_setup| plan_setup["id"] == setup)
            .flat_map(|plan_setup| values(&plan_setup["operations"]))
            .map(|op| {
                (
                    op["id"].as_str().unwrap().to_owned(),
                    op["required_flip_cut"] == true,
                )
            })
            .collect()
    };
    let cleanup = ops_in(&flip)
        .into_iter()
        .find_map(|(id, required)| required.then_some(id))
        .expect("the flip has a required cleanup cut");
    let other = ops_in(&planned.programs[0].setup)
        .into_iter()
        .find_map(|(id, required)| (!required).then_some(id))
        .expect("the first setup has an ordinary toolpath");

    // Refuse both, as a verification that could not finish them would.
    let mut value = serde_json::to_value(&planned).unwrap();
    for outcome in value["operation_outcomes"].as_array_mut().unwrap() {
        if outcome["id"] == cleanup || outcome["id"] == other {
            outcome["status"] = json!("refused");
            outcome["reason"] = json!("Test refusal");
        }
    }
    let planned: Planned = serde_json::from_value(value).unwrap();
    let simulations = Simulations::default();
    let evidence = simulation_evidence(&part, &planned, &simulations, 1, |_| {}).unwrap();
    let report = format_verification(&part, &planned, &draft, 1, "", &evidence);
    let problem = |op: &str| {
        values(&report["problems"])
            .iter()
            .find(|problem| problem["op"] == op && problem["source"] == "operationOutcome")
            .cloned()
            .unwrap_or_else(|| panic!("{op} has an outcome problem: {report:#}"))
    };
    assert!(problem(&cleanup)["fix"].is_null());
    assert_eq!(problem(&other)["fix"]["label"], "Defer this operation");
}

#[cfg(test)]
#[test]
fn shallow_mold_parallel_has_clear_withdrawals() {
    use std::time::Instant;

    use chipwise_cam::{Planner, analyse_step, engine::NextRegistry};

    let mold = include_bytes!("../../../../cam/samples/mold.step");
    let part = analyse_step(mold).unwrap();
    let mut draft = Draft::new("mold.step", "");
    let mut planner = Planner::default();
    let job = draft.prepare(&part).unwrap();
    draft.engine = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    // An authored Parallel finish over every face of the Mold with T10, the
    // corner-radius cutter, limited to the shallow band below the part top.
    for operation in &mut draft.engine.operations {
        operation.enabled = false;
    }
    let faces = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|face| face["id"].as_u64())
        .collect();
    let id = draft
        .engine
        .add_operation(
            chipwise_cam::spec::targets::PARALLEL_FINISH,
            "top",
            chipwise_cam::OperationTargets {
                faces,
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"floor_z_mm": -1.25, "tool": "bull6r1"})).unwrap(),
        )
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    let started = Instant::now();
    let planned = planner.plan_preview(&part, job).unwrap();
    eprintln!(
        "Mold parallel preview {:.3} s",
        started.elapsed().as_secs_f64()
    );
    assert!(planned.has_toolpaths(), "{:?}", planned.operation_outcomes);
    let finish = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let calculated = finish.calculated.as_ref().unwrap();
    // The radial chip-thinning solve returns the stepover to floating precision.
    assert!((calculated["stepover_mm"].as_f64().unwrap() - 0.72).abs() < 1e-5);
    assert_eq!(calculated["params"]["floor_z_mm"]["value"], -1.25);

    let evidence =
        simulation_evidence(&part, &planned, &Simulations::default(), 0, |_| {}).unwrap();
    let setups = evidence["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 1);
    let blockers: Vec<_> = setups[0]["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| {
            matches!(
                problem["kind"].as_str(),
                Some("rapid_into_stock" | "collision" | "limit")
            )
        })
        .collect();
    assert!(blockers.is_empty(), "{blockers:#?}");
}

pub(crate) fn empty_verification(rev: u64, current: bool, pct: u8) -> Value {
    json!({
        "rev":rev, "current":current, "pct":pct, "problems":[], "problemGroups":[],
        "deviationMesh":null, "programEmpty":true, "programMessage":NO_TOOLPATHS,
    })
}

pub(crate) fn format_verification(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    rev: u64,
    deviation_mesh: &str,
    simulation: &Value,
) -> Value {
    if !planned.has_toolpaths() {
        return empty_verification(rev, true, 100);
    }
    let labels = DiagnosticLabels::new(Some(draft), Some(planned));
    let features = feature_anchors(part, planned);
    let faces = face_anchors(part, planned);
    let display_setup = planned.plan["setups"].get(0).map(|setup| &setup["id"]);
    let model_frame = geometry::display_frame(planned, None).ok();
    let mut deviation_tolerance = None;
    let mut final_stock = None;
    let mut problems = Vec::new();
    // The replayed program of each setup. Export releases only these.
    let mut programs = serde_json::Map::new();
    let mut evidence = serde_json::Map::new();
    for setup in values(&simulation["setups"]) {
        let setup_id = setup["setup"].as_str().unwrap_or_default();
        if let Some(program) = setup["program"].as_str() {
            programs.insert(setup_id.to_owned(), json!(program));
        }
        if let Some(key) = setup["evidenceKey"].as_str() {
            evidence.insert(setup_id.to_owned(), json!(key));
        }
        if Some(&setup["setup"]) == display_setup {
            deviation_tolerance = setup["leftover"]["tolerance_mm"].as_f64();
        }
        if setup["finalStock"].is_object() {
            final_stock = Some(&setup["finalStock"]);
        }
        for issue in values(&setup["problems"]) {
            let kind = issue["kind"].as_str().unwrap_or("limit");
            let witness: Option<Vec3> = serde_json::from_value(issue["xyz"].clone()).ok();
            let xyz = Vec3::deserialize(&issue["xyzPart"])
                .ok()
                .and_then(|xyz| model_frame.map(|frame| frame.work(xyz)))
                .or_else(|| witness.and_then(|xyz| geometry::display_point(planned, setup_id, xyz)))
                .map(|point| point.map(|value| rounded(value, 1000.)));
            let message = issue["message"]
                .as_str()
                .unwrap_or("Setup verification found a problem");
            let body = issue["contact_body"].as_str().unwrap_or(match kind {
                "gouge" => "part",
                "left" | "rapid_into_stock" => "stock",
                "fixture" => "fixture",
                _ => "",
            });
            let what = issue["what"]
                .as_str()
                .filter(|what| *what != message)
                .or_else(|| issue["tool_part"].as_str())
                .unwrap_or(if kind == "left" { "tool" } else { message });
            let target = if body == "fixture" {
                issue["object_label"]
                    .as_str()
                    .or_else(|| issue["with"].as_str())
                    .unwrap_or("workholding")
            } else if body.is_empty() {
                issue["with"].as_str().unwrap_or_default()
            } else {
                body
            };
            let named_feature = issue["feature"].as_str().and_then(|id| {
                features
                    .iter()
                    .chain(&faces)
                    .find(|feature| feature.id == id)
            });
            let nearest_feature = named_feature.or_else(|| {
                let xyz = xyz?;
                nearest_feature(&features, xyz).or_else(|| {
                    (kind == "left")
                        .then(|| nearest_feature(&faces, xyz))
                        .flatten()
                })
            });
            let region_size = serde_json::from_value(issue["regionSize"].clone())
                .ok()
                .and_then(|size| {
                    let origin = geometry::display_point(planned, setup_id, [0.; 3])?;
                    let extent = geometry::display_point(planned, setup_id, size)?;
                    Some(std::array::from_fn(|i| {
                        rounded((extent[i] - origin[i]).abs(), 1000.)
                    }))
                });
            let region_text = issue["regionDescription"].as_str().and_then(|description| {
                let [x, y, z] = xyz?;
                let [width, length, _] = region_size?;
                let depth = issue["depth"].as_f64()?;
                let location = nearest_feature.map_or_else(
                    || "Centred".into(),
                    |feature| format!("Near {}, centred", feature.name),
                );
                let mut text = format!(
                    "{}. {location} at X {x}, Y {y}, Z {z} mm. Footprint spans {width} × {length} mm, with up to {depth} mm of excess stock.",
                    description.trim_end_matches('.')
                );
                if let Some(count) = issue["regionCount"].as_u64().filter(|count| *count > 1) {
                    text.push_str(&format!(" {count} nearby stock patches."));
                }
                Some(text)
            });
            let nearest_op = issue["op"]
                .as_str()
                .filter(|id| !id.is_empty())
                .and_then(|id| {
                    labels
                        .operation(id)
                        .map(|name| json!({"id":id, "name":name}))
                });
            let mut problem = json!({
                "id":problems.len() + 1, "kind":kind, "severity":issue["severity"],
                "setup":setup_id, "op":issue["op"], "line":issue["line"], "t":issue["t"],
                "xyz":xyz, "depth":issue["depth"],
                "text":labels.text(region_text.as_deref().unwrap_or(message)),
                "what":labels.text(what), "with":target, "contactBody":issue["contact_body"],
                "contactStatus":issue["status"],
                "nearestFeature":nearest_feature.map(|feature| json!({"id":feature.id,"name":feature.name})),
                "nearestOp":nearest_op,
                "accepted":issue["accepted"] == true,
            });
            if kind == "left"
                && issue["blocksPost"] != true
                && chipwise_cam::verification::can_accept(issue)
            {
                problem["noteReview"] = issue["id"].clone();
            }
            for field in [
                "fix",
                "attemptedMoveIndex",
                "blocksPost",
                "stockReview",
                "residualCells",
                "regionCount",
                "volumeMm3",
                "code",
                "class",
                "machinePart",
                "predecessor",
                "source",
                "fixture",
                "wallLeftover",
                "radiusMm",
                "gapReason",
                "areaMm2",
                "levelDepthMm",
            ] {
                if let Some(value) = issue.get(field) {
                    problem[field] = value.clone();
                }
            }
            if let Some(size) = region_size {
                problem["regionSize"] = json!(size);
                if issue["bounds"].is_null()
                    && let Some(center) = xyz
                {
                    problem["bounds"] = json!({
                        "min": std::array::from_fn::<_, 3, _>(|i| center[i] - size[i] / 2.),
                        "max": std::array::from_fn::<_, 3, _>(|i| center[i] + size[i] / 2.),
                    });
                }
                if let Some(description) = issue["regionDescription"].as_str() {
                    problem["regionDescription"] = json!(labels.text(description));
                }
            }
            if let Some(frame) = model_frame
                && let Ok(mut rings) = Vec::<Vec<Vec3>>::deserialize(&issue["regionRingsPart"])
            {
                for point in rings.iter_mut().flatten() {
                    *point = frame.work(*point);
                }
                problem["bounds"] = json!(geometry::ring_bounds(&rings));
                problem["regionRings"] = json!(rings);
            }
            if problem["bounds"].is_null()
                && let Some(bounds) = display_problem_bounds(planned, setup_id, issue)
            {
                if xyz.is_none() {
                    problem["xyz"] = json!(std::array::from_fn::<_, 3, _>(|i| {
                        rounded((bounds.min[i] + bounds.max[i]) / 2., 1000.)
                    }));
                }
                problem["bounds"] = json!(bounds);
            }
            if let Some(reason) = issue["reason"].as_str() {
                problem["reason"] = json!(labels.text(reason));
            }
            if let Some(fingerprint) = region_fingerprint(setup_id, issue) {
                problem["regionFingerprint"] = json!(fingerprint);
            }
            if let Some(feature) = named_feature {
                problem["feature"] = json!(feature.id);
            }
            problems.push(problem);
        }
    }
    for outcome in &planned.operation_outcomes {
        if !matches!(
            outcome["status"].as_str(),
            Some("refused" | "uncertain" | "pending" | "noTool")
        ) || problems
            .iter()
            .any(|issue| issue["op"] == outcome["id"] && issue["source"] != ADAPTIVE_STOCK_LEFT)
        {
            continue;
        }
        let text = outcome["reason"]
            .as_str()
            .unwrap_or("Operation verification was incomplete");
        let mut problem = json!({
            "id":problems.len() + 1, "kind":"limit", "severity":"error", "source":"operationOutcome",
            "setup":outcome["setup"], "op":outcome["id"], "text":labels.text(text), "t":null, "line":null,
            "accepted":false,
        });
        // Switching off a flip's required cleanup cut only trades this
        // problem for a blocked flip, so it is not offered as a fix.
        if !required_flip_cut(planned, &outcome["id"]) {
            problem["fix"] = json!({"label":"Defer this operation","patch":{"op":outcome["id"],"enabled":false}});
        }
        problems.push(problem);
    }
    for finding in values(&planned.readiness["blockers"])
        .iter()
        .filter(|finding| finding["kind"] == "unsupported_coolant")
    {
        let target = &finding["target"];
        let op = target["op"].as_str().expect("coolant finding operation");
        let text = finding["text"].as_str().expect("coolant finding text");
        problems.push(json!({
            "id":problems.len() + 1, "kind":finding["kind"], "severity":finding["severity"], "source":"postCapability",
            "setup":target["setup"], "op":op, "text":labels.for_operation(op, text), "accepted":false,
        }));
    }
    let mut report = json!({
        "rev":rev, "current":true, "pct":100, "problems":problems,
        "deviationMesh":deviation_mesh, "deviationTolerance":deviation_tolerance,
        "programs":programs, "evidence":evidence,
    });
    if let Some(final_stock) = final_stock {
        report["finalStock"] = final_stock.clone();
    }
    report
}

fn display_problem_bounds(planned: &Planned, setup_id: &str, issue: &Value) -> Option<Bounds> {
    let bounds: Bounds = serde_json::from_value(issue["bounds"].clone()).ok()?;
    let a = geometry::display_point(planned, setup_id, bounds.min)?;
    let b = geometry::display_point(planned, setup_id, bounds.max)?;
    Some(Bounds {
        min: std::array::from_fn(|i| rounded(a[i].min(b[i]), 1000.)),
        max: std::array::from_fn(|i| rounded(a[i].max(b[i]), 1000.)),
    })
}

fn region_fingerprint(setup: &str, issue: &Value) -> Option<String> {
    // A region accepted as a note must be reviewed if it later blocks posting.
    let blocks_post = issue["blocksPost"] == true;
    let native = issue["regionFingerprint"].as_str()?;
    let evidence = json!(["cells-v1", setup, native, blocks_post]);
    Some(format!("{:x}", Sha256::digest(evidence.to_string())))
}

/// Whether the plan made this operation as a cut an automatic flip needs.
fn required_flip_cut(planned: &Planned, op: &Value) -> bool {
    values(&planned.plan["setups"])
        .iter()
        .flat_map(|setup| values(&setup["operations"]))
        .any(|target| target["id"] == *op && target["required_flip_cut"] == true)
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

struct Feature {
    id: String,
    name: String,
    anchors: Vec<Vec3>,
}

fn face_anchors(part: &Part, planned: &Planned) -> Vec<Feature> {
    values(&part.analysis["faces"])
        .iter()
        .filter_map(|face| {
            let point = serde_json::from_value(face["centroid"].clone()).ok()?;
            let index = usize::try_from(face["id"].as_u64()?).ok()?;
            let name = geometry::face_name(face);
            Some(Feature {
                id: geometry::face_id(index),
                name: format!("{name} (face {index})"),
                anchors: vec![geometry::display_model_point(planned, point)?],
            })
        })
        .collect()
}

fn feature_anchors(part: &Part, planned: &Planned) -> Vec<Feature> {
    let face_centroids: HashMap<_, _> = values(&part.analysis["faces"])
        .iter()
        .filter_map(|face| {
            let xyz = serde_json::from_value(face["centroid"].clone()).ok()?;
            Some((
                face["id"].as_u64()?,
                geometry::display_model_point(planned, xyz)?,
            ))
        })
        .collect();
    values(&part.analysis["features"])
        .iter()
        .filter_map(|feature| {
            let kind = geometry::feature_kind(feature["family"].as_str()?)?;
            let id = feature["id"].as_str()?;
            let name = feature["description"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(kind);
            let mut anchors: Vec<_> = values(&feature["faces"])
                .iter()
                .filter_map(|face| face_centroids.get(&face.as_u64()?).copied())
                .collect();
            let record = &feature["record"];
            for key in ["location", "center", "origin", "at"] {
                if let Ok(xyz) = serde_json::from_value(record[key].clone())
                    && let Some(point) = geometry::display_model_point(planned, xyz)
                {
                    anchors.push(point);
                }
            }
            (!anchors.is_empty()).then_some(Feature {
                id: id.into(),
                name: name.into(),
                anchors,
            })
        })
        .collect()
}

fn nearest_feature(features: &[Feature], xyz: Vec3) -> Option<&Feature> {
    features
        .iter()
        .flat_map(|feature| {
            feature
                .anchors
                .iter()
                .map(move |&point| (feature, distance_sq(xyz, point)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(feature, _)| feature)
}

fn distance_sq(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

// Keep individual findings in the session for acceptance and publish one
// summary row per matching left-stock group. Its witnesses stay addressable
// by their individual finding IDs in problemGroups.
pub(crate) fn verification_response(report: &Value) -> Value {
    if report["programEmpty"] == true {
        return report.clone();
    }
    let problems = values(&report["problems"]);
    let mut by_message = BTreeMap::<_, Vec<_>>::new();
    for problem in problems {
        let key = [
            "setup",
            "kind",
            "severity",
            "text",
            "what",
            "with",
            "contactBody",
            "contactStatus",
            "stockReview",
        ]
        .map(|field| problem[field].as_str().unwrap_or_default());
        by_message
            .entry((
                key,
                problem["blocksPost"] == true,
                problem
                    .get("regionSize")
                    .or_else(|| problem.get("regionRings"))
                    .and_then(|_| problem["id"].as_u64()),
            ))
            .or_default()
            .push(problem);
    }
    let mut summaries = Vec::new();
    let mut groups = Vec::new();
    for members in by_message.into_values() {
        let first = members[0];
        let locations: Vec<_> = members.iter().map(|problem| {
            let mut location = json!({
                "problem":problem["id"], "xyz":problem["xyz"], "nearestFeature":problem["nearestFeature"],
                "nearestOp":problem["nearestOp"],
                "op":problem["op"], "line":problem["line"], "t":problem["t"], "moveIndex":problem["moveIndex"],
                "attemptedMoveIndex":problem["attemptedMoveIndex"], "depth":problem["depth"],
                "accepted":problem["accepted"], "fix":problem["fix"],
                "bounds":problem["bounds"], "regionSize":problem["regionSize"],
                "regionFingerprint":problem["regionFingerprint"],
                "regionDescription":problem["regionDescription"],
                "residualCells":problem["residualCells"], "regionCount":problem["regionCount"],
                "stockReviewChanged":problem["stockReviewChanged"],
                "text":problem["text"],
            });
            for field in ["source", "fixture", "regionRings"] {
                if let Some(value) = problem.get(field) {
                    location[field] = value.clone();
                }
            }
            location
        }).collect();
        let accepted = members.iter().all(|problem| problem["accepted"] == true);
        let mut group = json!({
            "id":first["id"], "setup":first["setup"], "kind":first["kind"], "severity":first["severity"],
            "text":first["text"], "count":members.len(), "locations":locations, "accepted":accepted,
        });
        if let Some(fixture) = first.get("fixture") {
            group["fixture"] = fixture.clone();
        }
        if first["blocksPost"] == true {
            group["blocksPost"] = json!(true);
            group["residualCells"] = first["residualCells"].clone();
        }
        if let Some(size) = first.get("regionSize") {
            group["regionSize"] = size.clone();
        }
        if first["regionFingerprint"].is_string() {
            group["regionFingerprint"] = first["regionFingerprint"].clone();
        }
        if first["kind"] == "left" {
            let maximum = members
                .iter()
                .filter_map(|problem| problem["depth"].as_f64())
                .reduce(f64::max);
            group["maxThickness"] = json!(maximum);
            group["nearestFeature"] = first["nearestFeature"].clone();
            if let Some(count) = first["regionCount"].as_u64() {
                group["regionCount"] = json!(count);
            }
            let mut summary = first.clone();
            summary["count"] = json!(members.len());
            summary["accepted"] = json!(accepted);
            summary["maxThickness"] = json!(maximum);
            summaries.push(summary);
        } else {
            summaries.extend(members.into_iter().cloned());
        }
        groups.push(group);
    }
    for items in [&mut summaries, &mut groups] {
        items.sort_by_key(|item| item["id"].as_u64());
    }
    let mut response = json!({
        "rev":report["rev"], "current":report["current"], "pct":report["pct"], "deviationMesh":report["deviationMesh"],
        "deviationTolerance":report["deviationTolerance"], "programs":report["programs"], "evidence":report["evidence"],
        "problems":summaries, "problemGroups":groups, "leftoverCount":leftover_count(problems),
    });
    if let Some(final_stock) = report.get("finalStock") {
        response["finalStock"] = final_stock.clone();
    }
    response
}
