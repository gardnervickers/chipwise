//! Platform-tolerant capture goldens. libm and fused multiply-add differences
//! between targets (x86_64, aarch64) move computed floats in their last bits,
//! so captures never hash raw floats:
//! - a small result is stored as its values and compared within a tolerance;
//! - a large result is stored as a summary: a SHA-256 of its structure with
//!   every float removed, plus the float count, sum, absolute sum, extremes
//!   and first values, compared within a looser geometric tolerance.
//!
//! Rows keep the order the capture generates them in, which does not depend on
//! floats; each row is matched to the golden by its case name.

use std::{fs, path::Path};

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
    let mut floats = Vec::new();
    let skeleton = skeleton(value, &mut floats);
    let sum: f64 = floats.iter().sum();
    let absolute: f64 = floats.iter().map(|value| value.abs()).sum();
    let extreme = |pick: fn(f64, f64) -> f64| floats.iter().copied().reduce(pick);
    json!({
        "structureSha256": format!("{:x}", Sha256::digest(skeleton.to_string())),
        "floats": floats.len(),
        "sum": sum,
        "absSum": absolute,
        "min": extreme(f64::min),
        "max": extreme(f64::max),
        "first": floats.iter().take(SAMPLE_COUNT).collect::<Vec<_>>(),
    })
}

/// The value with every float replaced by a marker; integers, strings and
/// layout stay, so the hash covers counts and topology but no coordinates.
fn skeleton(value: &Value, floats: &mut Vec<f64>) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => {
            floats.push(number.as_f64().unwrap());
            json!("#f")
        }
        Value::String(text) => json!(text_skeleton(text, floats)),
        Value::Array(items) => items.iter().map(|item| skeleton(item, floats)).collect(),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), skeleton(item, floats)))
                .collect(),
        ),
        _ => value.clone(),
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

/// Splits text into plain runs and decimal numbers (with a fraction), so a
/// message such as "at Z -2.0000000001 mm" compares numerically.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let (mut plain, mut index) = (0, 0);
    while index < bytes.len() {
        let preceded = index > 0
            && (bytes[index - 1].is_ascii_alphanumeric()
                || bytes[index - 1] == b'.'
                || bytes[index - 1] == b'_');
        if !bytes[index].is_ascii_digit() || preceded {
            index += 1;
            continue;
        }
        let start = if index > 0 && bytes[index - 1] == b'-' {
            index - 1
        } else {
            index
        };
        let mut end = index;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end + 1 >= bytes.len() || bytes[end] != b'.' || !bytes[end + 1].is_ascii_digit() {
            index = end;
            continue;
        }
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end + 1 < bytes.len() && matches!(bytes[end], b'e' | b'E') {
            let digits = end + 1 + usize::from(matches!(bytes[end + 1], b'-' | b'+'));
            if bytes.get(digits).is_some_and(u8::is_ascii_digit) {
                end = digits;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
            }
        }
        if plain < start {
            tokens.push(Token::Text(&text[plain..start]));
        }
        tokens.push(Token::Decimal(text[start..end].parse().unwrap()));
        (plain, index) = (end, end);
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
        (Value::Object(a), Value::Object(b)) if a.len() == b.len() && a.keys().eq(b.keys()) => {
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
pub fn check_golden(path: &Path, what: &str, rows: &[Value]) {
    // One record per line lets a diff identify each affected case.
    let text = format!(
        "{{\n  \"caseCount\": {},\n  \"cases\": [\n    {}\n  ]\n}}\n",
        rows.len(),
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(",\n    "),
    );
    println!("Captured {} {what} cases", rows.len());
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        fs::write(path, &text).unwrap();
    }
    let golden: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let expected = golden["cases"].as_array().unwrap();
    let mut out = Vec::new();
    if expected.len() != rows.len() {
        out.push(format!(
            "case count: expected {}, actual {}",
            expected.len(),
            rows.len()
        ));
    }
    for (expected, actual) in expected.iter().zip(rows) {
        let case = expected["case"].as_str().unwrap_or("?");
        differences(case, expected, actual, VALUE_TOLERANCE, &mut out);
    }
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
