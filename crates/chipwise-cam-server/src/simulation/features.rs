//! The features of the part the job did not machine, as rows of the
//! problem list: one warning for each kind of feature, with the features'
//! faces so the workbench can show them on the part.
//!
//! Stock left on a face is not reported (Gardner, 2026-12-10): the stock
//! view shows it, and it may be meant. A feature no cutter reached is
//! ([chipwise_finding::code::FEATURE_NOT_CUT]), and it leaves the job
//! incomplete.

use std::collections::BTreeMap;

use chipwise_cam::Part;
use chipwise_finding::Finding;
use serde_json::{Value, json};

use crate::geometry;

/// The recognised feature's faces, or the one face looked at when the
/// feature is a face of no recognised one.
fn faces(part: &Part, finding: &Finding) -> (Option<String>, Vec<usize>) {
    let id = finding
        .fingerprint
        .as_deref()
        .and_then(|print| print.strip_prefix("feature:"));
    let recognised = id
        .and_then(|id| geometry::machining_features(part).find(|(feature, _)| feature["id"] == id));
    match recognised {
        Some((feature, _)) => (
            id.map(str::to_owned),
            feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|face| usize::try_from(face.as_u64()?).ok())
                .collect(),
        ),
        None => (None, finding.face.into_iter().collect()),
    }
}

/// The rows for the replay's unmachined features. Features of one kind are
/// one row: "4 holes are not machined".
pub(super) fn rows(part: &Part, findings: &[&Finding]) -> Vec<Value> {
    let mut groups = BTreeMap::<&str, Vec<&Finding>>::new();
    for finding in findings {
        groups
            .entry(finding.detail.as_deref().unwrap_or("Feature"))
            .or_default()
            .push(finding);
    }
    groups
        .into_iter()
        .map(|(name, found)| {
            let mut features = Vec::new();
            let mut all = Vec::new();
            for finding in &found {
                let (feature, faces) = faces(part, finding);
                features.extend(feature);
                all.extend(faces);
            }
            all.sort_unstable();
            all.dedup();
            let mut row = super::issue(found[0]);
            row["message"] = json!(match found.len() {
                1 => format!("{name} is not machined"),
                count => format!("{count} {}s are not machined", name.to_lowercase()),
            });
            row["source"] = json!("features");
            row["what"] = json!("");
            row["features"] = json!(features);
            row["feature"] = row["features"][0].clone();
            row["faces"] = json!(
                all.iter()
                    .map(|face| geometry::face_id(*face))
                    .collect::<Vec<_>>()
            );
            row["count"] = json!(found.len());
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Class, Frame, Severity, code};

    use super::*;

    #[test]
    fn features_of_one_kind_are_one_warning_with_their_faces() {
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: serde_json::from_value(json!({"min":[0, 0, 0], "max":[1, 1, 1]})).unwrap(),
            analysis: json!({
            "faces":[{"id":1,"kind":"cylinder"},{"id":2,"kind":"plane"},{"id":3,"kind":"cylinder"}],
            "features":[
                {"id":"holes:1.2","family":"holes","faces":[1, 2],"record":{"diameter":3.4}},
                {"id":"holes:3","family":"holes","faces":[3],"record":{"diameter":3.4}},
            ]}),
            mesh: json!({}),
        };
        let found = |feature: &str, name: &str, face: usize| Finding {
            setup: Some("top".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [face as f64, 0.0, 0.0],
            }),
            face: Some(face),
            detail: Some(name.into()),
            fingerprint: Some(format!("feature:{feature}")),
            ..Finding::new(code::FEATURE_NOT_CUT, Class::Skipped, Severity::Warning)
        };
        let (a, b) = (found("holes:1.2", "Hole", 2), found("holes:3", "Hole", 3));
        let face = found("face:7", "Face", 7);
        let rows = rows(&part, &[&a, &b, &face]);
        let [face, holes] = rows.as_slice() else {
            panic!("{rows:?}");
        };
        assert_eq!(holes["message"], "2 holes are not machined");
        assert_eq!(holes["kind"], "left");
        assert_eq!(holes["severity"], "warning");
        assert_eq!(holes["faces"], json!(["face-1", "face-2", "face-3"]));
        assert_eq!(holes["features"], json!(["holes:1.2", "holes:3"]));
        assert_eq!(holes["xyz"], json!([2.0, 0.0, 0.0]));
        assert_eq!(face["message"], "Face is not machined");
        assert_eq!(face["faces"], json!(["face-7"]));
        assert_eq!(face["features"], json!([]));
    }
}
