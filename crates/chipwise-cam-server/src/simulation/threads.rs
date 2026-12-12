//! The holes whose thread the job did not cut, as rows of the problem
//! list: one note for each thread size, with the holes' faces so the
//! workbench can show them on the part.
//!
//! This is the only thing the replay's final stock is listed for
//! ([chipwise_finding::code::THREAD_NOT_CUT]): nothing else shows a missing
//! thread. Stock left on the part's faces is not reported (Gardner,
//! 2026-12-10): the stock view shows it, and it may be meant.

use std::collections::BTreeMap;

use chipwise_cam::Part;
use chipwise_finding::Finding;
use serde_json::{Value, json};

use crate::geometry;

/// The recognised feature that has a face.
fn feature(part: &Part, face: usize) -> Option<&str> {
    geometry::machining_features(part)
        .find(|(feature, _)| {
            feature["faces"]
                .as_array()
                .is_some_and(|faces| faces.iter().any(|id| id.as_u64() == Some(face as u64)))
        })
        .and_then(|(feature, _)| feature["id"].as_str())
}

/// The rows for the replay's unthreaded holes. Holes of one thread are one
/// row: "3 M5×0.8 holes are not threaded".
pub(super) fn rows(part: &Part, findings: &[&Finding]) -> Vec<Value> {
    let mut groups = BTreeMap::<&str, Vec<&Finding>>::new();
    for finding in findings {
        groups
            .entry(finding.detail.as_deref().unwrap_or("Threaded"))
            .or_default()
            .push(finding);
    }
    groups
        .into_iter()
        .map(|(thread, holes)| {
            let mut faces: Vec<_> = holes.iter().filter_map(|hole| hole.face).collect();
            faces.sort_unstable();
            let mut row = super::issue(holes[0]);
            if holes.len() > 1 {
                // Review the entire set of holes, regardless of their order in replay.
                let mut members: Vec<_> = holes.iter().map(|hole| hole.id()).collect();
                members.sort_unstable();
                members.dedup();
                if members.len() > 1 {
                    let group = Finding {
                        op: None,
                        fingerprint: Some(format!("thread-group:{}", members.join(","))),
                        ..(*holes[0]).clone()
                    };
                    row["finding"] = json!(group.id());
                }
            }
            row["message"] = json!(match holes.len() {
                1 => format!("{thread} hole is not threaded"),
                count => format!("{count} {thread} holes are not threaded"),
            });
            row["source"] = json!("threads");
            row["what"] = json!("");
            row["features"] = json!(
                faces
                    .iter()
                    .filter_map(|face| feature(part, *face))
                    .collect::<Vec<_>>()
            );
            row["feature"] = row["features"][0].clone();
            row["faces"] = json!(
                faces
                    .iter()
                    .map(|face| geometry::face_id(*face))
                    .collect::<Vec<_>>()
            );
            row["count"] = json!(holes.len());
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Class, Frame, Severity, code};

    use super::*;

    #[test]
    fn holes_of_one_thread_are_one_note_with_their_faces() {
        let part = Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: serde_json::from_value(json!({"min":[0, 0, 0], "max":[1, 1, 1]})).unwrap(),
            analysis: json!({
            "faces":[{"id":1,"kind":"cylinder"},{"id":2,"kind":"cylinder"}],
            "features":[
                {"id":"holes:1","family":"holes","faces":[1],"record":{"diameter":4.2}},
                {"id":"holes:2","family":"holes","faces":[2],"record":{"diameter":4.2}},
            ]}),
            mesh: json!({}),
        };
        let thread = |face: usize| Finding {
            setup: Some("top".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [face as f64, 0.0, 0.0],
            }),
            face: Some(face),
            detail: Some("M5×0.8".into()),
            fingerprint: Some(format!("thread:{face}")),
            ..Finding::new(code::THREAD_NOT_CUT, Class::Skipped, Severity::Note)
        };
        let (a, b) = (thread(2), thread(1));
        let rows = rows(&part, &[&a, &b]);
        let [row] = rows.as_slice() else {
            panic!("{rows:?}");
        };
        assert_eq!(row["message"], "2 M5×0.8 holes are not threaded");
        assert_eq!(row["kind"], "left");
        assert_eq!(row["severity"], "note");
        assert_eq!(row["faces"], json!(["face-1", "face-2"]));
        assert_eq!(row["features"], json!(["holes:1", "holes:2"]));
        assert_eq!(row["xyz"], json!([2.0, 0.0, 0.0]));
        let alternate_order = super::rows(&part, &[&b, &a]);
        assert_eq!(row["finding"], alternate_order[0]["finding"]);
        let other_hole = thread(3);
        let changed = super::rows(&part, &[&a, &other_hole]);
        assert_ne!(row["finding"], changed[0]["finding"]);
        let one = super::rows(&part, &[&a]);
        assert_eq!(one[0]["message"], "M5×0.8 hole is not threaded");
        assert_eq!(one[0]["finding"], a.id());
        assert_ne!(row["finding"], one[0]["finding"]);
    }
}
