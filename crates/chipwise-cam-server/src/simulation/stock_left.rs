//! The faces the job leaves with stock, as rows of the problem list: one
//! note for each kind of feature, naming it, with its faces so the
//! workbench can show them on the part. A note, not a warning: the stock
//! may be meant, so it is shown and the job still reads ready.
//!
//! The replay judges this once, on the stock the job's last program leaves
//! ([chipwise_finding::code::STOCK_ON_FACE]). Nothing else decides whether
//! the part is finished.

use std::collections::BTreeMap;

use chipwise_cam::Part;
use chipwise_finding::{Finding, code};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::geometry;

/// What a face is part of, as a machinist names it: the recognised feature
/// that has the face, or failing one the face by its shape.
struct Named {
    /// The feature's id, or the face's.
    id: String,
    /// In the singular, starting a sentence.
    name: String,
    /// For a hole, its radius: stock that deep fills it.
    radius: Option<f64>,
}

fn named(part: &Part, up: [f64; 3], face: usize) -> Named {
    let feature = geometry::machining_features(part).find(|(feature, _)| {
        feature["faces"]
            .as_array()
            .is_some_and(|faces| faces.iter().any(|id| id.as_u64() == Some(face as u64)))
    });
    if let Some((feature, kind)) = feature {
        let diameter = feature["record"]["diameter"].as_f64();
        let name = match (kind, diameter) {
            ("hole", Some(diameter)) => format!("Ø{} hole", millimetres(diameter)),
            _ => feature["description"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map_or_else(|| capitalised(&kind.replace('_', " ")), str::to_owned),
        };
        return Named {
            id: feature["id"].as_str().unwrap_or_default().to_owned(),
            name,
            radius: diameter.filter(|_| kind == "hole").map(|d| d / 2.0),
        };
    }
    let record = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|record| record["id"].as_u64() == Some(face as u64));
    let shape = record.and_then(|record| record["kind"].as_str());
    // A flat face is named by how it lies in the first setup.
    let rise = record
        .and_then(|record| <[f64; 3]>::deserialize(&record["direction"]).ok())
        .map(|normal| (0..3).map(|i| normal[i] * up[i]).sum::<f64>());
    Named {
        id: geometry::face_id(face),
        name: match (shape, rise) {
            (Some("plane"), Some(rise)) if rise < -0.999 => "Bottom face",
            (Some("plane"), Some(rise)) if rise.abs() < 0.001 => "Wall",
            (Some("plane"), _) => "Flat face",
            (Some("cylinder"), _) => "Round face",
            _ => "Curved face",
        }
        .into(),
        radius: None,
    }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// A name in the plural, inside a sentence.
fn plural(name: &str) -> String {
    let mut letters = name.chars();
    let name: String = match letters.next() {
        // "Flat face" reads "flat faces"; "Ø5 hole" and "R2 fillet" keep
        // their sign.
        Some(first) if name.chars().nth(1).is_some_and(char::is_lowercase) => {
            first.to_lowercase().chain(letters).collect()
        }
        _ => name.to_owned(),
    };
    if name.ends_with('s') {
        format!("{name}es")
    } else {
        format!("{name}s")
    }
}

fn millimetres(value: f64) -> String {
    format!("{}", (value * 100.0).round() / 100.0)
}

/// The rows for the replay's stock-on-face findings, the thickest first.
/// Features of one name are one row: "4 Ø6.8 holes keep up to 1 mm of
/// stock". `up` is the first setup's tool axis in the model frame.
pub(super) fn rows(part: &Part, up: [f64; 3], findings: &[&Finding]) -> Vec<Value> {
    struct Group<'a> {
        named: Named,
        features: Vec<String>,
        faces: Vec<usize>,
        deepest: &'a Finding,
        ops: Vec<Option<&'a str>>,
    }
    let mut groups = BTreeMap::<String, Group>::new();
    for finding in findings {
        let Some(face) = finding.face else {
            continue;
        };
        let mut named = named(part, up, face);
        // A thread that was not cut is named by the thread.
        let unthreaded = finding.code == code::THREAD_NOT_CUT;
        if unthreaded {
            named.name = format!("{} hole", finding.detail.as_deref().unwrap_or("Threaded"));
            named.radius = None;
        }
        let id = named.id.clone();
        let group = groups.entry(named.name.clone()).or_insert(Group {
            named,
            features: Vec::new(),
            faces: Vec::new(),
            deepest: finding,
            ops: Vec::new(),
        });
        if !group.features.contains(&id) {
            group.features.push(id);
        }
        group.faces.push(face);
        group.ops.push(finding.op.as_deref());
        if finding.observed > group.deepest.observed {
            group.deepest = finding;
        }
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|a, b| {
        let depth = |group: &Group| group.deepest.observed.unwrap_or(0.0);
        depth(b).total_cmp(&depth(a))
    });
    groups
        .into_iter()
        .map(|mut group| {
            let depth = group.deepest.observed.unwrap_or(0.0);
            let count = group.features.len();
            let name = &group.named.name;
            // Stock as deep as a hole's radius fills the hole.
            let filled = group
                .named
                .radius
                .is_some_and(|radius| depth >= 0.8 * radius);
            let unthreaded = group.deepest.code == code::THREAD_NOT_CUT;
            let message = match (count, filled) {
                (1, _) if unthreaded => format!("{name} is not threaded"),
                (_, _) if unthreaded => format!("{count} {} are not threaded", plural(name)),
                (1, true) => format!("{name} is not machined"),
                (_, true) => format!("{count} {} are not machined", plural(name)),
                (1, false) => format!("{name} keeps {} mm of stock", millimetres(depth)),
                (_, false) => format!(
                    "{count} {} keep up to {} mm of stock",
                    plural(name),
                    millimetres(depth)
                ),
            };
            group.faces.sort_unstable();
            // The toolpath to open, when one finishing toolpath owns them all.
            let op = group.ops[0].filter(|op| group.ops.iter().all(|other| other == &Some(*op)));
            let mut row = super::issue(group.deepest);
            row["message"] = json!(message);
            row["source"] = json!("stockLeft");
            row["what"] = json!("");
            row["op"] = json!(op);
            row["feature"] = json!(group.features[0]);
            row["features"] = json!(group.features);
            row["faces"] = json!(
                group
                    .faces
                    .iter()
                    .map(|face| geometry::face_id(*face))
                    .collect::<Vec<_>>()
            );
            row["count"] = json!(count);
            row
        })
        .collect()
}

/// One note for the faces too small for the replay to judge
/// ([chipwise_finding::code::FACE_UNRESOLVED]), with those faces.
pub(super) fn unresolved(findings: &[&Finding]) -> Option<Value> {
    let first = findings.first()?;
    let mut faces: Vec<_> = findings.iter().filter_map(|finding| finding.face).collect();
    faces.sort_unstable();
    let least = millimetres(first.limit.unwrap_or(0.0));
    let mut row = super::issue(first);
    row["message"] = json!(match faces.len() {
        1 => format!("1 face is too small to check for stock left (under {least} mm²)"),
        count => format!("{count} faces are too small to check for stock left (under {least} mm²)"),
    });
    row["source"] = json!("stockUnresolved");
    row["faces"] = json!(
        faces
            .iter()
            .map(|face| geometry::face_id(*face))
            .collect::<Vec<_>>()
    );
    row["count"] = json!(faces.len());
    Some(row)
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Class, Frame, Severity, code};

    use super::*;

    fn part() -> Part {
        Part {
            chamfer_surface: None,
            sha256: String::new(),
            bbox: serde_json::from_value(json!({"min":[0, 0, 0], "max":[1, 1, 1]})).unwrap(),
            analysis: json!({
            "faces":[{"id":0,"kind":"plane","direction":[0, 0, 1]},{"id":1,"kind":"cylinder"},
                {"id":2,"kind":"cylinder"},{"id":3,"kind":"cylinder"},{"id":4,"kind":"plane"},
                {"id":5,"kind":"plane","direction":[0, 0, -1]},{"id":6,"kind":"plane","direction":[1, 0, 0]},
                {"id":7,"kind":"plane","direction":[0, -1, 0]}],
            "features":[
                {"id":"holes:1","family":"holes","faces":[1],"record":{"diameter":5.0}},
                {"id":"holes:2","family":"holes","faces":[2, 4],"record":{"diameter":5.0}},
                {"id":"fillets:3","family":"fillets","faces":[3],"description":"R2 concave fillet","record":{}},
            ]}),
            mesh: json!({}),
        }
    }

    fn on(face: usize, thickness: f64, op: Option<&str>) -> Finding {
        Finding {
            setup: Some("top".into()),
            op: op.map(str::to_owned),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [face as f64, 0.0, 0.0],
            }),
            observed: Some(thickness),
            face: Some(face),
            fingerprint: Some(format!("face:{face}")),
            ..Finding::new(code::STOCK_ON_FACE, Class::Excess, Severity::Note)
        }
    }

    #[test]
    fn features_of_one_name_are_one_warning_that_names_them_and_their_faces() {
        let findings = [
            on(0, 0.4, Some("floor")),
            on(1, 2.5, None),
            on(2, 2.4, None),
            on(4, 1.0, None),
            on(3, 1.3, Some("blend")),
            on(5, 0.9, None),
            on(6, 2.0, None),
            on(7, 1.9, None),
        ];
        let rows = rows(
            &part(),
            [0.0, 0.0, 1.0],
            &findings.iter().collect::<Vec<_>>(),
        );
        let lines: Vec<_> = rows
            .iter()
            .map(|row| row["message"].as_str().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "2 Ø5 holes are not machined",
                "2 walls keep up to 2 mm of stock",
                "R2 concave fillet keeps 1.3 mm of stock",
                "Bottom face keeps 0.9 mm of stock",
                "Flat face keeps 0.4 mm of stock",
            ]
        );
        let holes = &rows[0];
        assert_eq!(holes["kind"], "left");
        assert_eq!(holes["severity"], "note");
        assert_eq!(holes["code"], "replay.stock_on_face");
        assert_eq!(holes["faces"], json!(["face-1", "face-2", "face-4"]));
        assert_eq!(holes["features"], json!(["holes:1", "holes:2"]));
        assert_eq!(holes["count"], 2);
        // Located at the deepest stock, and counted as left unfinished.
        assert_eq!(holes["xyz"], json!([1.0, 0.0, 0.0]));
        assert!(chipwise_cam::verification::leaves_part_unfinished(holes));
        // A row opens the finishing toolpath that owns its faces.
        assert_eq!(holes["op"], Value::Null);
        assert_eq!(rows[2]["op"], "blend");
        assert_eq!(rows[4]["op"], "floor");
        // Faces too small to judge are one note, not a warning, and are
        // not counted as left unfinished.
        let small = |face| Finding {
            face: Some(face),
            limit: Some(1.0),
            ..Finding::new(code::FACE_UNRESOLVED, Class::Inconclusive, Severity::Note)
        };
        let (a, b) = (small(8), small(9));
        let note = unresolved(&[&a, &b]).unwrap();
        assert_eq!(
            note["message"],
            "2 faces are too small to check for stock left (under 1 mm²)"
        );
        assert_eq!(note["severity"], "note");
        assert_eq!(note["faces"], json!(["face-8", "face-9"]));
        assert!(!chipwise_cam::verification::leaves_part_unfinished(&note));
        assert_eq!(unresolved(&[]), None);
        // Threads that were not cut are one row named by the thread.
        let thread = |face| Finding {
            face: Some(face),
            detail: Some("M5×0.8".into()),
            ..Finding::new(code::THREAD_NOT_CUT, Class::Skipped, Severity::Note)
        };
        let (a, b) = (thread(1), thread(2));
        let threads = super::rows(&part(), [0.0, 0.0, 1.0], &[&a, &b]);
        assert_eq!(threads[0]["message"], "2 M5×0.8 holes are not threaded");
        assert_eq!(threads[0]["kind"], "left");
        assert_eq!(threads[0]["faces"], json!(["face-1", "face-2"]));
        assert!(chipwise_cam::verification::leaves_part_unfinished(
            &threads[0]
        ));
        assert_eq!(plural("Flat face"), "flat faces");
        assert_eq!(plural("Boss"), "bosses");
    }
}
