use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::default_library::parse_tool_kind;
use crate::{
    Error, Geometry, ImportReport, Issue, Library, Result, SourceFormat, Tool, ToolKind, ToolSource,
};

struct TableRow {
    number: u32,
    diameter: Option<f64>,
    z_offset: Option<f64>,
}

#[derive(Default, Deserialize)]
struct Metadata {
    #[serde(default)]
    tools: BTreeMap<u32, ToolMetadata>,
}

#[derive(Deserialize)]
struct ToolMetadata {
    name: Option<String>,
    family: Option<String>,
    #[serde(default)]
    ballnose: bool,
    tool_material: Option<String>,
    manufacturer: Option<String>,
    product_name: Option<String>,
    coating: Option<String>,
    flutes: Option<u32>,
    stickout_mm: Option<f64>,
    flute_length_mm: Option<f64>,
    helix_angle_deg: Option<f64>,
    corner_radius_mm: Option<f64>,
    included_angle_deg: Option<f64>,
    shank_diameter_mm: Option<f64>,
    #[serde(alias = "taper_angle")]
    taper_angle_deg: Option<f64>,
    #[serde(alias = "tip_diameter")]
    tip_diameter_mm: Option<f64>,
    material_overrides: Option<Value>,
    material_adjustments: Option<Value>,
    notes: Option<String>,
}

/// Read a metric LinuxCNC tool table. Source indices are zero-based line numbers.
pub fn import_linuxcnc(input: &str, source_file: Option<&str>) -> Result<ImportReport> {
    import_table(input, &Metadata::default(), source_file)
}

/// Read a metric LinuxCNC tool table with optional measurements and cutting data
/// from the existing number-indexed `tool_table_tools.yaml` format.
pub fn import_linuxcnc_with_metadata(
    input: &str,
    metadata_yaml: &str,
    source_file: Option<&str>,
) -> Result<ImportReport> {
    let metadata: Metadata = serde_yaml::from_str(metadata_yaml)?;
    import_table(input, &metadata, source_file)
}

fn import_table(
    input: &str,
    metadata: &Metadata,
    source_file: Option<&str>,
) -> Result<ImportReport> {
    let mut library = Library::new("LinuxCNC tool table");
    let mut issues = Vec::new();
    for (index, line) in input.trim_start_matches('\u{feff}').lines().enumerate() {
        let (fields, comment) = line.split_once(';').unwrap_or((line, ""));
        let comment = comment.trim();
        if fields.trim().is_empty() {
            continue;
        }
        let row = parse_row(fields)
            .map_err(|error| Error::Invalid(format!("Tool table line {}: {error}.", index + 1)))?;
        let number = row.number;
        let record = metadata.tools.get(&number);
        let mut tool = tool_from_row(row, comment, index, source_file, record, &mut issues);
        if let Some(record) = record {
            apply_metadata(&mut tool, record, comment.is_empty());
        }
        if tool.kind == ToolKind::Other {
            issues.push(Issue::warning(
                Some(&tool.id),
                "kind",
                format!(
                    "Could not identify the cutter type for T{number} ({}) from the tool table.",
                    tool.name
                ),
                "Describe the cutter in the comment or set its kind in the imported library.",
            ));
        }
        library.tools.push(tool);
    }
    Ok(ImportReport { library, issues })
}

fn parse_row(fields: &str) -> std::result::Result<TableRow, String> {
    let mut number = None;
    let mut diameter = None;
    let mut z_offset = None;
    let mut seen = HashSet::new();
    for field in fields.split_ascii_whitespace() {
        let invalid = || format!("invalid field {field:?}");
        let key = field.as_bytes()[0].to_ascii_uppercase();
        if !key.is_ascii_uppercase() || field.len() == 1 {
            return Err(invalid());
        }
        if !seen.insert(key) {
            return Err(format!("field {} appears more than once", char::from(key)));
        }
        let value = &field[1..];
        match key {
            b'T' => number = Some(value.parse().map_err(|_| invalid())?),
            b'P' => {
                value.parse::<u32>().map_err(|_| invalid())?;
            }
            key => {
                let value: f64 = value.parse().map_err(|_| invalid())?;
                if !value.is_finite() {
                    return Err(invalid());
                }
                match key {
                    b'D' => diameter = Some(value),
                    b'Z' => z_offset = Some(value),
                    _ => {}
                }
            }
        }
    }
    match number {
        Some(number) if seen.contains(&b'P') => Ok(TableRow {
            number,
            diameter,
            z_offset,
        }),
        _ => Err("a tool number (T) and pocket number (P) are required".into()),
    }
}

fn tool_from_row(
    row: TableRow,
    comment: &str,
    index: usize,
    source_file: Option<&str>,
    metadata: Option<&ToolMetadata>,
    issues: &mut Vec<Issue>,
) -> Tool {
    let number = row.number;
    let id = format!("t{number}");
    let name = if comment.is_empty() {
        format!("T{number}")
    } else {
        comment.to_owned()
    };
    let label = comment.to_ascii_lowercase();
    let words: Vec<_> = label
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let dimension_words: Vec<_> = label
        .split(|character: char| {
            !character.is_ascii_alphanumeric() && !matches!(character, '/' | '.' | '"' | '-')
        })
        .filter(|word| !word.is_empty())
        .collect();
    let flutes = flute_count(&words);
    let nominal_diameter = nominal_inch_diameter(&dimension_words);
    let inferred_kind = infer_kind(&words, flutes, nominal_diameter.is_some());
    let kind = metadata
        .and_then(|record| {
            record
                .family
                .as_deref()
                .and_then(parse_tool_kind)
                .or_else(|| record.ballnose.then_some(ToolKind::BallEndmill))
        })
        .unwrap_or(inferred_kind);
    let taper_angle = metadata.and_then(|record| record.taper_angle_deg);
    let diameter = row.diameter.filter(|value| *value != 0.0).or_else(|| {
        if kind.is_taperable_endmill() && taper_angle.is_some_and(|angle| angle > 0.0) {
            return None;
        }
        if !matches!(
            inferred_kind,
            ToolKind::FlatEndmill
                | ToolKind::SingleFluteEndmill
                | ToolKind::BallEndmill
                | ToolKind::BullnoseEndmill
        ) {
            return None;
        }
        let diameter = nominal_diameter?;
        issues.push(Issue::warning(
            Some(&id),
            "geometry.diameter",
            format!("T{number} uses a {diameter:.4} mm cutter diameter inferred from its comment."),
            "Verify the cutter diameter and record it in the LinuxCNC D field.",
        ));
        Some(diameter)
    });
    let corner_radius = if kind == ToolKind::BallEndmill {
        diameter.map(|diameter| diameter / 2.0)
    } else {
        None
    };
    let gauge_length = row.z_offset.filter(|value| *value > 0.0);
    if gauge_length.is_some() {
        issues.push(Issue::warning(
            Some(&id),
            "gauge_length",
            format!("T{number} uses its positive LinuxCNC Z offset as a tool gauge length."),
            "Verify that the table's Z datum is the spindle gauge line before using this length.",
        ));
    }
    Tool {
        id,
        number: Some(number),
        name,
        kind,
        material: infer_material(&words).into(),
        geometry: Geometry {
            diameter,
            flute_length: comment_flute_length(&dimension_words),
            flutes,
            corner_radius,
            taper_angle,
            ..Geometry::default()
        },
        gauge_length,
        source: ToolSource {
            format: SourceFormat::Linuxcnc,
            file: source_file.map(str::to_owned),
            index: Some(index),
            original_type: None,
            original_unit: Some("mm".into()),
        },
        ..Tool::default()
    }
}

fn flute_count(words: &[&str]) -> Option<u32> {
    words.iter().enumerate().find_map(|(index, word)| {
        let digits = word.bytes().take_while(u8::is_ascii_digit).count();
        let (number, suffix) = word.split_at(digits);
        let suffix = if suffix.is_empty() {
            words.get(index + 1).copied()?
        } else {
            suffix
        };
        if matches!(suffix, "fl" | "flt" | "flts" | "flute" | "flutes") {
            number.parse().ok().filter(|number| *number > 0)
        } else {
            None
        }
    })
}

fn infer_kind(words: &[&str], flutes: Option<u32>, has_nominal_diameter: bool) -> ToolKind {
    let has = |word| words.contains(&word);
    let phrase = |pattern: &[&str]| words.windows(pattern.len()).any(|window| window == pattern);
    if phrase(&["thread", "mill"]) || has("threadmill") {
        ToolKind::ThreadMill
    } else if has("spot") {
        ToolKind::SpotDrill
    } else if has("counterbore") || phrase(&["counter", "bore"]) {
        ToolKind::Counterbore
    } else if has("countersink") || phrase(&["counter", "sink"]) {
        ToolKind::Countersink
    } else if has("chamfer") {
        ToolKind::ChamferMill
    } else if has("engraver") || has("engraving") {
        ToolKind::Engraver
    } else if phrase(&["face", "mill"]) || has("facemill") {
        ToolKind::FaceMill
    } else if has("ballnose") || phrase(&["ball", "nose"]) || phrase(&["ball", "end"]) {
        ToolKind::BallEndmill
    } else if has("bullnose") || phrase(&["bull", "nose"]) || phrase(&["corner", "radius"]) {
        ToolKind::BullnoseEndmill
    } else if phrase(&["slot", "mill"]) || has("slotmill") {
        ToolKind::SlotMill
    } else if has("dovetail") {
        ToolKind::Dovetail
    } else if has("lollipop") {
        ToolKind::Lollipop
    } else if phrase(&["boring", "bar"]) {
        ToolKind::BoringBar
    } else if has("endmill") || has("em") || phrase(&["end", "mill"]) {
        if flutes == Some(1) {
            ToolKind::SingleFluteEndmill
        } else {
            ToolKind::FlatEndmill
        }
    } else if has("tap") {
        ToolKind::Tap
    } else if has("reamer") {
        ToolKind::Reamer
    } else if has("probe") {
        ToolKind::Probe
    } else if has("drill") || has("jobber") {
        ToolKind::Drill
    } else if (words.starts_with(&["pm"]) && has("hss") && flutes.is_some() && has_nominal_diameter)
        || (words.starts_with(&["spetool"]) && has("carbide") && has_nominal_diameter)
        || (words.starts_with(&["speed", "tiger"]) && has("carbide") && flutes.is_some())
    {
        ToolKind::FlatEndmill
    } else {
        ToolKind::Other
    }
}

fn is_inch_unit(word: &str) -> bool {
    matches!(word, "in" | "inch" | "inches" | "\"")
}

fn fractional_inches(words: &[&str], index: usize) -> Option<f64> {
    // Mixed numbers need their whole-number part. Skip them rather than using
    // just the fraction as a much smaller cutter diameter.
    if words[..index]
        .last()
        .is_some_and(|word| word.bytes().all(|character| character.is_ascii_digit()))
    {
        return None;
    }
    let (numerator, denominator) = words[index].split_once('/')?;
    let digits = denominator.bytes().take_while(u8::is_ascii_digit).count();
    let (denominator, unit) = denominator.split_at(digits);
    if !unit.is_empty() && !is_inch_unit(unit.trim_start_matches('-')) {
        return None;
    }
    if unit.is_empty()
        && words.get(index + 1).is_some_and(|word| {
            matches!(
                *word,
                "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres"
            )
        })
    {
        return None;
    }
    let numerator: u32 = numerator.parse().ok()?;
    let denominator: u32 = denominator.parse().ok()?;
    if numerator == 0 || denominator == 0 {
        return None;
    }
    Some(f64::from(numerator) / f64::from(denominator) * 25.4)
}

fn unambiguous_dimension(mut dimensions: impl Iterator<Item = f64>) -> Option<f64> {
    let first = dimensions.next()?;
    dimensions
        .all(|dimension| dimension == first)
        .then_some(first)
}

fn nominal_inch_diameter(words: &[&str]) -> Option<f64> {
    let other_dimension = |word: &str| {
        matches!(
            word,
            "loc"
                | "oal"
                | "doc"
                | "length"
                | "shank"
                | "neck"
                | "depth"
                | "reach"
                | "stickout"
                | "r"
                | "radius"
        )
    };
    unambiguous_dimension(words.iter().enumerate().filter_map(|(index, _)| {
        let prior = words[..index].last();
        let next = words[index + 1..].iter().find(|word| !is_inch_unit(word));
        if prior
            .into_iter()
            .chain(next)
            .any(|word| other_dimension(word))
        {
            return None;
        }
        fractional_inches(words, index)
    }))
}

fn comment_flute_length(words: &[&str]) -> Option<f64> {
    unambiguous_dimension(words.iter().enumerate().filter_map(|(index, word)| {
        if *word != "loc" {
            return None;
        }
        let fraction_index = words[..index]
            .iter()
            .rposition(|word| !is_inch_unit(word))?;
        fractional_inches(words, fraction_index)
    }))
}

fn infer_material(words: &[&str]) -> &'static str {
    if words.contains(&"carbide") {
        "carbide"
    } else if words.contains(&"cobalt") {
        "cobalt"
    } else if words.contains(&"hss")
        || words
            .windows(3)
            .any(|part| part == ["high", "speed", "steel"])
    {
        "hss"
    } else {
        "unknown"
    }
}

fn apply_metadata(tool: &mut Tool, record: &ToolMetadata, comment_was_empty: bool) {
    if comment_was_empty {
        if let Some(name) = &record.name {
            tool.name.clone_from(name);
        }
    }
    if let Some(material) = &record.tool_material {
        tool.material.clone_from(material);
    }
    tool.vendor.clone_from(&record.manufacturer);
    tool.product_id.clone_from(&record.product_name);
    tool.coating.clone_from(&record.coating);
    tool.stickout = record.stickout_mm;
    tool.geometry.flutes = record.flutes.or(tool.geometry.flutes);
    tool.geometry.flute_length = record.flute_length_mm.or(tool.geometry.flute_length);
    tool.geometry.helix_angle = record.helix_angle_deg;
    tool.geometry.shank_diameter = record.shank_diameter_mm;
    tool.geometry.tip_diameter = record.tip_diameter_mm;
    tool.geometry.tip_angle = record.included_angle_deg;
    tool.geometry.corner_radius = record.corner_radius_mm.or_else(|| {
        if tool.kind == ToolKind::BallEndmill {
            tool.geometry.ball_diameter().map(|diameter| diameter / 2.0)
        } else {
            None
        }
    });
    tool.cutting_data_overrides = match (&record.material_overrides, &record.material_adjustments) {
        (None, None) => None,
        (Some(overrides), None) => Some(json!({"material_overrides": overrides})),
        (None, Some(adjustments)) => Some(json!({"material_adjustments": adjustments})),
        (Some(overrides), Some(adjustments)) => {
            Some(json!({"material_overrides": overrides, "material_adjustments": adjustments}))
        }
    };
    if let Some(notes) = &record.notes {
        tool.notes.clone_from(notes);
    }
}

/// Emit a metric LinuxCNC table with the pocket set to the tool number.
pub fn export_linuxcnc(library: &Library) -> Result<String> {
    let mut table = String::new();
    let mut numbers = HashSet::new();
    for tool in &library.tools {
        let number = tool.number.ok_or_else(|| {
            Error::Invalid(format!(
                "Assign a T number to {} before exporting a tool table.",
                tool.name
            ))
        })?;
        if !numbers.insert(number) {
            return Err(Error::Invalid(format!(
                "T{number} is assigned to more than one tool. Give each tool a unique number before export."
            )));
        }
        write!(table, "T{number} P{number}").expect("writing to a string cannot fail");
        if let Some(diameter) = tool.max_cutting_diameter() {
            if !diameter.is_finite() || diameter < 0.0 {
                return Err(Error::Invalid(format!(
                    "T{number} has an invalid diameter."
                )));
            }
            write!(table, " D{diameter}").expect("writing to a string cannot fail");
        }
        let gauge_length = tool.assembly_gauge_length(library.holder_for(tool));
        if let Some(length) = gauge_length {
            if !length.is_finite() || length <= 0.0 {
                return Err(Error::Invalid(format!(
                    "T{number} has an invalid gauge length."
                )));
            }
            write!(table, " Z{length}").expect("writing to a string cannot fail");
        }
        let name = tool.name.replace(['\r', '\n'], " ");
        writeln!(table, " ;{name}").expect("writing to a string cannot fail");
    }
    Ok(table)
}
