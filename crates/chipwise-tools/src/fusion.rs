use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{
    Coolant, Error, Geometry, Holder, HolderRef, HolderSegment, ImportReport, Issue, Library,
    Result, SourceFormat, Tool, ToolKind, ToolSource,
};

#[derive(Deserialize)]
struct FusionLibrary {
    name: Option<String>,
    data: Vec<Value>,
}

#[derive(Clone, Copy)]
enum FusionUnit {
    Millimeters,
    Inches,
}

impl FusionUnit {
    fn read(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "mm" | "millimeter" | "millimeters" => Some(Self::Millimeters),
            "in" | "inch" | "inches" => Some(Self::Inches),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Millimeters => "millimeters",
            Self::Inches => "inches",
        }
    }

    fn scale(self) -> f64 {
        match self {
            Self::Millimeters => 1.0,
            Self::Inches => 25.4,
        }
    }
}

/// Convert a Fusion Tool Library JSON export to normalized Chipwise tools.
pub fn import_fusion(input: &str, source_file: Option<&str>) -> Result<ImportReport> {
    let source: FusionLibrary = serde_json::from_str(input)?;
    let name = source
        .name
        .as_deref()
        .or_else(|| source_file.and_then(|file| Path::new(file).file_stem()?.to_str()));
    let mut library = Library::new(name.unwrap_or("Fusion tool library"));
    let mut issues = Vec::new();

    for (index, record) in source.data.iter().enumerate() {
        let record = record.as_object().ok_or_else(|| {
            Error::Invalid(format!(
                "Fusion tool entry {} must be a JSON object.",
                index + 1
            ))
        })?;
        let tool = import_tool(
            record,
            source_file,
            index,
            &mut library.holders,
            &mut issues,
        )?;
        library.tools.push(tool);
    }

    Ok(ImportReport { library, issues })
}

fn import_tool(
    record: &Map<String, Value>,
    file: Option<&str>,
    index: usize,
    holders: &mut Vec<Holder>,
    issues: &mut Vec<Issue>,
) -> Result<Tool> {
    let cutter = record.get("geometry").and_then(Value::as_object);
    let post = record
        .get("post-process")
        .or_else(|| record.get("postProcess"))
        .and_then(Value::as_object);
    let extension = record.get("chipwise").and_then(Value::as_object);
    let fields = Fields([Some(record), cutter, post]);
    let id = fields
        .text(&["guid", "id"])
        .unwrap_or_else(|| format!("fusion-tool-{}", index + 1));
    let name = fields
        .text(&["name", "description", "comment", "product-id"])
        .unwrap_or_else(|| format!("Fusion tool {}", index + 1));
    let original_type = fields.text(&["type", "tool_type", "family"]);
    let tapered = original_type
        .as_deref()
        .is_some_and(|label| label.eq_ignore_ascii_case("tapered mill"));
    let tapered_type = fields.text(&["tapered-type"]);
    let original_unit = fields.text(&["unit", "units"]);
    let unit = match &original_unit {
        Some(value) => FusionUnit::read(value),
        None => Some(FusionUnit::Millimeters),
    };
    if unit.is_none() {
        issues.push(Issue::error(
            Some(&id),
            "units",
            format!(
                "The Fusion record uses an unknown length unit, '{}'.",
                original_unit.as_deref().unwrap_or_default()
            ),
            "Set the Fusion tool unit to millimeters or inches and import it again.",
        ));
    }

    let mut geometry = Geometry {
        diameter: fields.length(&["diameter_mm", "diameter", "DC", "tool_diameter"], unit),
        flute_length: fields.length(
            &["flute_length_mm", "flute_length", "LCF", "length_of_cut"],
            unit,
        ),
        overall_length: fields.length(&["overall_length_mm", "overall_length", "OAL"], unit),
        shank_diameter: fields.length(&["shank_diameter_mm", "shank_diameter", "SFDM"], unit),
        neck_diameter: fields.length(
            &["neck_diameter_mm", "neck_diameter", "neck-diameter"],
            unit,
        ),
        neck_length: fields.length(&["neck_length_mm", "neck_length", "neck-length"], unit),
        corner_radius: fields.length(&["corner_radius_mm", "corner_radius", "RE"], unit),
        taper_angle: fields.number(&["taper_angle_deg", "taper_angle", "TA"]),
        tip_diameter: fields.length(&["tip_diameter_mm", "tip_diameter", "tip-diameter"], unit),
        flutes: fields.integer(&["flutes", "number_of_flutes", "NOF", "flute_count"]),
        helix_angle: fields.number(&["helix_angle_deg", "helix_angle", "helix-angle"]),
        ..Geometry::default()
    };

    let kind = extension
        .and_then(|value| value.get("kind"))
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()?
        .unwrap_or_else(|| {
            if tapered && geometry.taper_angle.is_some_and(|angle| angle > 0.0) {
                fusion_tapered_kind(&geometry, tapered_type.as_deref())
            } else {
                fusion_kind(original_type.as_deref().unwrap_or_default(), &geometry)
            }
        });
    if tapered && geometry.is_tapered_endmill(kind) {
        import_tapered_geometry(&mut geometry, kind, &id, issues);
    }
    if kind == ToolKind::Other {
        let label = original_type.as_deref().unwrap_or("(missing)");
        issues.push(Issue::warning(
            Some(&id),
            "kind",
            format!("The Fusion tool type '{label}' has no matching Chipwise tool kind."),
            "Review the cutter and set its kind in Chipwise if a supported kind is appropriate.",
        ));
    }

    let read_angle = |_: &str, value: &Value| (!value.is_null()).then(|| numeric(value));
    let mut tip_angle = fields.find(
        &["included_angle_deg", "tip_angle", "tip-angle"],
        read_angle,
    );
    if tip_angle.is_none() && matches!(kind, ToolKind::Drill | ToolKind::SpotDrill) {
        tip_angle = fields.find(&["SIG"], read_angle);
    }
    geometry.tip_angle = match tip_angle {
        Some(Some(angle)) => Some(angle),
        Some(None) => {
            issues.push(Issue::error(
                Some(&id),
                "geometry.tip_angle",
                "The Fusion tip angle is not a finite number.",
                "Enter the full included angle in degrees from the cutter drawing.",
            ));
            None
        }
        None if matches!(
            kind,
            ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver
        ) =>
        {
            geometry
                .taper_angle
                .filter(|angle| *angle != 0.0)
                .map(|angle| angle * 2.0)
        }
        None => None,
    };

    geometry.pitch = fields
        .length(
            &["pitch_mm", "thread_pitch_mm", "pitch", "thread-pitch", "TP"],
            unit,
        )
        .filter(|pitch| *pitch != 0.0 || matches!(kind, ToolKind::Tap | ToolKind::ThreadMill));
    if let Some(extension) = extension {
        let fields = Fields([Some(extension)]);
        geometry.min_pitch = fields.number(&["min_pitch_mm"]);
        geometry.max_pitch = fields.number(&["max_pitch_mm"]);
    }
    geometry.thread_size = fields.text(&["thread_size", "thread-size"]);

    let embedded_holder = record.get("holder").and_then(Value::as_object);
    let holder = embedded_holder.and_then(|value| import_holder(value, unit, &id, index, issues));
    let gauge_length = fields.length(
        &[
            "gauge_length_mm",
            "gauge_length",
            "assemblyGaugeLength",
            "assembly-gauge-length",
        ],
        unit,
    );
    let explicit_stickout = fields.length(
        &[
            "stickout_mm",
            "stickout",
            "length_below_holder",
            "length-below-holder",
        ],
        unit,
    );
    let gauge_stickout = gauge_length
        .zip(holder.as_ref().and_then(|value| value.gauge_length))
        .filter(|(assembly_gauge, holder_gauge)| {
            *holder_gauge > 0.0 && assembly_gauge > holder_gauge
        })
        .map(|(assembly_gauge, holder_gauge)| assembly_gauge - holder_gauge);
    let body_length = fields.length(&["LB", "body_length"], unit);
    let explicit_estimate = extension
        .and_then(|value| value.get("stickout_is_estimate"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (stickout, stickout_is_estimate) = if let Some(stickout) = explicit_stickout {
        (Some(stickout), explicit_estimate)
    } else if let Some(stickout) = gauge_stickout {
        (Some(stickout), false)
    } else {
        (body_length, body_length.is_some())
    };
    if stickout_is_estimate {
        let message = if explicit_estimate {
            "Stickout was recorded as an estimate."
        } else {
            "Stickout is an estimate from the Fusion body length."
        };
        issues.push(Issue::warning(
            Some(&id),
            "stickout",
            message,
            "Measure the assembled cutter from holder face to tip before using it for clearance.",
        ));
    }

    let holder = holder.map(|holder| HolderRef::Id(register_holder(holders, holder, &id, issues)));
    let coolant_capabilities = extension
        .and_then(|value| value.get("coolant_capabilities"))
        .map(|value| serde_json::from_value::<Vec<Coolant>>(value.clone()))
        .transpose()?
        .unwrap_or_default();
    let cutting_data_overrides = extension
        .and_then(|value| value.get("cutting_data_overrides"))
        .or_else(|| record.get("start-values"))
        .filter(|value| !value.is_null())
        .cloned();

    Ok(Tool {
        id,
        number: fields.integer(&["tool_number", "number", "toolNumber"]),
        name,
        vendor: fields.text(&["manufacturer", "vendor"]),
        product_id: fields.text(&["product-id", "product_id"]),
        kind,
        material: tool_material(&fields),
        coating: fields.text(&["coating", "tool-coating"]),
        geometry,
        holder,
        gauge_length,
        stickout,
        stickout_is_estimate,
        coolant_capabilities,
        max_rpm: fields.number(&["max_rpm", "max-rpm"]),
        cutting_data_overrides,
        notes: record
            .get("notes")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        source: ToolSource {
            format: SourceFormat::Fusion,
            file: file.map(str::to_owned),
            index: Some(index),
            original_type,
            original_unit,
        },
        ..Tool::default()
    })
}

fn fusion_tapered_kind(geometry: &Geometry, subtype: Option<&str>) -> ToolKind {
    match (subtype, geometry.corner_radius) {
        (Some("tapered_ball"), _) => ToolKind::BallEndmill,
        (None | Some("tapered_bull_nose"), None | Some(0.0)) => ToolKind::FlatEndmill,
        // A positive radius on the bull-nose subtype describes a blended tip.
        _ => ToolKind::Other,
    }
}

fn import_tapered_geometry(
    geometry: &mut Geometry,
    kind: ToolKind,
    id: &str,
    issues: &mut Vec<Issue>,
) {
    let dc = geometry.diameter.take();
    let ball = kind == ToolKind::BallEndmill;
    // Fusion omits tip-diameter on tapered mills. Its legacy value is DC - 2*RE.
    let needs_fallback = if ball {
        geometry.tip_diameter = geometry.corner_radius.map(|radius| radius * 2.0);
        if geometry.tip_diameter.is_none() {
            let angle = geometry.taper_angle.unwrap_or_default();
            geometry.tip_diameter = dc
                .filter(|_| angle < 90.0)
                .map(|dc| dc / ball_cone_intercept_factor(angle));
            true
        } else {
            false
        }
    } else {
        let needs_fallback = geometry.tip_diameter.is_none() && geometry.corner_radius.is_none();
        geometry.tip_diameter = dc.or(geometry.tip_diameter);
        needs_fallback
    };
    if needs_fallback && geometry.tip_diameter.is_some() {
        issues.push(Issue::warning(
            Some(id),
            "geometry.tip_diameter",
            if ball {
                "Derived the ball nose diameter from Fusion's DC and TA."
            } else {
                "Used Fusion's DC as the tapered flat tip diameter."
            },
            "Verify the tip diameter against the cutter drawing.",
        ));
    }
    geometry.diameter = geometry.tapered_cutting_diameter(kind);
}

// Fusion DC for a tapered ball is the diameter where the tangent cone, extended
// toward the tip, meets the plane at the bottom of the ball.
fn ball_cone_intercept_factor(taper_degrees: f64) -> f64 {
    let (sine, cosine) = taper_degrees.to_radians().sin_cos();
    cosine / (1.0 + sine)
}

fn import_holder(
    value: &Map<String, Value>,
    tool_unit: Option<FusionUnit>,
    tool_id: &str,
    index: usize,
    issues: &mut Vec<Issue>,
) -> Option<Holder> {
    if value.is_empty() {
        return None;
    }
    let fields = Fields([Some(value)]);
    let unit = match fields.text(&["unit"]) {
        Some(value) => FusionUnit::read(&value),
        None => tool_unit,
    };
    let segments = value
        .get("segments")
        .and_then(Value::as_array)
        .filter(|segments| !segments.is_empty())
        .and_then(|segments| {
            segments
                .iter()
                .map(|segment| {
                    let fields = Fields([Some(segment.as_object()?)]);
                    Some(HolderSegment {
                        lower_diameter: fields
                            .length(&["lower-diameter", "lower_diameter"], unit)?,
                        upper_diameter: fields
                            .length(&["upper-diameter", "upper_diameter"], unit)?,
                        height: fields.length(&["height"], unit)?,
                    })
                })
                .collect::<Option<Vec<_>>>()
        });
    let Some(segments) = segments else {
        issues.push(Issue::warning(
            Some(tool_id),
            "holder.segments",
            "The Fusion holder has missing segment dimensions or an unknown length unit.",
            "Correct the holder profile or attach a measured holder before checking clearance.",
        ));
        return None;
    };
    Some(Holder {
        id: fields
            .text(&["guid", "id"])
            .unwrap_or_else(|| format!("fusion-holder-{}", index + 1)),
        name: fields
            .text(&["description", "name"])
            .unwrap_or_else(|| "Fusion holder".into()),
        segments,
        gauge_length: fields.length(
            &[
                "gauge_length_mm",
                "gaugeLength",
                "gauge-length",
                "gauge_length",
            ],
            unit,
        ),
        spindle_taper: fields.text(&["spindle-taper", "spindle_taper"]),
    })
}

fn register_holder(
    holders: &mut Vec<Holder>,
    mut holder: Holder,
    tool_id: &str,
    issues: &mut Vec<Issue>,
) -> String {
    if let Some(existing) = holders
        .iter()
        .find(|existing| same_holder(existing, &holder))
    {
        return existing.id.clone();
    }

    let id = holder.id.clone();
    if holders.iter().any(|existing| existing.id == id) {
        let mut suffix = 2;
        while holders
            .iter()
            .any(|existing| existing.id == format!("{id}-{suffix}"))
        {
            suffix += 1;
        }
        holder.id = format!("{id}-{suffix}");
        issues.push(Issue::warning(
            Some(tool_id),
            "holder.id",
            format!("Fusion repeats holder ID '{id}' with different holder data."),
            "Confirm that each holder has the correct profile before checking clearance.",
        ));
    }

    let id = holder.id.clone();
    holders.push(holder);
    id
}

fn same_holder(first: &Holder, second: &Holder) -> bool {
    fn same_length(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9
    }

    let same_gauge_length = match (first.gauge_length, second.gauge_length) {
        (Some(a), Some(b)) => same_length(a, b),
        (None, None) => true,
        _ => false,
    };
    first.name == second.name
        && first.spindle_taper == second.spindle_taper
        && same_gauge_length
        && first.segments.len() == second.segments.len()
        && first.segments.iter().zip(&second.segments).all(|(a, b)| {
            same_length(a.lower_diameter, b.lower_diameter)
                && same_length(a.upper_diameter, b.upper_diameter)
                && same_length(a.height, b.height)
        })
}

fn fusion_kind(label: &str, geometry: &Geometry) -> ToolKind {
    use ToolKind::*;

    match label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
        .as_str()
    {
        "flat end mill" | "flat_endmill" => {
            if geometry.corner_radius.is_some_and(|radius| radius > 0.0) {
                BullnoseEndmill
            } else if geometry.flutes == Some(1) {
                SingleFluteEndmill
            } else {
                FlatEndmill
            }
        }
        "single_flute_endmill" => SingleFluteEndmill,
        "ball end mill" | "ball_endmill" => BallEndmill,
        "bull nose end mill" | "bullnose_endmill" => BullnoseEndmill,
        "chamfer mill" | "engrave/chamfer mill" | "chamfer_mill" => ChamferMill,
        "face mill" | "face_mill" => FaceMill,
        "spot drill" | "spot_drill" => SpotDrill,
        "drill" => Drill,
        "tap" | "tap right hand" | "tap left hand" => Tap,
        "thread mill" | "thread_mill" => ThreadMill,
        "reamer" => Reamer,
        "boring bar" | "boring_bar" => BoringBar,
        "counter bore" | "counterbore" => Counterbore,
        "counter sink" | "countersink" => Countersink,
        "engraver" => Engraver,
        "slot mill" | "slot_mill" => SlotMill,
        "dovetail mill" | "dovetail" => Dovetail,
        "lollipop mill" | "lollipop" => Lollipop,
        "probe" => Probe,
        _ => Other,
    }
}

fn tool_material(fields: &Fields<'_, 3>) -> String {
    let material = fields
        .text(&["tool_material", "BMC", "material"])
        .filter(|material| !material.eq_ignore_ascii_case("mill generic"))
        .or_else(|| fields.text(&["grade", "GRADE"]))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if material.contains("cobalt") {
        "cobalt".into()
    } else if material.contains("hss")
        || material.contains("high speed steel")
        || material.contains("high-speed steel")
    {
        "hss".into()
    } else if material.contains("carbide") {
        "carbide".into()
    } else if matches!(material.as_str(), "" | "mill generic" | "unspecified") {
        "unknown".into()
    } else {
        material
    }
}

/// Write Fusion Tool Library JSON with embedded holders and source-unit presets.
pub fn export_fusion(library: &Library) -> Result<Value> {
    let tools: Result<Vec<_>> = library
        .tools
        .iter()
        .map(|tool| export_tool(library, tool))
        .collect();
    Ok(json!({ "name": library.name, "version": 1, "data": tools? }))
}

fn export_tool(library: &Library, tool: &Tool) -> Result<Value> {
    let holder = library.holder_for(tool);
    if holder.is_none() && tool.holder.is_some() {
        return Err(Error::Invalid(format!(
            "Tool '{}' refers to a missing holder.",
            tool.id
        )));
    }

    // Presets can include numbers expressed in the original Fusion length units.
    let unit = tool
        .source
        .original_unit
        .as_deref()
        .and_then(FusionUnit::read)
        .unwrap_or(FusionUnit::Millimeters);
    let geometry = &tool.geometry;
    let scale = unit.scale();
    let taper_angle = geometry
        .taper_angle
        .filter(|_| geometry.is_tapered_endmill(tool.kind));
    let (label, subtype, diameter, corner_radius, tip_diameter) = if let Some(angle) = taper_angle {
        let tip = geometry.tip_diameter.filter(|_| tool.max_cutting_diameter().is_some())
            .ok_or_else(|| Error::Invalid(format!(
                "Tool '{}' needs valid geometry.tip_diameter, geometry.taper_angle, and geometry.flute_length for Fusion tapered mill export.",
                tool.id
            )))?;
        let (subtype, dc, radius) = if tool.kind == ToolKind::BallEndmill {
            (
                "tapered_ball",
                tip * ball_cone_intercept_factor(angle),
                tip / 2.0,
            )
        } else {
            ("tapered_bull_nose", tip, 0.0)
        };
        ("tapered mill", Some(subtype), Some(dc), Some(radius), None)
    } else {
        let label = tool
            .source
            .original_type
            .as_deref()
            .filter(|label| fusion_kind(label, geometry) == tool.kind)
            .unwrap_or_else(|| canonical_fusion_kind(tool.kind));
        (
            label,
            None,
            geometry.diameter,
            geometry.corner_radius,
            geometry.tip_diameter,
        )
    };

    let mut output = Map::new();
    output.insert("guid".into(), json!(tool.id));
    output.insert("description".into(), json!(tool.name));
    output.insert("type".into(), json!(label));
    put(&mut output, "tapered-type", subtype);
    output.insert("unit".into(), json!(unit.name()));
    output.insert("BMC".into(), json!(tool.material));
    output.insert("GRADE".into(), json!("Mill Generic"));
    if let Some(number) = tool.number {
        output.insert("post-process".into(), json!({ "number": number }));
    }
    put(&mut output, "vendor", tool.vendor.as_ref());
    put(&mut output, "product-id", tool.product_id.as_ref());
    put(&mut output, "coating", tool.coating.as_ref());
    put(&mut output, "max-rpm", tool.max_rpm);
    if !tool.notes.is_empty() {
        output.insert("notes".into(), json!(tool.notes));
    }

    let mut fields = Map::new();
    for (key, value) in [
        ("DC", diameter),
        ("LCF", geometry.flute_length),
        ("LB", tool.stickout),
        ("OAL", geometry.overall_length),
        ("SFDM", geometry.shank_diameter),
        ("neck-diameter", geometry.neck_diameter),
        ("neck-length", geometry.neck_length),
        ("RE", corner_radius),
        ("tip-diameter", tip_diameter),
        ("TP", geometry.pitch),
        ("assemblyGaugeLength", tool.gauge_length),
    ] {
        put(&mut fields, key, value.map(|mm| mm / scale));
    }

    // LB is standard Fusion output. Reimporting the explicit value also preserves
    // whether it was recorded as an estimate.
    put(&mut fields, "stickout_mm", tool.stickout);
    let taper = match tool.kind {
        ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver => geometry
            .taper_angle
            .or(geometry.tip_angle.map(|angle| angle / 2.0)),
        _ => geometry.taper_angle,
    };
    put(&mut fields, "TA", taper);
    if matches!(tool.kind, ToolKind::Drill | ToolKind::SpotDrill) {
        put(&mut fields, "SIG", geometry.tip_angle);
    }
    put(&mut fields, "included_angle_deg", geometry.tip_angle);
    put(&mut fields, "NOF", geometry.flutes);
    put(&mut fields, "helix-angle", geometry.helix_angle);
    put(&mut fields, "thread-size", geometry.thread_size.as_ref());
    output.insert("geometry".into(), Value::Object(fields));

    if let Some(holder) = holder {
        output.insert("holder".into(), export_holder(holder, unit));
    }

    let mut extension = Map::new();
    let exported_kind = if subtype.is_some() {
        if tool.kind == ToolKind::BallEndmill {
            ToolKind::BallEndmill
        } else {
            ToolKind::FlatEndmill
        }
    } else {
        fusion_kind(label, geometry)
    };
    if exported_kind != tool.kind {
        extension.insert("kind".into(), json!(tool.kind));
    }
    put(&mut extension, "min_pitch_mm", geometry.min_pitch);
    put(&mut extension, "max_pitch_mm", geometry.max_pitch);
    if !tool.coolant_capabilities.is_empty() {
        extension.insert(
            "coolant_capabilities".into(),
            json!(tool.coolant_capabilities),
        );
    }
    if tool.stickout_is_estimate {
        extension.insert("stickout_is_estimate".into(), json!(true));
    }
    if let Some(overrides) = &tool.cutting_data_overrides {
        if overrides.get("presets").is_some_and(Value::is_array) {
            output.insert("start-values".into(), overrides.clone());
        } else {
            extension.insert("cutting_data_overrides".into(), overrides.clone());
        }
    }
    if !extension.is_empty() {
        output.insert("chipwise".into(), Value::Object(extension));
    }
    Ok(Value::Object(output))
}

fn export_holder(holder: &Holder, unit: FusionUnit) -> Value {
    let scale = unit.scale();
    let segments: Vec<_> = holder
        .segments
        .iter()
        .map(|segment| {
            json!({
                "height": segment.height / scale,
                "lower-diameter": segment.lower_diameter / scale,
                "upper-diameter": segment.upper_diameter / scale,
            })
        })
        .collect();
    let mut value = json!({
        "type": "holder",
        "guid": holder.id,
        "description": holder.name,
        "unit": unit.name(),
        "segments": segments,
    });
    if let Some(fields) = value.as_object_mut() {
        put(
            fields,
            "gaugeLength",
            holder.gauge_length.map(|mm| mm / scale),
        );
        put(fields, "spindle-taper", holder.spindle_taper.as_ref());
    }
    value
}

fn canonical_fusion_kind(kind: ToolKind) -> &'static str {
    use ToolKind::*;

    match kind {
        FlatEndmill | SingleFluteEndmill => "flat end mill",
        BallEndmill => "ball end mill",
        BullnoseEndmill => "bull nose end mill",
        ChamferMill => "chamfer mill",
        FaceMill => "face mill",
        SpotDrill => "spot drill",
        Drill => "drill",
        Tap => "tap right hand",
        ThreadMill => "thread mill",
        Reamer => "reamer",
        BoringBar => "boring bar",
        Counterbore => "counter bore",
        Countersink => "counter sink",
        Engraver => "engrave/chamfer mill",
        SlotMill => "slot mill",
        Dovetail => "dovetail mill",
        Lollipop => "lollipop mill",
        Probe => "probe",
        Other => "other",
    }
}

struct Fields<'a, const N: usize>([Option<&'a Map<String, Value>>; N]);

impl<'a, const N: usize> Fields<'a, N> {
    fn find<T>(&self, aliases: &[&str], parse: impl Fn(&str, &Value) -> Option<T>) -> Option<T> {
        self.0
            .iter()
            .flatten()
            .find_map(|fields| aliases.iter().find_map(|key| parse(key, fields.get(*key)?)))
    }

    fn text(&self, aliases: &[&str]) -> Option<String> {
        self.find(aliases, |_, value| {
            if let Some(text) = value.as_str() {
                let text = text.trim();
                return (!text.is_empty()).then(|| text.to_owned());
            }
            value.is_number().then(|| value.to_string())
        })
    }

    fn number(&self, aliases: &[&str]) -> Option<f64> {
        self.find(aliases, |_, value| numeric(value))
    }

    fn integer(&self, aliases: &[&str]) -> Option<u32> {
        let value = self.number(aliases)?;
        (value.fract() == 0.0 && value >= 0.0 && value <= u32::MAX as f64).then_some(value as u32)
    }

    fn length(&self, aliases: &[&str], unit: Option<FusionUnit>) -> Option<f64> {
        self.find(aliases, |key, value| {
            let scale = if key.ends_with("_mm") {
                1.0
            } else {
                unit?.scale()
            };
            let mm = numeric(value)? * scale;
            mm.is_finite().then_some(mm)
        })
    }
}

fn numeric(value: &Value) -> Option<f64> {
    let value = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    value.is_finite().then_some(value)
}

fn put<T: serde::Serialize>(object: &mut Map<String, Value>, key: &str, value: Option<T>) {
    if let Some(value) = value {
        object.insert(key.into(), json!(value));
    }
}
