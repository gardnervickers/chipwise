//! User-facing problem records, numerical presentation and repair patches.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn display_mm(value: f64) -> f64 {
    (value * 1000.).round() / 1000. + 0.
}

/// Camlib diagnostics can contain raw coordinates and distances. Format
/// standalone decimal tokens without changing operation IDs or prose.
pub(crate) fn detail(message: &str) -> String {
    if message.contains("no source-admitted entry/route") {
        return "The cutter has no clear ramp and approach to this pocket at the planned depth. Use a smaller cutter or ramp radius, clear a starting pocket first, or change the entry strategy.".into();
    }
    if message.contains("unsupported non-heightfield removal/reach") {
        return "The cutting edge is too short for the stock still above the tool tip on this move. Use a longer flute length with holder clearance, or clear the upper material first.".into();
    }
    let mut output = String::with_capacity(message.len());
    let mut start = 0;
    for (end, separator) in message.char_indices().chain([(message.len(), '\0')]) {
        if !separator.is_whitespace() && !",[]()=;:<>".contains(separator) && separator != '\0' {
            continue;
        }
        let token = &message[start..end];
        let number = token.trim_end_matches('.');
        if number.contains('.')
            && let Ok(value) = number.parse::<f64>()
            && value.is_finite()
        {
            let rounded = display_mm(value);
            if rounded == 0. && value != 0. {
                output.push_str(&format!("{value:.2e}"));
            } else {
                output.push_str(&rounded.to_string());
            }
            output.push_str(&token[number.len()..]);
        } else {
            output.push_str(token);
        }
        if separator != '\0' {
            output.push(separator);
        }
        start = end + separator.len_utf8();
    }
    output
}

#[cfg(test)]
mod tests {
    use super::detail;

    #[test]
    fn entry_and_stock_reach_diagnostics_explain_what_to_change() {
        let entry = detail(
            "no source-admitted entry/route for component 1; choose a smaller radius or another entry strategy",
        );
        assert!(entry.contains("no clear ramp and approach to this pocket"));
        assert!(entry.contains("clear a starting pocket first"));
        let reach = detail(
            "cutting length cannot span committed stock upper bound at lowest tip; unsupported non-heightfield removal/reach",
        );
        assert!(reach.contains("stock still above the tool tip"));
        assert!(reach.contains("longer flute length with holder clearance"));
    }
}

pub(crate) fn problem(
    kind: &str,
    op: &str,
    motion_id: Option<u64>,
    xyz: Option<[f64; 3]>,
    depth: Option<f64>,
    reason: &str,
) -> Value {
    let xyz = xyz.map(|p| p.map(display_mm));
    let depth = depth.map(display_mm);
    let reason = detail(reason);
    json!({
        "kind":kind, "severity":if kind == "left" { "note" } else { "error" },
        "op":op, "op_id":op, "line":null,
        "moveIndex":motion_id.and_then(|id| id.checked_sub(1)), "move_index":motion_id,
        "xyz":xyz, "depth":depth, "depth_mm":depth, "message":reason,
        "what":reason, "with":null, "accepted":false,
    })
}

pub(crate) fn facing_gouge(op: &str, top: f64, floor: f64, safe: f64) -> Value {
    let safe = (safe * 1000.).ceil() / 1000.;
    let mut issue = problem(
        "gouge",
        op,
        None,
        None,
        Some(safe - floor),
        &format!(
            "Facing at Z {} would remove {} mm from the finished part",
            display_mm(floor),
            display_mm(safe - floor)
        ),
    );
    issue["what"] = json!("cutter");
    issue["with"] = json!("part");
    issue["fix"] = if safe >= top {
        json!({"label":"Disable facing in this setup","patch":{"op":op,"enabled":false}})
    } else {
        json!({
            "label":format!("Set facing depth to {} mm (Z {})", display_mm(top - safe), safe),
            "patch":{"op":op,"params":{"floor_z_mm":safe}},
        })
    };
    issue
}

pub(crate) fn defer_operation(issue: &mut Value) {
    if let Some(op) = issue["op"].as_str().filter(|id| !id.is_empty()) {
        issue["fix"] = json!({"label":"Defer this operation","patch":{"op":op,"enabled":false}});
    }
}

/// The shared identity of the confirmed stock being reviewed in one setup.
pub fn stock_review(problem: &Value) -> Option<&str> {
    if problem["kind"] == "left" && problem["blocksPost"] == true {
        problem["stockReview"].as_str()
    } else {
        None
    }
}

/// Describe the bounds of a verified residual stock region in work coordinates.
pub fn stock_region_message(
    description: &str,
    feature: Option<&str>,
    [x, y, z]: [f64; 3],
    [width, length, _]: [f64; 3],
    depth: f64,
) -> String {
    let description = description.trim_end_matches('.');
    let location = feature.map_or_else(
        || "Region centred".into(),
        |name| format!("Region near {name} centred"),
    );
    let [x, y, z, width, length, depth] = [x, y, z, width, length, depth].map(display_mm);
    format!(
        "{description}. {location} at X {x}, Y {y}, Z {z} mm, about {width} by {length} mm with up to {depth} mm of confirmed excess."
    )
}

/// Notes and confirmed leftover warnings can be acknowledged by the operator.
pub fn can_accept(problem: &Value) -> bool {
    problem["severity"] == "note"
        || problem["severity"] == "warning"
            && problem["kind"] == "left"
            && (problem["blocksPost"] != true || stock_review(problem).is_some())
}

pub(crate) fn acceptance_key(problem: &Value, id: &str) -> String {
    stock_review(problem).map_or_else(|| id.to_owned(), |review| format!("stock:{review}"))
}

pub(crate) fn record_ids(setup: &str, problems: &mut [Value], accepted: &[String]) {
    for issue in problems {
        let mut hash = Sha256::new();
        hash.update(setup.as_bytes());
        hash.update(issue.to_string().as_bytes());
        let digest = format!("{:x}", hash.finalize());
        issue["setup"] = json!(setup);
        issue["id"] = json!(digest);
        issue["accepted"] =
            json!(can_accept(issue) && accepted.contains(&acceptance_key(issue, &digest)));
    }
}
