//! Locate and group lowered replay findings while retaining their IDs.
//!
//! Verification progress tracks replay completion. The leftover count covers
//! reported findings. The deviation mesh shows the remaining stock.

use chipwise_cam::verification::leftover_count;
pub(crate) use chipwise_cam::verification::stock_review;
use chipwise_cam::{Bounds, NO_TOOLPATHS, Part, Planned};
use chipwise_finding::Finding;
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

/// A problem row as the library's release rule reads it.
pub(crate) fn release_problem(problem: &Value) -> release::Problem<'_> {
    let mut read = release::Problem::default();
    read.severity = serde_json::from_value(problem["severity"].clone()).ok();
    read.kind = problem["kind"].as_str();
    read.accepted = problem["accepted"] == true;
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
    // A setup asks for the replay of the setup before it beside its own
    // posting, so asking for the last one first runs the setups' posting
    // and replays side by side. Their rows are read in machining order.
    if let Some(last) = programs.last() {
        let _ = simulations.get(rev, &last.setup, part, planned);
    }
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
                    let mut row = fixture_trim(planned, &setup.setup, outcome, fixture);
                    row["op"] = outcome["id"].clone();
                    row
                }).chain(
                    // Stock a toolpath leaves is not reported (Gardner,
                    // 2026-12-10): the stock view shows it. That covers a
                    // roughing level's gaps, the round a cutter leaves in a
                    // corner and a corner it could not reach. A leftover the
                    // planner raises as a warning is a defect it names, such
                    // as a hole not drilled through, and stays.
                    outcome
                        .wall_leftovers()
                        .filter(|leftover| leftover["severity"] == "warning")
                        .map(|leftover| {
                            json!({
                                "kind":"left", "severity":"warning",
                                "source":"contour",
                                "message":leftover["text"], "wallLeftover":leftover["name"],
                                "xyz":leftover["xyz"], "depth":leftover["remainingMm"], "radiusMm":leftover["radiusMm"],
                                "op":outcome["id"], "contact_body":"stock", "what":"",
                            })
                        }),
                )
            })
            .collect();
        // Cuts the linker left out of a generated toolpath, as its comments
        // say: notes, since the replay shows the stock but not why.
        let to_setup = geometry::display_frame(planned, Some(&setup.setup))
            .ok()
            .map(|frame| move |xyz: Vec3| frame.work(xyz));
        problems.extend(
            setup.skipped_cuts(to_setup.as_ref().map(|work| work as &dyn Fn(Vec3) -> Vec3)),
        );
        let evidence = match result {
            Ok(simulation) => {
                problems.extend(simulation.issues.iter().cloned());
                json!({
                    "setup":setup.setup, "problems":problems, "program":simulation.program,
                    "evidenceKey":simulation.key, "replay":simulation.evidence,
                    "leftover":{"tolerance_mm":simulation.tolerance},
                })
            }
            Err(error) => {
                // A row about the whole setup is shown at the program's start.
                let row = |finding: &Finding| {
                    let mut finding = finding.clone();
                    finding.setup.get_or_insert_with(|| setup.setup.clone());
                    if finding.op.is_none() && finding.line.is_none() && finding.at.is_none() {
                        finding.t.get_or_insert(0.);
                    }
                    crate::simulation::issue(&finding)
                };
                match &error {
                    // A superseded revision shows nothing.
                    SimulationError::Canceled => return None,
                    SimulationError::Failed(finding) => problems.push(row(finding)),
                    // Each toolpath says why it cannot run; one more row
                    // says the setup has no simulation.
                    SimulationError::NothingToReplay { issues } => {
                        problems.extend(issues.iter().cloned());
                        problems.push(row(&chipwise::replay::unavailable(error.to_string())));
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

/// A fixture that kept a toolpath off part of its cut, as one warning for
/// the toolpath and that fixture (ux40 r2 S7): the toolpath cannot finish
/// with that tool and that fixture where it is. It names the fixture as
/// the setup labels it, says how much was left and how low when the
/// planner measured the trimmed stretches, and is placed at the lowest.
fn fixture_trim(
    planned: &Planned,
    setup: &str,
    outcome: &chipwise_cam::OperationOutcome,
    fixture: &str,
) -> Value {
    let label = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["id"] == setup)
        .flat_map(|item| item["fixtures"].as_array().into_iter().flatten())
        .find(|item| item["id"] == fixture)
        .and_then(|item| item["label"].as_str())
        .filter(|label| !label.is_empty())
        .unwrap_or("A fixture");
    let trimmed: Vec<&Value> = outcome
        .avoidance_leftovers()
        .filter(|entry| entry["action"] == "trimmed" && entry["obstacle_name"] == fixture)
        .collect();
    let length: f64 = trimmed
        .iter()
        .filter_map(|entry| entry["length_mm"].as_f64())
        .sum();
    let lowest = trimmed
        .iter()
        .filter_map(|entry| entry["at"]["xyz"].as_array())
        .min_by(|a, b| {
            a[2].as_f64()
                .unwrap_or(0.)
                .total_cmp(&b[2].as_f64().unwrap_or(0.))
        });
    let subject = match trimmed
        .first()
        .and_then(|entry| entry["component"].as_str())
    {
        Some("holder") => "the tool holder",
        Some("shank") => "the tool shank",
        Some("cutter") => "the cutter",
        _ => "the tool",
    };
    let message = match lowest.and_then(|xyz| xyz[2].as_f64()) {
        Some(z) if length > 0.0 => format!(
            "{label} keeps the tool off {length:.1} mm of this cut, down to Z{}. \
             Where {subject} would hit it the cut is left undone: move the fixture, or use a tool that reaches past it.",
            rounded(z, 100.)
        ),
        _ => format!(
            "{label} keeps the tool off part of this cut. \
             Where {subject} would hit it the cut is left undone: move the fixture, or use a tool that reaches past it."
        ),
    };
    let mut row = json!({
        "kind":"left", "severity":"warning", "source":"fixtureTrim",
        "message":message, "fixture":fixture, "contact_body":"stock", "what":"",
    });
    if let Some(xyz) = lowest {
        row["xyz"] = json!(xyz);
    }
    row
}

#[cfg(test)]
#[test]
fn shallow_dome_parallel_has_clear_withdrawals() {
    use std::time::Instant;

    use chipwise_cam::{Planner, analyse_step, engine::NextRegistry};

    let dome = include_bytes!("../../../../cam/fixtures/coupons/dome.step");
    let part = analyse_step(dome).unwrap();
    let mut draft = Draft::new("dome.step", "");
    draft.add_setup("top", None).unwrap();
    let mut planner = Planner::default();
    let job = draft.prepare_for_plan(&part).unwrap();
    draft.engine = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    // An authored Parallel finish over every face of the dome coupon with
    // T10, the corner-radius cutter, limited to the shallow band below the
    // part top.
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
            chipwise_cam::spec::targets::PARALLEL_FINISH.as_str(),
            "top",
            chipwise_cam::OperationTargets {
                faces,
                ..Default::default()
            },
            None,
            serde_json::from_value(
                json!({"floor_z_mm": -1.25, "tool": "bull6r1", "stepover_mm":0.72}),
            )
            .unwrap(),
        )
        .unwrap();
    let job = draft.prepare(&part).unwrap();
    let started = Instant::now();
    let planned = planner.plan_preview(&part, job).unwrap();
    eprintln!(
        "Dome parallel preview {:.3} s",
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
    assert_eq!(calculated["params"]["stepover_mm"]["value"], 0.72);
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

/// Cuts the linker left out keep their own rows through grouping, each with
/// its own reason and place, as notes that hold nothing and count no stock.
#[cfg(test)]
#[test]
fn skipped_cut_notes_stay_apart_and_hold_nothing() {
    use chipwise_cam::SetupProgram;
    let note = |id: u64, text: &str, xyz: Vec3| {
        json!({
            "id":id, "kind":SetupProgram::SKIPPED_CUT_KIND, "source":SetupProgram::LINKER_SOURCE,
            "severity":chipwise_finding::Severity::Note, "setup":"top", "op":"finish", "xyz":xyz,
            "text":text, "what":text, "with":"", "contactBody":null, "accepted":false,
        })
    };
    let report = json!({"rev":1, "current":true, "pct":100, "problems":[
        note(1, "57 of 281 cuts left out at setup X1, Y2, Z3 mm: Stock.", [1., 2., 3.]),
        note(2, "A cut was left out at setup X10, Y0, Z4 mm: Stock.", [10., 0., 4.]),
        note(3, "A cut was left out at setup X11, Y0, Z4 mm: Stock.", [11., 0., 4.]),
        note(4, "A cut was left out at setup X12, Y0, Z4 mm: Holder.", [12., 0., 4.]),
    ]});
    let response = verification_response(&report);
    let problems = values(&response["problems"]);
    assert_eq!(problems.len(), 4, "{response:#}");
    assert_eq!(values(&response["problemGroups"]).len(), 4);
    for (problem, expected) in problems.iter().zip(values(&report["problems"])) {
        assert_eq!(problem["xyz"], expected["xyz"]);
        assert_eq!(problem["text"], expected["text"]);
        assert!(!blocks_post(problem) && can_accept(problem), "{problem}");
    }
    assert_eq!(response["leftoverCount"], 0);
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
    let mut replays = serde_json::Map::new();
    for setup in values(&simulation["setups"]) {
        let setup_id = setup["setup"].as_str().unwrap_or_default();
        if let Some(replay) = setup.get("replay") {
            replays.insert(setup_id.to_owned(), replay.clone());
        }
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
                "finding",
                "findingEvidence",
                "causedByFinding",
                "machinePart",
                "predecessor",
                "source",
                "fixture",
                "wallLeftover",
                "radiusMm",
                "gapReason",
                "areaMm2",
                "levelDepthMm",
                "faces",
                "features",
                "count",
                "cutsLeft",
                "cutsOf",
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
    // A switched-on toolpath the planner refused or could not finish is not
    // in the program. The job's readiness lists it as a warning with its
    // reason; the replay has nothing of it to report.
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
            "coolantCause":finding["coolantCause"],
        }));
    }
    let mut report = json!({
        "rev":rev, "current":true, "pct":100, "problems":problems,
        "deviationMesh":deviation_mesh, "deviationTolerance":deviation_tolerance,
        "programs":programs, "evidence":evidence, "replays":replays,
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
            // The region text gives the place; a native face number means
            // nothing to a machinist.
            Some(Feature {
                id: geometry::face_id(index),
                name: geometry::face_name(face).to_owned(),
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
            for field in ["source", "fixture", "regionRings", "findingEvidence"] {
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

#[cfg(test)]
#[test]
fn replay_evidence_tracks_inputs_even_when_instructions_match() {
    use chipwise_cam::{MachineCatalog, Planner, StockAccuracy, analyse_step};
    use chipwise_kinematics::{MachineModel, profiles};
    let part = analyse_step(include_bytes!(
        "../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let catalog = |max_rpm| {
        let mut definition = profiles::named("xyz").unwrap().machine().clone();
        definition.name = "test-mill".into();
        definition.max_rpm = max_rpm;
        MachineCatalog::new(vec![MachineModel::from_machine(&definition).unwrap()]).unwrap()
    };
    let mut job: chipwise_cam::Job = serde_json::from_value(json!({
        "machine":"test-mill", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing",
          "enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
    })).unwrap();
    job.step.filename = "cube.step".into();
    job.machine_catalog = Some(catalog(12000.));
    let mut planned = Planner::default().plan_preview(&part, job).unwrap();
    let report = |plan: &Planned| {
        let rows = simulation_evidence(&part, plan, &Simulations::default(), 1, |_| {}).unwrap();
        let row = &rows["setups"][0];
        assert!(
            row["program"].is_string() && row["evidenceKey"].is_string(),
            "{rows}"
        );
        (row["program"].clone(), row["evidenceKey"].clone())
    };
    let original = report(&planned);
    let mut draft = Draft::new("cube.step", "");
    draft.engine = planned.job.clone();
    let simulations = Simulations::default();
    let verified =
        crate::release::verify(&part, &planned, &draft, &simulations, 1, "", |_| {}).unwrap();
    assert_eq!(original.1, verified["evidence"]["top"]);
    let evidence = &simulations.completed("top").unwrap().evidence;
    let rebuilt = release::ReplayKeys::new(&part, &planned, "other build");
    let other_key = rebuilt.identity("top", evidence, None).unwrap();
    assert_ne!(original.1, other_key);

    let post = |plan: &Planned, request: Value| {
        let view = crate::release::snapshot(&part, plan, &draft, &verified, 1);
        crate::output::post(
            &part,
            plan,
            &view,
            &request,
            1,
            "",
            Some(&verified),
            &|id| simulations.completed(id)?.lowering.clone(),
        )
        .unwrap()
    };
    assert_eq!(
        post(&planned, json!({"post":"linuxcnc-tcp"})).files.len(),
        1
    );
    assert!(post(&planned, json!({"post":"iso-tcp"})).decisions[0].awaits_verification());
    planned.job.stock_accuracy = StockAccuracy::Fine;
    let stale = post(&planned, json!({}));
    assert!(stale.files.is_empty());
    assert!(stale.decisions[0].awaits_verification());
    assert_eq!(stale.response["export"]["state"], "checking");
    let fine = report(&planned);
    planned.job.stock_accuracy = StockAccuracy::Normal;
    planned.job.machine_catalog = Some(catalog(15000.));
    let machine = report(&planned);
    planned.job.machine_catalog = Some(catalog(12000.));
    let calculated = planned.job.operations[0].calculated.as_mut().unwrap();
    calculated["stickout_mm"] = json!(35.);
    let assembly = report(&planned);
    let mut same = Vec::new();
    for (case, (program, key)) in [
        ("spacing", fine),
        ("machine", machine),
        ("assembly", assembly),
    ] {
        assert_eq!(program, original.0, "{case}");
        if key == original.1 {
            same.push(case);
        }
    }
    assert!(same.is_empty(), "unchanged evidence for {same:?}");
}
