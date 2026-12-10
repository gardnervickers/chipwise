//! Platform-tolerant capture goldens. libm and fused multiply-add differences
//! between targets (x86_64, aarch64) move computed floats in their last bits,
//! so captures never hash raw floats:
//! - a small result is stored as its values and compared within a tolerance;
//! - a large result is stored as a summary: a SHA-256 of its structure with
//!   every float removed, plus the float count, sum, absolute sum, extremes
//!   and first values, compared within a looser geometric tolerance.
//!
//! The golden holds one row per line, sorted by case name, with no header, and
//! rows are matched to it by case name. Branches that add or change different
//! cases then merge line by line (the files use git's union merge driver),
//! and the merged file is the golden either branch would regenerate.

use std::{collections::BTreeMap, fs, path::Path};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Results whose JSON is at most this long are stored as values.
const INLINE_LIMIT: usize = 400;
/// Scalars (feeds, speeds, loads, heights): relative 1e-9.
const VALUE_TOLERANCE: Tolerance = Tolerance {
    absolute: 1e-9,
    relative: 1e-9,
};
/// Geometry summaries (sums over many coordinates in mm): 1e-6 mm or relative.
const SUMMARY_TOLERANCE: Tolerance = Tolerance {
    absolute: 1e-6,
    relative: 1e-6,
};
const SAMPLE_COUNT: usize = 4;

#[derive(Clone, Copy)]
struct Tolerance {
    absolute: f64,
    relative: f64,
}

impl Tolerance {
    fn accepts(self, expected: f64, actual: f64) -> bool {
        expected == actual
            || (expected - actual).abs()
                <= self.absolute + self.relative * expected.abs().max(actual.abs())
    }
}

/// The value itself when small, otherwise its summary.
pub fn record(value: &Value) -> Value {
    if value.to_string().len() <= INLINE_LIMIT {
        json!({"value": value})
    } else {
        json!({"summary": summary(value)})
    }
}

fn summary(value: &Value) -> Value {
    let mut collected = Collected::default();
    let skeleton = skeleton(value, &mut collected);
    let floats = &collected.floats;
    let sum: f64 = floats.iter().sum();
    let absolute: f64 = floats.iter().map(|value| value.abs()).sum();
    let extreme = |pick: fn(f64, f64) -> f64| floats.iter().copied().reduce(pick);
    let mut summary = json!({
        "structureSha256": format!("{:x}", Sha256::digest(canonical_text(&skeleton))),
        "floats": floats.len(),
        "sum": sum,
        "absSum": absolute,
        "min": extreme(f64::min),
        "max": extreme(f64::max),
        "first": floats.iter().take(SAMPLE_COUNT).collect::<Vec<_>>(),
    });
    if !collected.meshes.is_empty() {
        summary["meshes"] = json!(collected.meshes);
    }
    summary
}

#[derive(Default)]
struct Collected {
    floats: Vec<f64>,
    meshes: Vec<Value>,
}

/// The value with every float replaced by a marker; integers, strings and
/// layout stay, so the hash covers counts and topology but no coordinates.
/// A triangle mesh is summarized apart from the other floats, because the
/// mesher places some curved-face vertices and triangles differently on each
/// platform: the summary keeps its vertex count, bounds and each face's area,
/// and the skeleton keeps only its face count.
fn skeleton(value: &Value, collected: &mut Collected) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => {
            collected.floats.push(number.as_f64().unwrap());
            json!("#f")
        }
        Value::String(text) => json!(text_skeleton(text, &mut collected.floats)),
        Value::Array(items) => items.iter().map(|item| skeleton(item, collected)).collect(),
        Value::Object(map) => {
            let mesh = ["positions", "indices", "face_ranges"]
                .iter()
                .all(|key| map.contains_key(*key));
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                if mesh && ["positions", "indices", "face_ranges"].contains(&key.as_str()) {
                    continue;
                }
                out.insert(key.clone(), skeleton(item, collected));
            }
            if mesh {
                let areas = face_areas(map);
                out.insert("meshFaces".into(), json!(areas.len()));
                collected
                    .meshes
                    .push(mesh_summary(&map["positions"], areas));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

fn mesh_summary(positions: &Value, face_areas: Vec<f64>) -> Value {
    let coordinates: Vec<f64> = positions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let bound = |pick: fn(f64, f64) -> f64| {
        (0..3)
            .map(|axis| {
                coordinates
                    .iter()
                    .skip(axis)
                    .step_by(3)
                    .copied()
                    .reduce(pick)
            })
            .collect::<Vec<_>>()
    };
    json!({
        "vertices": coordinates.len() / 3,
        "min": bound(f64::min),
        "max": bound(f64::max),
        "faceAreas": face_areas,
    })
}

/// The area of each mesh face, from `face_ranges` of `[first, count]`
/// triangles (or index entries, when the counts add up to the index count).
fn face_areas(mesh: &serde_json::Map<String, Value>) -> Vec<f64> {
    let numbers = |key: &str| -> Vec<f64> {
        mesh[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .collect()
    };
    let positions = numbers("positions");
    let indices: Vec<usize> = numbers("indices").into_iter().map(|i| i as usize).collect();
    let ranges: Vec<(usize, usize)> = mesh["face_ranges"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|range| {
            let at = |i: usize| range[i].as_u64().unwrap_or(0) as usize;
            (at(0), at(1))
        })
        .collect();
    let total: usize = ranges.iter().map(|(_, count)| count).sum();
    let scale = if total == indices.len() { 1 } else { 3 };
    let point = |i: usize| [positions[3 * i], positions[3 * i + 1], positions[3 * i + 2]];
    ranges
        .iter()
        .map(|&(first, count)| {
            (first * scale..(first + count) * scale)
                .step_by(3)
                .filter_map(|at| indices.get(at..at + 3))
                .map(|corners| {
                    let [a, b, c] = [point(corners[0]), point(corners[1]), point(corners[2])];
                    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                    let n = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.
                })
                .sum()
        })
        .collect()
}

/// JSON text with object keys sorted, independent of insertion order
/// (serde_json may preserve it through feature unification).
fn canonical_text(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_text)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            let fields = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        Value::from(key.as_str()),
                        canonical_text(&map[key])
                    )
                })
                .collect::<Vec<_>>();
            format!("{{{}}}", fields.join(","))
        }
        _ => value.to_string(),
    }
}

fn text_skeleton(text: &str, floats: &mut Vec<f64>) -> String {
    tokens(text)
        .into_iter()
        .map(|token| match token {
            Token::Text(text) => text.to_owned(),
            Token::Decimal(value) => {
                floats.push(value);
                "#f".into()
            }
        })
        .collect()
}

enum Token<'a> {
    Text(&'a str),
    Decimal(f64),
}

/// Splits text into plain runs and decimal numbers, so a message such as
/// "at Z -2.0000000001 mm" compares numerically. Only a whole word that is a
/// number with a fraction counts; identifiers such as "pockets:22.25.26.29"
/// or "v1.2" stay text.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || b"._:-+".contains(&byte);
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let (mut plain, mut index) = (0, 0);
    while index < bytes.len() {
        if !word(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && word(bytes[index]) {
            index += 1;
        }
        // A sentence may end right after a number.
        let end = if bytes[index - 1] == b'.' {
            index - 1
        } else {
            index
        };
        let candidate = &text[start..end];
        if candidate.contains('.')
            && candidate.bytes().any(|byte| byte.is_ascii_digit())
            && let Ok(value) = candidate.parse::<f64>()
        {
            if plain < start {
                tokens.push(Token::Text(&text[plain..start]));
            }
            tokens.push(Token::Decimal(value));
            plain = end;
        }
    }
    if plain < bytes.len() {
        tokens.push(Token::Text(&text[plain..]));
    }
    tokens
}

/// Differences between a golden row and a captured row, one line each.
fn differences(
    path: &str,
    expected: &Value,
    actual: &Value,
    tolerance: Tolerance,
    out: &mut Vec<String>,
) {
    match (expected, actual) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if !tolerance.accepts(a, b) {
                out.push(format!("{path}: expected {a}, actual {b}"));
            }
        }
        (Value::String(a), Value::String(b)) => {
            let (left, right) = (tokens(a), tokens(b));
            let same = left.len() == right.len()
                && left.iter().zip(&right).all(|pair| match pair {
                    (Token::Text(a), Token::Text(b)) => a == b,
                    (Token::Decimal(a), Token::Decimal(b)) => tolerance.accepts(*a, *b),
                    _ => false,
                });
            if !same {
                out.push(format!("{path}: expected {a:?}, actual {b:?}"));
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{path}[{index}]"), a, b, tolerance, out);
            }
        }
        (Value::Object(a), Value::Object(b))
            if a.len() == b.len() && a.keys().all(|key| b.contains_key(key)) =>
        {
            for (key, a) in a {
                let tolerance = if key == "summary" {
                    SUMMARY_TOLERANCE
                } else {
                    tolerance
                };
                differences(&format!("{path}.{key}"), a, &b[key], tolerance, out);
            }
        }
        _ if expected == actual => {}
        _ => out.push(format!("{path}: expected {expected}, actual {actual}")),
    }
}

/// Writes the rows with UPDATE_GOLDEN=1; otherwise compares them with the
/// golden at `path` row by row, by case name, within the tolerances above.
/// Rows in `known_cross_platform` skip only their summaries' `sum` and
/// `absSum`; every other field is still compared.
pub fn check_golden(path: &Path, what: &str, rows: &[Value], known_cross_platform: &[&str]) {
    for name in known_cross_platform {
        assert!(
            rows.iter().any(|row| row["case"] == *name),
            "known cross-platform case {name} no longer exists; remove it from the list"
        );
    }
    let mut actual = BTreeMap::new();
    for row in rows {
        let case = row["case"].as_str().expect("every row names its case");
        assert!(
            actual.insert(case, row).is_none(),
            "{what} case {case} is captured twice"
        );
    }
    let text: String = actual.values().map(|row| format!("{row}\n")).collect();
    println!("Captured {} {what} cases", rows.len());
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        fs::write(path, &text).unwrap();
    }
    let mut out = Vec::new();
    let mut expected = BTreeMap::new();
    for line in fs::read_to_string(path).unwrap().lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let case = row["case"].as_str().unwrap_or("?").to_owned();
        if expected.insert(case.clone(), row).is_some() {
            out.push(format!("{case}: in the golden twice"));
        }
    }
    for (case, expected) in &expected {
        let Some(actual) = actual.get(case.as_str()) else {
            out.push(format!("{case}: no longer captured"));
            continue;
        };
        let mut found = Vec::new();
        differences(case, expected, actual, VALUE_TOLERANCE, &mut found);
        if known_cross_platform.contains(&case.as_str()) {
            found.retain(|line| {
                let field = line.split(": expected").next().unwrap_or_default();
                !(field.ends_with(".summary.sum") || field.ends_with(".summary.absSum"))
            });
        }
        out.extend(found);
    }
    out.extend(
        actual
            .keys()
            .filter(|case| !expected.contains_key(**case))
            .map(|case| format!("{case}: new case")),
    );
    assert!(
        out.is_empty(),
        "{what} differs from {} in {} places (regenerate with UPDATE_GOLDEN=1 to inspect):\n{}",
        path.display(),
        out.len(),
        out.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn tolerant_comparison() {
    let near = |a: Value, b: Value| {
        let mut out = Vec::new();
        differences("case", &a, &b, VALUE_TOLERANCE, &mut out);
        out
    };
    assert!(near(json!({"v": 0.1 + 0.2}), json!({"v": 0.3})).is_empty());
    assert!(near(json!({"v": -0.0}), json!({"v": 0.0})).is_empty());
    assert!(near(json!("at Z -2.0000000000001 mm"), json!("at Z -2.0 mm")).is_empty());
    assert_eq!(
        near(json!({"v": 1.0}), json!({"v": 1.001})),
        ["case.v: expected 1, actual 1.001"]
    );
    assert_eq!(near(json!("edge-12"), json!("edge-13")).len(), 1);
    // Identifiers with dots stay text; whole-word decimals compare as numbers.
    assert_eq!(
        near(json!("pockets:22.25.26"), json!("pockets:22.25.27")).len(),
        1
    );
    assert!(
        near(
            json!("Ends 1.5000000000001 mm short."),
            json!("Ends 1.5 mm short.")
        )
        .is_empty()
    );
    assert_eq!(near(json!({"n": 3}), json!({"n": 4})).len(), 1);
    let large = |offset: f64| {
        record(&json!(
            (0..100)
                .map(|i| [f64::from(i) * 1.1 + offset, 7.0])
                .collect::<Vec<_>>()
        ))
    };
    assert!(large(0.0)["summary"].is_object());
    assert!(near(large(0.0), large(1e-12)).is_empty());
    assert!(!near(large(0.0), large(1e-3)).is_empty());
}

#[test]
fn summaries_ignore_key_order_and_triangulation() {
    let mesh = |indices: Value, ranges: Value| {
        let mut value = serde_json::Map::new();
        value.insert("face_ranges".into(), ranges);
        value.insert("indices".into(), indices);
        value.insert("label".into(), json!("square"));
        value.insert(
            "positions".into(),
            json!([
                0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.5, 0.5, 0.0
            ]),
        );
        Value::Object(value)
    };
    // The same unit square as two or four triangles, with keys inserted in
    // a different order.
    let two = mesh(json!([0, 1, 2, 0, 2, 3]), json!([[0, 2]]));
    let mut four = serde_json::Map::new();
    for key in ["positions", "label", "indices", "face_ranges"] {
        let value = match key {
            "indices" => json!([0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]),
            "face_ranges" => json!([[0, 4]]),
            _ => two[key].clone(),
        };
        four.insert(key.into(), value);
    }
    let [two, four] = [summary(&two), summary(&Value::Object(four))];
    assert_eq!(two["structureSha256"], four["structureSha256"]);
    assert_eq!(two["floats"], 0);
    assert_eq!(
        two["meshes"],
        json!([{"vertices": 5, "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0], "faceAreas": [1.0]}])
    );
    assert_eq!(four["meshes"], two["meshes"]);
}
