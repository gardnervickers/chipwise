//! Locate and group verification findings while retaining their individual IDs.

use camlib::motion::{Curve, MoveKind, Vec3};
use chipwise_cam::verification::leftover_count;
pub(crate) use chipwise_cam::verification::stock_review;
use chipwise_cam::{Bounds, Part, Planned, StockReviewScope};
use chipwise_sim::stock::{LeftoverReview, Region, Simulation};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

use crate::{
    draft::Draft,
    geometry,
    presentation::{DiagnosticLabels, rounded},
    simulation::Simulations,
};

pub(crate) fn blocks_post(problem: &Value) -> bool {
    problem["accepted"] != true && (problem["severity"] == "error" || problem["blocksPost"] == true)
}

pub(crate) fn can_accept(problem: &Value) -> bool {
    problem["severity"] == "note"
        || (problem["kind"] == "left"
            && problem["severity"] == "warning"
            && problem["regionFingerprint"].is_string())
}

pub(crate) fn region_review_key(problem: &Value) -> Option<String> {
    problem["regionFingerprint"]
        .as_str()
        .map(|fingerprint| format!("region:{fingerprint}"))
}

pub(crate) fn simulation_evidence(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    snapshot: &Value,
    simulations: &Simulations,
    rev: u64,
    progress: impl Fn(u8) + Sync,
) -> Option<Value> {
    let mut evidence = chipwise_cam::simulate_with_progress_until(
        planned,
        |pct| progress(pct / 3),
        simulations.canceled(),
    )?;
    let setups = evidence["setups"]
        .as_array_mut()
        .expect("native setup reports");
    let count = setups.len().max(1);
    for (index, setup) in setups.iter_mut().enumerate() {
        if !simulations.is_current() {
            return None;
        }
        let id = setup["setup"].as_str().unwrap_or_default().to_owned();
        let result = simulations.get(rev, &id, part, planned, draft, snapshot);
        if !simulations.is_current() {
            return None;
        }
        let scoped_review = setup["leftover"]["status"] == "compared";
        let scope = StockReviewScope::from_evidence(&setup["leftover"]["review_scope"]);
        let issues = setup["problems"].as_array_mut().expect("native findings");
        match result {
            Ok(simulation) => {
                let scoped_review = scoped_review && simulation.has_axial_stock_model();
                // Keep plan-time refusals and workholding findings. The posted
                // simulation owns stock contacts and target comparisons. An
                // axial plan also supplies the existing material review scope.
                issues.retain(|issue| {
                    if issue["kind"] == "left" {
                        return scoped_review && review_region_has_excess(issue, &simulation.stock);
                    }
                    issue["with"] != "posted G-code"
                        && issue["what"] != "stock comparison"
                        && !(issue["kind"] == "gouge"
                            && issue["op"].as_str().is_some_and(str::is_empty))
                        && !(issue["contact_body"] == "stock" && issue["line"].is_number())
                });
                for issue in issues.iter_mut() {
                    if issue["kind"] == "left" {
                        issue["t"] = json!(simulation.stock_review_time());
                    } else if let Some(line) = issue["line"].as_u64() {
                        issue["t"] = json!(simulation.time_at_line(line as usize));
                    }
                }
                issues.extend(simulation.issues.iter().cloned());
                let result = scope.and_then(|scope| {
                    let axial = scoped_review.then(|| AxialReview {
                        has_opposed_program: has_opposed_program(planned, &id),
                        tolerance: simulation.tolerance,
                        mesh_deflection: part.mesh["deflection_mm"].as_f64().unwrap_or(0.0),
                    });
                    let mut review =
                        review_leftover(&simulation.stock, &scope, axial, simulations.canceled())?;
                    if scoped_review {
                        reconcile_corner_continuations(
                            &mut review,
                            &simulation.stock,
                            &scope,
                            part,
                            simulations.canceled(),
                        )?;
                    }
                    Ok(review)
                });
                if !simulations.is_current() {
                    return None;
                }
                let mut in_scope_max = None;
                match result {
                    Ok(review) => {
                        in_scope_max = Some(review.max_mm);
                        issues.extend(review.regions.iter().map(|region| {
                            supplemental_leftover(
                                region,
                                simulation.stock_review_time(),
                                scoped_review,
                            )
                        }));
                    }
                    Err(message) => issues.push(json!({
                        "kind":"limit", "severity":"error", "line":null, "t":0.,
                        "message":format!("Stock review scope unavailable: {message}"),
                    })),
                }
                setup["leftover"] = json!({
                    "status":"compared", "tolerance_mm":simulation.tolerance,
                    "inScopeMaxMm":in_scope_max,
                });
            }
            Err(message) => {
                issues.push(json!({
                    "kind":"limit", "severity":"error", "t":0., "line":null,
                    "message":format!("Posted simulation unavailable: {message}"),
                }));
                setup["leftover"]["status"] = json!("unavailable");
            }
        }
        progress(30 + (65 * (index + 1) / count) as u8);
    }
    simulations.is_current().then_some(evidence)
}

#[derive(Clone, Copy)]
struct AxialReview {
    has_opposed_program: bool,
    tolerance: f64,
    mesh_deflection: f64,
}

fn has_opposed_program(planned: &Planned, setup: &str) -> bool {
    let Ok(frame) = geometry::display_frame(planned, Some(setup)) else {
        return false;
    };
    planned.programs.iter().any(|other| {
        other.setup != setup
            && !other.motions.is_empty()
            && geometry::display_frame(planned, Some(&other.setup))
                .is_ok_and(|other| frame.transform_into(other)[10] < -1.0 + 1e-9)
    })
}

fn review_leftover(
    stock: &Simulation,
    scope: &StockReviewScope,
    axial: Option<AxialReview>,
    canceled: &std::sync::atomic::AtomicBool,
) -> Result<LeftoverReview, String> {
    let [dx, dy, dz] = stock.sampling_grid().pitch;
    let radius = dx.hypot(dy) * 0.5;
    let matching_radius = radius + scope.transverse_uncertainty_mm();
    stock.leftover_review_where(
        |point, hit| {
            if !scope.includes(point, hit.point) {
                return false;
            }
            let Some(axial) = axial else {
                return true;
            };
            if scope.represents(point) {
                return true;
            }
            let exposure = stock.vertical_exposure(point);
            if axial.has_opposed_program && exposure == Some([false, true]) {
                return false;
            }
            // A heightfield can already admit possible stock inside this
            // transverse footprint while failing to certify a machining
            // residual. More evidence is required before attributing the
            // whole voxel to a partial-width sliver or a sampled wall tie.
            let lateral_distance = (point[0] - hit.point[0]).hypot(point[1] - hit.point[1]);
            let wall_tie =
                lateral_distance > axial.tolerance && hit.distance <= axial.tolerance + radius;
            let mesh_tie = hit.distance <= axial.tolerance + axial.mesh_deflection;
            !(exposure.is_some_and(|[above, _]| above)
                && scope.reference_admits(point, [dx * 0.5, dy * 0.5, dz * 0.5])
                && (wall_tie || mesh_tie || !stock.supports_axial_voxel_footprint(point)))
        },
        |point, _| axial.is_some() && scope.represents_near(point, matching_radius, dz * 0.5),
        canceled,
    )
}

fn reconcile_corner_continuations(
    review: &mut LeftoverReview,
    stock: &Simulation,
    scope: &StockReviewScope,
    part: &Part,
    canceled: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    if review.regions.is_empty() {
        return Ok(());
    }
    let radii: HashMap<_, _> = values(&part.analysis["features"])
        .iter()
        .filter(|feature| feature["family"] == "fillets" && feature["record"]["side"] == "concave")
        .filter_map(|feature| {
            let radius = feature["record"]["radius"].as_f64()?;
            Some(
                values(&feature["faces"])
                    .iter()
                    .filter_map(move |face| Some((usize::try_from(face.as_u64()?).ok()?, radius))),
            )
        })
        .flatten()
        .collect();
    let mut novel = Vec::with_capacity(review.regions.len());
    for region in review.regions.drain(..) {
        // A resolved sliver can continue around the same machined corner
        // past the end of the certified heightfield cells. Its native
        // removed/retained geometry establishes continuity, through actual
        // excess on that STEP face and within the existing depth band.
        let known_corner = stock
            .nearest_part_surface(region.location)
            .and_then(|hit| radii.get(&hit.face).map(|&radius| (hit.face, radius)));
        if let Some((face, radius)) = known_corner
            && stock.leftover_slice_reaches(
                region.location,
                face,
                radius,
                |point, hit| {
                    scope
                        .includes(point, hit.point)
                        .then(|| scope.represents(point))
                },
                canceled,
            )?
        {
            continue;
        }
        novel.push(region);
    }
    review.regions = novel;
    Ok(())
}

fn supplemental_leftover(region: &Region, time: f64, scoped_review: bool) -> Value {
    let size: Vec3 = std::array::from_fn(|i| region.max[i] - region.min[i]);
    let center: Vec3 = std::array::from_fn(|i| (region.max[i] + region.min[i]) * 0.5);
    json!({
        "kind":"left", "severity":if scoped_review {"note"} else {"warning"},
        "message":"Excess stock remains after the posted motions",
        "contact_body":"stock", "tool_part":"cutter", "t":time, "line":null,
        "xyz":center, "depth":region.max_mm, "volumeMm3":region.volume_mm3,
        "bounds":{"min":region.min,"max":region.max},
        "regionSize":size, "regionFingerprint":region.fingerprint,
        "regionDescription":"Unaddressed stock remains after the posted motions",
        "blocksPost":!scoped_review,
    })
}

fn review_region_has_excess(review: &Value, stock: &chipwise_sim::stock::Simulation) -> bool {
    let center: Option<Vec3> = serde_json::from_value(review["xyz"].clone()).ok();
    let size: Option<Vec3> = serde_json::from_value(review["regionSize"].clone()).ok();
    let Some((center, size)) = center.zip(size) else {
        return false;
    };
    stock.has_leftover(
        std::array::from_fn(|i| center[i] - size[i] / 2. - 0.001),
        std::array::from_fn(|i| center[i] + size[i] / 2. + 0.001),
    )
}

pub(crate) fn format_verification(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    rev: u64,
    deviation_mesh: &str,
    simulation: &Value,
) -> Value {
    let labels = DiagnosticLabels::new(Some(draft), Some(planned));
    let features = feature_anchors(part, planned);
    let faces = face_anchors(part, planned);
    let display_setup = planned.plan["setups"].get(0).map(|setup| &setup["id"]);
    let mut deviation_tolerance = None;
    let mut problems = Vec::new();
    let mut compared_setups = Vec::new();
    let mut in_scope_max_by_setup = BTreeMap::new();
    for setup in values(&simulation["setups"]) {
        let setup_id = setup["setup"].as_str().unwrap_or_default();
        if Some(&setup["setup"]) == display_setup {
            deviation_tolerance = setup["leftover"]["tolerance_mm"].as_f64();
        }
        if setup["leftover"]["status"] == "compared" {
            compared_setups.push(setup_id);
        }
        if let Some(maximum) = setup["leftover"]["inScopeMaxMm"].as_f64() {
            in_scope_max_by_setup.insert(setup_id, maximum);
        }
        let program = planned
            .programs
            .iter()
            .find(|entry| entry.setup == setup_id);
        for issue in values(&setup["problems"]) {
            let kind = issue["kind"].as_str().unwrap_or("limit");
            let move_index = issue["moveIndex"]
                .as_u64()
                .and_then(|index| index.checked_add(1))
                .and_then(|id| geometry::display_move_index(planned, setup_id, id));
            let witness: Option<Vec3> = serde_json::from_value(issue["xyz"].clone()).ok();
            let xyz = witness
                .and_then(|xyz| geometry::display_point(planned, setup_id, xyz))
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
                .or_else(|| nearest_cut(program?, witness?))
                .and_then(|id| {
                    labels
                        .operation(id)
                        .map(|name| json!({"id":id, "name":name}))
                });
            let mut problem = json!({
                "id":problems.len() + 1, "kind":kind, "severity":issue["severity"],
                "setup":setup_id, "op":issue["op"], "line":issue["line"], "t":issue["t"], "moveIndex":move_index,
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
                "source",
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
        ) || problems.iter().any(|issue| issue["op"] == outcome["id"])
        {
            continue;
        }
        let text = outcome["reason"]
            .as_str()
            .unwrap_or("Operation verification was incomplete");
        problems.push(json!({
            "id":problems.len() + 1, "kind":"limit", "severity":"error",
            "setup":outcome["setup"], "op":outcome["id"], "text":labels.text(text), "t":null, "line":null,
            "accepted":false,
            "fix":{"label":"Defer this operation","patch":{"op":outcome["id"],"enabled":false}},
        }));
    }
    json!({
        "rev":rev, "current":true, "pct":100, "problems":problems,
        "deviationMesh":deviation_mesh, "deviationTolerance":deviation_tolerance,
        "comparedStockSetups":compared_setups,
        "leftoverInScopeMaxBySetup":in_scope_max_by_setup,
    })
}

fn display_problem_bounds(planned: &Planned, setup_id: &str, issue: &Value) -> Option<Bounds> {
    let bounds: Bounds = serde_json::from_value(issue["bounds"].clone())
        .ok()
        .or_else(|| {
            // A refused facing cut has no motion or contact witness. The affected
            // volume is the part's top footprint down to the requested floor.
            let op = issue["op"].as_str()?;
            if issue["kind"] != "gouge"
                || !planned
                    .job
                    .operations
                    .iter()
                    .any(|entry| entry.id == op && entry.kind == "facing")
            {
                return None;
            }
            let setup = values(&planned.plan["setups"])
                .iter()
                .find(|setup| setup["id"] == setup_id)?;
            let mut bounds: Bounds = serde_json::from_value(setup["part_bounds"].clone()).ok()?;
            bounds.min[2] = bounds.max[2] - issue["depth"].as_f64()?;
            Some(bounds)
        })?;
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

fn nearest_cut(program: &chipwise_cam::SetupProgram, xyz: Vec3) -> Option<&str> {
    program
        .motions
        .iter()
        .filter(|motion| matches!(motion.kind, MoveKind::Cut | MoveKind::Plunge))
        .map(|motion| {
            (
                motion.operation.as_str(),
                curve_distance_sq(xyz, &motion.curve),
            )
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(op, _)| op)
}

fn curve_distance_sq(xyz: Vec3, curve: &Curve) -> f64 {
    let sweep = match curve {
        Curve::Line { start, end } => return segment_distance_sq(xyz, *start, *end),
        Curve::Arc { sweep_rad, .. } | Curve::Helix { sweep_rad, .. } => sweep_rad.abs(),
    };
    let Ok(prepared) = curve.prepare(0.09) else {
        return distance_sq(xyz, curve.end());
    };
    // This is a display association. Keep work bounded for multi-turn helices.
    let pieces = (sweep / std::f64::consts::FRAC_PI_8).ceil().clamp(2., 32.) as usize;
    let mut best = f64::INFINITY;
    let mut start = curve.start();
    for index in 1..=pieces {
        let Ok(end) = prepared.position(index as f64 / pieces as f64) else {
            break;
        };
        best = best.min(segment_distance_sq(xyz, start, end));
        start = end;
    }
    best
}

fn segment_distance_sq(point: Vec3, a: Vec3, b: Vec3) -> f64 {
    let delta: Vec3 = std::array::from_fn(|i| b[i] - a[i]);
    let length_sq = distance_sq(a, b);
    if length_sq == 0. {
        return distance_sq(point, a);
    }
    let fraction =
        ((0..3).map(|i| (point[i] - a[i]) * delta[i]).sum::<f64>() / length_sq).clamp(0., 1.);
    distance_sq(point, std::array::from_fn(|i| a[i] + fraction * delta[i]))
}

fn distance_sq(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

// Keep individual findings in the session for acceptance and publish one
// summary row per matching left-stock group. Its witnesses stay addressable
// by their individual finding IDs in problemGroups.
pub(crate) fn verification_response(report: &Value) -> Value {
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
            if let Some(source) = problem.get("source") {
                location["source"] = source.clone();
            }
            location
        }).collect();
        let accepted = members.iter().all(|problem| problem["accepted"] == true);
        let mut group = json!({
            "id":first["id"], "setup":first["setup"], "kind":first["kind"], "severity":first["severity"],
            "text":first["text"], "count":members.len(), "locations":locations, "accepted":accepted,
        });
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
    json!({
        "rev":report["rev"], "current":report["current"], "pct":report["pct"], "deviationMesh":report["deviationMesh"],
        "deviationTolerance":report["deviationTolerance"],
        "problems":summaries, "problemGroups":groups, "leftoverCount":leftover_count(problems),
    })
}

#[cfg(test)]
mod stock_scope_tests {
    use super::*;
    use chipwise_kinematics::{IDENTITY, Xyz};
    use chipwise_sim::{
        part::PartMesh,
        stock::{Settings, StockShape, simulate},
    };
    use std::sync::atomic::AtomicBool;

    #[test]
    fn side_open_undercut_adds_review_with_unchanged_top_height() {
        // A C-section with a side opening at X >= 2 and 1 < Z < 3.
        let section = [
            [0., 0.],
            [4., 0.],
            [4., 1.],
            [2., 1.],
            [2., 3.],
            [4., 3.],
            [4., 4.],
            [0., 4.],
        ];
        let vertices = [0., 4.]
            .into_iter()
            .flat_map(|y| section.into_iter().map(move |[x, z]| [x, y, z]))
            .collect();
        let cap = [
            [0, 1, 2],
            [0, 2, 3],
            [0, 3, 4],
            [0, 4, 7],
            [4, 5, 6],
            [4, 6, 7],
        ];
        let mut triangles = cap.to_vec();
        triangles.extend(cap.map(|[a, b, c]| [a + 8, c + 8, b + 8]));
        for a in 0..8 {
            let b = (a + 1) % 8;
            triangles.extend([[a, b + 8, b], [a, a + 8, b + 8]]);
        }
        let part = PartMesh::new(vertices, triangles).unwrap();
        let stock = simulate(
            &Xyz::new(IDENTITY).unwrap(),
            &[],
            StockShape::Box {
                min: [0.; 3],
                max: [4.; 3],
            },
            &[],
            Some(&part),
            Settings {
                spacing: Some(0.25),
                ..Settings::default()
            },
        )
        .unwrap();
        assert_eq!(stock.top_z([2.5, 2.]), Some(4.));
        let scope = StockReviewScope::from_evidence(&json!({
            "keepouts":[{"min":[3.,0.,1.],"max":[4.,4.,3.]}],
            "grid":{"origin":[0.,0.],"dimensions":[1,1],"pitch":[4.,4.],
                "residual":{"0":[3.5,4.]},"opposing":{}},
        }))
        .unwrap();
        let cancel = AtomicBool::new(false);
        let axial = Some(AxialReview {
            has_opposed_program: false,
            tolerance: 0.1,
            mesh_deflection: 0.,
        });
        let review = review_leftover(&stock, &scope, axial, &cancel).unwrap();
        assert_eq!(review.regions.len(), 1);
        let region = &review.regions[0];
        assert_eq!(region.min, [2., 0., 1.]);
        assert_eq!(region.max, [3., 4., 3.]);
        let finding = supplemental_leftover(region, 12., true);
        assert_eq!(finding["kind"], "left");
        assert_eq!(finding["depth"].as_f64(), Some(review.max_mm));
        assert_eq!(
            review_leftover(&stock, &scope, axial, &cancel)
                .unwrap()
                .regions[0]
                .fingerprint,
            region.fingerprint,
        );
    }

    #[test]
    fn resolved_uncovered_excess_still_adds_a_review_with_an_axial_reference() {
        let positions = (0..8)
            .map(|i| {
                [
                    4.0 * (i & 1) as f64,
                    4.0 * ((i >> 1) & 1) as f64,
                    3.0 * ((i >> 2) & 1) as f64,
                ]
            })
            .collect();
        let faces = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ];
        let part = PartMesh::new(positions, faces).unwrap();
        let stock = simulate(
            &Xyz::new(IDENTITY).unwrap(),
            &[],
            StockShape::Box {
                min: [0.; 3],
                max: [4.; 3],
            },
            &[],
            Some(&part),
            Settings {
                spacing: Some(0.25),
                ..Settings::default()
            },
        )
        .unwrap();
        let residual: BTreeMap<_, _> = (0..16)
            .flat_map(|y| (0..8).map(move |x| (x + y * 16, [3., 4.])))
            .collect();
        let scope = StockReviewScope::from_evidence(&json!({
            "grid":{"origin":[0.,0.],"dimensions":[16,16],"pitch":[0.25,0.25],
                "residual":residual,"opposing":{},"upper_mm":vec![4.; 256]},
        }))
        .unwrap();
        let axial = Some(AxialReview {
            has_opposed_program: false,
            tolerance: 0.1,
            mesh_deflection: 0.,
        });
        let review = review_leftover(&stock, &scope, axial, &AtomicBool::new(false)).unwrap();
        assert_eq!(review.regions.len(), 1);
        assert_eq!(review.regions[0].min, [2.25, 0., 3.]);
        assert_eq!(review.regions[0].max, [4., 4., 4.]);
        assert_eq!(review.regions[0].volume_mm3, 7.);
        assert_eq!(review.max_mm, 0.875);
    }
}
