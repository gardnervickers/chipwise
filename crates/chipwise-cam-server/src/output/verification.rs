//! Locate and group verification findings while retaining their individual IDs.

use camlib::motion::{Curve, MoveKind, Vec3};
pub(crate) use chipwise_cam::verification::{can_accept, stock_review};
use chipwise_cam::{Part, Planned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

use crate::{
    draft::Draft,
    geometry,
    presentation::{DiagnosticLabels, rounded},
};

pub(crate) fn blocks_post(problem: &Value) -> bool {
    problem["accepted"] != true && (problem["severity"] == "error" || problem["blocksPost"] == true)
}

pub fn verification(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    rev: u64,
    deviation_mesh: &str,
) -> Value {
    let simulation = chipwise_cam::simulate(planned);
    let labels = DiagnosticLabels::new(Some(draft), Some(planned));
    let features = feature_anchors(part, planned);
    let mut problems = Vec::new();
    for setup in values(&simulation["setups"]) {
        let setup_id = setup["setup"].as_str().unwrap_or_default();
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
            let named_feature = issue["feature"]
                .as_str()
                .and_then(|id| features.iter().find(|feature| feature.id == id));
            let nearest_feature = named_feature
                .map(|feature| json!({"id":feature.id,"name":feature.name}))
                .or_else(|| xyz.and_then(|xyz| nearest_feature(&features, xyz)));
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
                "setup":setup_id, "op":issue["op"], "line":issue["line"], "moveIndex":move_index,
                "xyz":xyz, "depth":issue["depth"], "text":labels.text(message),
                "what":labels.text(what), "with":target, "contactBody":issue["contact_body"],
                "contactStatus":issue["status"], "nearestFeature":nearest_feature, "nearestOp":nearest_op,
                "accepted":issue["accepted"],
            });
            for field in [
                "fix",
                "attemptedMoveIndex",
                "blocksPost",
                "stockReview",
                "residualCells",
            ] {
                if let Some(value) = issue.get(field) {
                    problem[field] = value.clone();
                }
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
            "setup":outcome["setup"], "op":outcome["id"], "text":labels.text(text),
            "accepted":false,
            "fix":{"label":"Defer this operation","patch":{"op":outcome["id"],"enabled":false}},
        }));
    }
    json!({
        "rev":rev, "current":true, "problems":problems,
        "deviationMesh":deviation_mesh,
    })
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

struct Feature<'a> {
    id: &'a str,
    name: &'a str,
    anchors: Vec<Vec3>,
}

fn feature_anchors<'a>(part: &'a Part, planned: &Planned) -> Vec<Feature<'a>> {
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
            (!anchors.is_empty()).then_some(Feature { id, name, anchors })
        })
        .collect()
}

fn nearest_feature(features: &[Feature<'_>], xyz: Vec3) -> Option<Value> {
    features
        .iter()
        .flat_map(|feature| {
            feature
                .anchors
                .iter()
                .map(move |&point| (feature, distance_sq(xyz, point)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(feature, _)| json!({"id":feature.id, "name":feature.name}))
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
            .entry((key, problem["blocksPost"] == true))
            .or_default()
            .push(problem);
    }
    let mut summaries = Vec::new();
    let mut groups = Vec::new();
    for members in by_message.into_values() {
        let first = members[0];
        let locations: Vec<_> = members.iter().map(|problem| json!({
            "problem":problem["id"], "xyz":problem["xyz"], "nearestFeature":problem["nearestFeature"],
            "nearestOp":problem["nearestOp"],
            "op":problem["op"], "line":problem["line"], "moveIndex":problem["moveIndex"],
            "attemptedMoveIndex":problem["attemptedMoveIndex"], "depth":problem["depth"],
            "accepted":problem["accepted"], "fix":problem["fix"],
        })).collect();
        let accepted = members.iter().all(|problem| problem["accepted"] == true);
        let mut group = json!({
            "id":first["id"], "setup":first["setup"], "kind":first["kind"], "severity":first["severity"],
            "text":first["text"], "count":members.len(), "locations":locations, "accepted":accepted,
        });
        if first["blocksPost"] == true {
            group["blocksPost"] = json!(true);
            group["residualCells"] = first["residualCells"].clone();
        }
        if first["kind"] == "left" {
            let mut summary = first.clone();
            summary["count"] = json!(members.len());
            summary["accepted"] = json!(accepted);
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
        "rev":report["rev"], "current":report["current"], "deviationMesh":report["deviationMesh"],
        "problems":summaries, "problemGroups":groups,
    })
}
