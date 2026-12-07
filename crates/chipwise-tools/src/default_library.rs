use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    Coolant, Error, Geometry, Holder, HolderRef, HolderSegment, ImportReport, Issue, Library,
    Result, SourceFormat, Tool, ToolKind, ToolSource,
};

#[derive(Deserialize)]
struct DefaultLibrary {
    name: Option<String>,
    #[serde(alias = "unit")]
    units: Option<String>,
    tools: Vec<DefaultTool>,
    #[serde(default)]
    holders: Vec<Holder>,
}

#[derive(Deserialize)]
struct DefaultTool {
    id: String,
    name: Option<String>,
    #[serde(alias = "type", alias = "family")]
    kind: Option<String>,
    #[serde(alias = "tool_number")]
    number: Option<u32>,
    #[serde(alias = "manufacturer")]
    vendor: Option<String>,
    #[serde(alias = "product-id")]
    product_id: Option<String>,
    #[serde(alias = "tool_material")]
    material: Option<String>,
    coating: Option<String>,
    #[serde(alias = "unit")]
    units: Option<String>,
    #[serde(alias = "stickout_mm")]
    stickout: Option<f64>,
    #[serde(default)]
    stickout_is_estimate: bool,
    #[serde(alias = "gauge_length_mm")]
    gauge_length: Option<f64>,
    holder: Option<HolderRef>,
    #[serde(alias = "holder_diameter_mm")]
    holder_diameter: Option<f64>,
    #[serde(alias = "holder_length_mm")]
    holder_length: Option<f64>,
    #[serde(default)]
    coolant_capabilities: Vec<Coolant>,
    max_rpm: Option<f64>,
    cutting_data_overrides: Option<Value>,
    #[serde(default)]
    notes: String,
    geometry: Option<Map<String, Value>>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Convert the flat, metric CAM library into the native tool model.
pub fn import_default(input: &str, source_file: Option<&str>) -> Result<ImportReport> {
    let input: DefaultLibrary = serde_json::from_str(input)?;
    check_metric(input.units.as_deref())?;
    let mut library = Library::new(input.name.unwrap_or_else(|| "Default metric tools".into()));
    library.holders = input.holders;
    let mut issues = Vec::new();
    for (index, record) in input.tools.into_iter().enumerate() {
        let tool = convert_tool(
            record,
            index,
            source_file,
            input.units.as_deref(),
            &mut library.holders,
            &mut issues,
        )?;
        library.tools.push(tool);
    }
    Ok(ImportReport { library, issues })
}

fn check_metric(unit: Option<&str>) -> Result<()> {
    if let Some(unit) = unit {
        if !matches!(
            unit.trim().to_ascii_lowercase().as_str(),
            "mm" | "millimeter" | "millimeters" | "millimetres"
        ) {
            return Err(Error::Invalid(format!(
                "Default tool libraries must use millimeters. Found unit {unit:?}."
            )));
        }
    }
    Ok(())
}

fn convert_tool(
    record: DefaultTool,
    index: usize,
    source_file: Option<&str>,
    library_unit: Option<&str>,
    holders: &mut Vec<Holder>,
    issues: &mut Vec<Issue>,
) -> Result<Tool> {
    check_metric(record.units.as_deref())?;
    let name = record.name.unwrap_or_else(|| record.id.clone());
    let mut geometry =
        default_geometry(record.geometry.as_ref(), &record.extra).map_err(|error| {
            Error::Invalid(format!("Tool {name:?} has unrecognized geometry: {error}"))
        })?;
    let kind = record
        .kind
        .as_deref()
        .and_then(parse_tool_kind)
        .unwrap_or_else(|| {
            issues.push(Issue::warning(
                Some(&record.id),
                "kind",
                format!("The default library does not specify a recognized tool kind for {name}."),
                "Choose the cutter's kind before using it to select tools for a feature.",
            ));
            ToolKind::Other
        });
    if kind == ToolKind::BallEndmill && geometry.corner_radius.is_none() {
        geometry.corner_radius = geometry.diameter.map(|diameter| diameter / 2.0);
    }
    if kind == ToolKind::BarrelEndmill {
        let diameters = geometry
            .barrel_diameters()
            .map_err(|error| Error::Invalid(format!("Tool {name:?}: {error}")))?;
        geometry.diameter = Some(diameters.maximum);
        geometry.tip_diameter = Some(diameters.tip);
    }
    if kind == ToolKind::Tap && geometry.thread_size.is_none() {
        geometry.thread_size = metric_thread_size(&name);
    }
    let holder = match (record.holder, record.holder_diameter, record.holder_length) {
        (Some(holder), _, _) => Some(holder),
        (None, Some(diameter), Some(length)) => Some(cylinder_holder(holders, diameter, length)),
        (None, None, None) => None,
        (None, _, _) => {
            issues.push(Issue::warning(
                Some(&record.id),
                "holder",
                "The default library gives only one of the holder diameter and length.",
                "Supply both dimensions or attach a holder from the library.",
            ));
            None
        }
    };
    Ok(Tool {
        id: record.id,
        number: record.number,
        name,
        kind,
        vendor: record.vendor,
        product_id: record.product_id,
        material: record.material.unwrap_or_else(|| "unknown".into()),
        coating: record.coating,
        geometry,
        holder,
        gauge_length: record.gauge_length,
        stickout: record.stickout,
        stickout_is_estimate: record.stickout_is_estimate,
        coolant_capabilities: record.coolant_capabilities,
        max_rpm: record.max_rpm,
        cutting_data_overrides: cutting_overrides(record.cutting_data_overrides, &record.extra),
        notes: record.notes,
        source: ToolSource {
            format: SourceFormat::Chipwise,
            file: source_file.map(str::to_owned),
            index: Some(index),
            original_type: record.kind,
            original_unit: record.units.or_else(|| library_unit.map(str::to_owned)),
        },
        ..Tool::default()
    })
}

fn default_geometry(
    geometry: Option<&Map<String, Value>>,
    flat: &Map<String, Value>,
) -> serde_json::Result<Geometry> {
    let mut mapped = Map::new();
    let fields: &[(&str, &[&str])] = &[
        ("diameter", &["diameter_mm"]),
        ("flute_length", &["flute_length_mm"]),
        ("overall_length", &["overall_length_mm"]),
        ("shank_diameter", &["shank_diameter_mm"]),
        ("neck_diameter", &["neck_diameter_mm"]),
        ("neck_length", &["neck_length_mm"]),
        ("corner_radius", &["corner_radius_mm"]),
        (
            "tip_angle",
            &[
                "tip_angle_deg",
                "point_angle",
                "angle",
                "included_angle_deg",
            ],
        ),
        ("taper_angle", &["taper_angle_deg"]),
        ("tip_diameter", &["tip_diameter_mm"]),
        ("flutes", &["flute_count"]),
        ("helix_angle", &["helix_angle_deg"]),
        ("pitch", &["pitch_mm", "thread_pitch"]),
        ("min_pitch", &["min_pitch_mm"]),
        ("max_pitch", &["max_pitch_mm"]),
        ("lead", &["lead_mm"]),
        ("thread_size", &[]),
        ("barrel", &[]),
    ];
    for &(key, aliases) in fields {
        if let Some(value) = geometry.into_iter().chain([flat]).find_map(|map| {
            map.get(key)
                .or_else(|| aliases.iter().find_map(|alias| map.get(*alias)))
        }) {
            mapped.insert(key.into(), value.clone());
        }
    }
    serde_json::from_value(Value::Object(mapped))
}

pub(crate) fn parse_tool_kind(raw: &str) -> Option<ToolKind> {
    let normalized = raw.trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let alias = match normalized.as_str() {
        "end_mill" | "endmill" | "flat_end_mill" => ToolKind::FlatEndmill,
        "ball_mill" | "ball_end_mill" | "ball_nose_end_mill" => ToolKind::BallEndmill,
        "bull_mill" | "bullnose_end_mill" | "bull_nose_end_mill" => ToolKind::BullnoseEndmill,
        "barrel_mill" | "barrel_end_mill" => ToolKind::BarrelEndmill,
        "tap_right_hand" | "tap_left_hand" => ToolKind::Tap,
        "counter_bore" => ToolKind::Counterbore,
        "counter_sink" => ToolKind::Countersink,
        _ => return serde_json::from_value(Value::String(normalized)).ok(),
    };
    Some(alias)
}

fn metric_thread_size(name: &str) -> Option<String> {
    name.split(|character: char| !character.is_ascii_alphanumeric() && character != '.')
        .find_map(|word| {
            let nominal = word.strip_prefix(['M', 'm'])?;
            let end = nominal
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b'.')
                .count();
            let (size, suffix) = nominal.split_at(end);
            if suffix.is_empty() || suffix.starts_with(['x', 'X']) {
                size.parse::<f64>()
                    .ok()
                    .filter(|size| *size > 0.0)
                    .map(|_| format!("M{size}"))
            } else {
                None
            }
        })
}

fn cylinder_holder(holders: &mut Vec<Holder>, diameter: f64, length: f64) -> HolderRef {
    let segments = vec![HolderSegment {
        lower_diameter: diameter,
        upper_diameter: diameter,
        height: length,
    }];
    if let Some(holder) = holders.iter().find(|holder| {
        holder.segments == segments
            && holder.gauge_length == Some(length)
            && holder.spindle_taper.is_none()
    }) {
        return HolderRef::Id(holder.id.clone());
    }
    let base_id = format!("default-holder-{diameter}x{length}");
    let mut id = base_id.clone();
    let mut suffix = 2;
    while holders.iter().any(|holder| holder.id == id) {
        id = format!("{base_id}-{suffix}");
        suffix += 1;
    }
    holders.push(Holder {
        id: id.clone(),
        name: format!("{diameter} mm × {length} mm holder envelope"),
        segments,
        gauge_length: Some(length),
        spindle_taper: None,
    });
    HolderRef::Id(id)
}

fn cutting_overrides(explicit: Option<Value>, flat: &Map<String, Value>) -> Option<Value> {
    let mut extras: Map<String, Value> = ["material_overrides", "facing_limits", "tooth_height"]
        .into_iter()
        .filter_map(|key| flat.get(key).map(|value| (key.into(), value.clone())))
        .collect();
    if extras.is_empty() {
        return explicit;
    }
    match explicit {
        Some(Value::Object(overrides)) => extras.extend(overrides),
        Some(value) => {
            extras.insert("overrides".into(), value);
        }
        None => {}
    }
    Some(Value::Object(extras))
}
