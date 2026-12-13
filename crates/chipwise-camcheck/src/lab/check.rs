//! Checks on a case's exported Lab files, read back as the Lab reads them:
//! the bundle, report and volume are well formed, the machine is the
//! profile's with its bodies, and every timeline row names the canonical
//! source it replays.

use std::{fs, path::Path};

use chipwise_toolpath::{Span, ToolpathDocument};
use serde_json::Value;

use super::{Mesh, VERSION};
use crate::{Case, CaseReport, Error, sweep::Motion};

fn fail(case: &Case, what: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Lab export of {}: {what}", case.id))
}

fn read(case: &Case, path: &Path) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|error| fail(case, format!("reading {}: {error}", path.display())))
}

fn json(case: &Case, path: &Path) -> Result<Value, Error> {
    serde_json::from_slice(&read(case, path)?)
        .map_err(|error| fail(case, format!("reading {}: {error}", path.display())))
}

/// Check the files [super::export_case] wrote for `case` in `dir`, against
/// the replay `motion` they were made from.
pub(super) fn exported(case: &Case, motion: &Motion, dir: &Path) -> Result<(), Error> {
    let ensure = |ok: bool, what: &str| if ok { Ok(()) } else { Err(fail(case, what)) };
    let bundle = json(case, &dir.join("case.json"))?;
    let report = json(case, &dir.join("report.json"))?;
    ensure(bundle["schema_version"] == VERSION, "bundle schema version")?;
    ensure(report["schema_version"] == VERSION, "report schema version")?;
    ensure(bundle["case_id"] == case.id.as_str(), "bundle case ID")?;
    if let Some(error) = bundle["machine_error"].as_str() {
        return Err(fail(case, format!("machine replay: {error}")));
    }
    let machine = &bundle["machine"];
    ensure(
        machine["moves"]
            .as_array()
            .is_some_and(|moves| !moves.is_empty()),
        "the machine replay has no moves",
    )?;
    let name = machine["profile"]
        .as_str()
        .ok_or_else(|| fail(case, "the machine names no profile"))?;
    let profile = chipwise_kinematics::profiles::named(name)
        .map_err(|error| fail(case, format!("machine profile {name}: {error}")))?;
    let bodies = machine["bodies"].as_array().map_or(&[][..], Vec::as_slice);
    ensure(
        bodies.len() == profile.bodies().len(),
        "the machine's bodies are not the profile's",
    )?;
    for (display, body) in bodies.iter().zip(profile.bodies()) {
        // Through text, as the Lab reads it: f32 coordinates read back as
        // their shortest decimal.
        let expected: Value = serde_json::to_vec(&Mesh::from(&body.mesh))
            .and_then(|bytes| serde_json::from_slice(&bytes))
            .map_err(|error| fail(case, error.to_string()))?;
        ensure(
            display["name"] == body.name.as_str() && display["mesh"] == expected,
            "a machine body differs from the profile's",
        )?;
    }
    let parsed: CaseReport = serde_json::from_value(report["report"].clone())
        .map_err(|error| fail(case, format!("report: {error}")))?;
    ensure(parsed.case_id == case.id, "report case ID")?;
    // Every failed gate read back is a finding on the case it was run for.
    let failed = parsed
        .gates
        .iter()
        .chain(parsed.transforms.iter().flat_map(|setup| &setup.gates))
        .filter(|gate| !gate.pass)
        .count();
    ensure(
        parsed.findings(case)?.len() == failed,
        "the report's failed gates are not its findings",
    )?;
    if parsed.metrics.is_some() {
        let voxels: u64 = report["volume"]["dims"]
            .as_array()
            .ok_or_else(|| fail(case, "the report has no volume"))?
            .iter()
            .map(|n| n.as_u64().unwrap_or(0))
            .product();
        let volume = read(case, &dir.join("volume.bin"))?;
        ensure(
            volume.len() as u64 == 4 * voxels,
            "the volume's size does not match its dimensions",
        )?;
    }
    sources(case, motion, &bundle["timeline"], &parsed)
}

/// Every timeline row names the canonical move it replays, and every gate
/// location is one of the replayed moves.
fn sources(case: &Case, motion: &Motion, timeline: &Value, report: &CaseReport) -> Result<(), Error> {
    let ensure = |ok: bool, what: String| if ok { Ok(()) } else { Err(fail(case, what)) };
    let display = case.display_bundle()?;
    let text = display
        .toolpath
        .to_json_string()
        .map_err(|error| fail(case, error.to_string()))?;
    let document =
        ToolpathDocument::from_json_str(&text).map_err(|error| fail(case, error.to_string()))?;
    let rows = timeline["source"].as_array().map_or(&[][..], Vec::as_slice);
    if let Some(metrics) = &report.metrics {
        ensure(
            rows.len() == metrics.sweep_move_count,
            format!("{} timeline rows for {} swept moves", rows.len(), metrics.sweep_move_count),
        )?;
        ensure(
            timeline["total_s"]
                .as_f64()
                .is_some_and(|total| (total - metrics.cycle_time_s).abs() < 1e-6),
            "the timeline's duration is not the report's cycle time".into(),
        )?;
    }
    ensure(
        rows.len() == motion.moves.len(),
        format!("{} timeline rows for {} moves", rows.len(), motion.moves.len()),
    )?;
    let count = |key: &str| timeline[key].as_array().map_or(0, Vec::len);
    ensure(
        count("poses") == rows.len() * 12 && count("times") == rows.len() * 2,
        "the timeline's poses or times do not match its rows".into(),
    )?;
    for (i, (row, movement)) in rows.iter().zip(&motion.moves).enumerate() {
        let at = |what: &str| format!("timeline row {i}: {what}");
        ensure(movement.line == i + 1, at("out of line order"))?;
        let origin = motion
            .origin(movement.line)
            .ok_or_else(|| fail(case, at("no canonical origin")))?;
        let source = &timeline["sources"][row.as_u64().unwrap_or(u64::MAX) as usize];
        let kind = serde_json::to_value(origin.kind).map_err(|e| fail(case, e.to_string()))?;
        let tag = serde_json::to_value(&origin.tag).map_err(|e| fail(case, e.to_string()))?;
        ensure(
            source["op_id"] == origin.op_id.as_str()
                && source["span"] == origin.span
                && source["item"] == origin.item
                && source["kind"] == kind
                && source["tag"] == tag
                && movement.tool.is_some_and(|tool| timeline["tool"][i] == tool),
            at("its source differs from the replayed move's origin"),
        )?;
        let op = movement
            .op
            .and_then(|op| document.toolpaths.get(op))
            .ok_or_else(|| fail(case, at("no toolpath")))?;
        ensure(op.op.0 == origin.op_id, at("names another toolpath"))?;
        let tagged = match op.spans.get(origin.span) {
            Some(Span::ConstantAxis { moves, .. }) => {
                moves.get(origin.item).is_some_and(|m| m.tag == origin.tag)
            }
            Some(Span::Simultaneous { samples, .. }) => {
                samples.get(origin.item).is_some_and(|s| s.tag == origin.tag)
            }
            Some(Span::Spline { tag, .. }) => origin.item == 0 && *tag == origin.tag,
            Some(Span::Cycle { holes, .. }) => origin.item < holes.len(),
            Some(Span::Reposition { .. }) => true,
            Some(Span::Event(_)) | None => false,
        };
        ensure(tagged, at("its canonical span does not hold it"))?;
    }
    for gate in &report.gates {
        if let Some(location) = &gate.location
            && let (Some(op_id), Some(span), Some(item)) =
                (&location.op_id, location.span, location.item)
        {
            ensure(
                motion.origins.iter().any(|origin| {
                    &origin.op_id == op_id && origin.span == span && origin.item == item
                }),
                format!("gate {} is located at a move the replay did not make", gate.name),
            )?;
        }
    }
    Ok(())
}
