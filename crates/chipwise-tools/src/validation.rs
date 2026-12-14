use crate::{
    Geometry, Holder, HolderRef, Library, Tool, ToolKind, SCHEMA_VERSION,
    TAPERED_DIAMETER_TOLERANCE_MM,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    pub tool_id: Option<String>,
    pub field: String,
    pub message: String,
    pub fix_hint: String,
}

impl Issue {
    pub fn error(
        tool_id: Option<&str>,
        field: &str,
        message: impl Into<String>,
        fix_hint: impl Into<String>,
    ) -> Self {
        Self::new(Severity::Error, tool_id, field, message, fix_hint)
    }

    pub fn warning(
        tool_id: Option<&str>,
        field: &str,
        message: impl Into<String>,
        fix_hint: impl Into<String>,
    ) -> Self {
        Self::new(Severity::Warning, tool_id, field, message, fix_hint)
    }

    fn new(
        severity: Severity,
        tool_id: Option<&str>,
        field: &str,
        message: impl Into<String>,
        fix_hint: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            tool_id: tool_id.map(str::to_owned),
            field: field.to_owned(),
            message: message.into(),
            fix_hint: fix_hint.into(),
        }
    }
}

pub fn validate(library: &Library) -> Vec<Issue> {
    let mut issues = Vec::new();
    if library.schema_version != SCHEMA_VERSION {
        issues.push(Issue::error(
            None,
            "schema_version",
            format!(
                "Tool library version {} is unsupported.",
                library.schema_version
            ),
            format!("Use a tool library with schema version {SCHEMA_VERSION}."),
        ));
    }
    if library.name.trim().is_empty() {
        issues.push(Issue::error(
            None,
            "name",
            "The library has no name.",
            "Enter a name for this library.",
        ));
    }

    let mut holder_ids = HashSet::new();
    let mut duplicate_holder_ids = HashSet::new();
    for (index, holder) in library.holders.iter().enumerate() {
        let field = format!("holders[{index}]");
        if !holder_ids.insert(holder.id.as_str()) {
            duplicate_holder_ids.insert(holder.id.as_str());
            issues.push(Issue::error(
                None,
                &format!("{field}.id"),
                format!("Holder ID '{}' is used more than once.", holder.id),
                "Share one holder record or give each different holder its own ID.",
            ));
        }
        issues.extend(validate_holder(holder, None, &field));
    }

    let mut tool_ids = HashMap::new();
    let mut numbers = HashMap::new();
    for tool in &library.tools {
        *tool_ids.entry(tool.id.as_str()).or_insert(0) += 1;
        if let Some(number) = tool.number {
            *numbers.entry(number).or_insert(0) += 1;
        }
    }
    for tool in &library.tools {
        let id = Some(tool.id.as_str());
        if tool_ids[tool.id.as_str()] > 1 {
            issues.push(Issue::error(
                id,
                "id",
                format!("Tool ID '{}' is used more than once.", tool.id),
                "Give each tool a different stable ID.",
            ));
        }
        if let Some(number) = tool.number {
            if numbers[&number] > 1 {
                issues.push(Issue::error(
                    id,
                    "number",
                    format!("More than one tool is assigned T{number}."),
                    "Assign a different T number to one of these tools.",
                ));
            }
        }
        issues.extend(validate_tool(tool));
        match &tool.holder {
            Some(HolderRef::Inline(holder)) => issues.extend(validate_holder(holder, id, "holder")),
            Some(HolderRef::Id(holder_id)) if duplicate_holder_ids.contains(holder_id.as_str()) => {
                issues.push(Issue::error(
                    id,
                    "holder",
                    format!("Holder ID '{holder_id}' matches several holders."),
                    "Use a unique holder ID for this tool.",
                ));
            }
            Some(HolderRef::Id(holder_id)) if library.holder_for(tool).is_none() => {
                issues.push(Issue::error(
                    id,
                    "holder",
                    format!("Holder '{holder_id}' is missing from the library."),
                    "Add the holder or select an existing holder.",
                ));
            }
            Some(HolderRef::Id(_)) => {}
            None => issues.push(Issue::warning(
                id,
                "holder",
                "The tool has no holder profile.",
                "Add the installed holder if you need to check clearance around it.",
            )),
        }
    }
    issues
}

pub(crate) fn validate_holder(holder: &Holder, id: Option<&str>, path: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    if holder.id.trim().is_empty() {
        issues.push(Issue::error(
            id,
            &format!("{path}.id"),
            "The holder has no ID.",
            "Enter a stable ID for this holder.",
        ));
    }
    for (index, segment) in holder.segments.iter().enumerate() {
        for (field, label, value) in [
            ("lower_diameter", "lower diameter", segment.lower_diameter),
            ("upper_diameter", "upper diameter", segment.upper_diameter),
            ("height", "height", segment.height),
        ] {
            dimension(
                &mut issues,
                id,
                &format!("{path}.segments[{index}].{field}"),
                &format!("Holder segment {} {label}", index + 1),
                Some(value),
            );
        }
    }
    if holder.segments.is_empty() {
        issues.push(Issue::warning(
            id,
            &format!("{path}.segments"),
            "The holder has no collision dimensions.",
            "Enter the holder's diameters and heights to check whether it clears an opening.",
        ));
    }
    dimension(
        &mut issues,
        id,
        &format!("{path}.gauge_length"),
        "Holder gauge length",
        holder.gauge_length,
    );
    issues
}

fn validate_tool(tool: &Tool) -> Vec<Issue> {
    let mut issues = Vec::new();
    let id = Some(tool.id.as_str());
    for (field, label, text) in [
        ("id", "stable ID", &tool.id),
        ("name", "name", &tool.name),
        ("material", "cutting material", &tool.material),
    ] {
        if text.trim().is_empty() {
            issues.push(Issue::error(
                id,
                field,
                format!("The tool has no {label}."),
                format!("Enter the tool's {label}."),
            ));
        }
    }
    let geometry = &tool.geometry;
    for (field, label, value) in [
        ("geometry.diameter", "Cutter diameter", geometry.diameter),
        (
            "geometry.flute_length",
            "Flute length",
            geometry.flute_length,
        ),
        (
            "geometry.overall_length",
            "Overall length",
            geometry.overall_length,
        ),
        (
            "geometry.shank_diameter",
            "Shank diameter",
            geometry.shank_diameter,
        ),
        (
            "geometry.neck_diameter",
            "Neck diameter",
            geometry.neck_diameter,
        ),
        ("geometry.neck_length", "Neck length", geometry.neck_length),
        ("geometry.pitch", "Thread pitch", geometry.pitch),
        (
            "geometry.min_pitch",
            "Minimum thread pitch",
            geometry.min_pitch,
        ),
        (
            "geometry.max_pitch",
            "Maximum thread pitch",
            geometry.max_pitch,
        ),
        ("stickout", "Stickout", tool.stickout),
        ("gauge_length", "Assembly gauge length", tool.gauge_length),
    ] {
        dimension(&mut issues, id, field, label, value);
    }
    if tool
        .max_rpm
        .is_some_and(|rpm| !rpm.is_finite() || rpm <= 0.0)
    {
        issues.push(Issue::error(
            id,
            "max_rpm",
            "Maximum tool speed must be greater than zero.",
            "Enter the tool manufacturer's speed limit in RPM.",
        ));
    }
    if geometry.diameter.is_none()
        && !geometry.is_tapered_endmill(tool.kind)
        && !matches!(tool.kind, ToolKind::Other | ToolKind::Probe)
    {
        issues.push(Issue::warning(
            id,
            "geometry.diameter",
            "The cutter diameter is unknown.",
            "Measure the cutter before using it for feature selection.",
        ));
    }
    if tool.stickout_is_estimate {
        issues.push(Issue::warning(
            id,
            "stickout",
            "Stickout is estimated from the tool's catalog dimensions.",
            "Measure from the installed holder face to the tool tip.",
        ));
    }

    if matches!((geometry.neck_diameter, geometry.shank_diameter), (Some(neck), Some(shank)) if neck > shank)
    {
        issues.push(Issue::error(
            id,
            "geometry.neck_diameter",
            "The neck is wider than the shank.",
            "Check the neck and shank diameters.",
        ));
    }
    if geometry.neck_length.is_some() != geometry.neck_diameter.is_some() {
        issues.push(Issue::warning(
            id,
            "geometry.neck_length",
            "Neck clearance needs both a diameter and a length.",
            "Measure the diameter and axial length of the relief behind the flutes.",
        ));
    }
    if matches!((tool.stickout, geometry.overall_length), (Some(stickout), Some(overall)) if stickout > overall)
    {
        issues.push(Issue::error(
            id,
            "stickout",
            "Stickout is longer than the entire cutter.",
            "Check the overall length and the installed length below the holder.",
        ));
    }
    if matches!((tool.gauge_length, tool.measured_stickout()), (Some(gauge), Some(stickout)) if gauge < stickout)
    {
        issues.push(Issue::error(
            id,
            "gauge_length",
            "The assembly gauge length is shorter than the measured stickout.",
            "Check the two lengths on the installed assembly.",
        ));
    }
    if matches!((geometry.flute_length, geometry.overall_length), (Some(flutes), Some(overall)) if flutes > overall)
    {
        issues.push(Issue::error(
            id,
            "geometry.flute_length",
            "The flutes are longer than the entire cutter.",
            "Check the cutting length and the overall length.",
        ));
    }
    if geometry.flutes == Some(0) && !matches!(tool.kind, ToolKind::Other | ToolKind::Probe) {
        issues.push(Issue::error(
            id,
            "geometry.flutes",
            "The cutter has zero flutes.",
            "Enter the number of cutting edges.",
        ));
    }
    validate_cutting_geometry(tool.kind, geometry, id, &mut issues);
    issues
}

fn validate_cutting_geometry(
    kind: ToolKind,
    geometry: &Geometry,
    id: Option<&str>,
    issues: &mut Vec<Issue>,
) {
    let tapered = geometry.is_tapered_endmill(kind);
    let radius_diameter = if kind == ToolKind::BallEndmill {
        geometry.ball_diameter()
    } else if tapered {
        geometry.tapered_cutting_diameter(kind)
    } else {
        geometry.diameter
    };
    if let Some(radius) = geometry.corner_radius {
        if !radius.is_finite()
            || radius < 0.0
            || radius_diameter.is_some_and(|diameter| radius > diameter / 2.0 + 1e-9)
        {
            issues.push(Issue::error(
                id,
                "geometry.corner_radius",
                "The corner radius must be between zero and half the cutter diameter.",
                "Check the cutter diameter and corner radius.",
            ));
        }
    }
    if kind == ToolKind::BallEndmill
        && radius_diameter.is_some_and(|diameter| {
            geometry
                .corner_radius
                .map_or(!tapered, |radius| (radius - diameter / 2.0).abs() > 1e-6)
        })
    {
        issues.push(Issue::warning(
            id,
            "geometry.corner_radius",
            "A ball end mill should have a corner radius equal to half its diameter.",
            "Confirm the cutter is a ball end mill and enter its ball radius.",
        ));
    }
    let point = matches!(kind, ToolKind::Drill | ToolKind::SpotDrill);
    if let Some(angle) = geometry.tip_angle {
        let lower_bound = if kind == ToolKind::Drill { 30.0 } else { 0.0 };
        if !angle.is_finite() || angle <= lower_bound || angle > 180.0 || (!point && angle == 180.0)
        {
            issues.push(Issue::error(
                id,
                "geometry.tip_angle",
                format!(
                    "The tip angle is outside the supported range for a {}.",
                    kind.label()
                ),
                "Enter the full included angle in degrees from the cutter drawing.",
            ));
        }
    } else if point {
        issues.push(Issue::warning(
            id,
            "geometry.tip_angle",
            format!("The {} has no point angle.", kind.label()),
            "Enter the included point angle in degrees.",
        ));
    }
    for (field, label, angle, max) in [
        (
            "geometry.taper_angle",
            "Taper angle",
            geometry.taper_angle,
            90.0,
        ),
        (
            "geometry.helix_angle",
            "Helix angle",
            geometry.helix_angle,
            90.0,
        ),
    ] {
        if angle.is_some_and(|angle| !angle.is_finite() || angle < 0.0 || angle >= max) {
            issues.push(Issue::error(
                id,
                field,
                format!("{label} must be at least zero and less than {max} degrees."),
                "Check the angle on the cutter drawing.",
            ));
        }
    }
    if tapered {
        validate_tapered_endmill(kind, geometry, id, issues);
    } else if let Some(tip) = geometry.tip_diameter {
        if !tip.is_finite() || tip < 0.0 || geometry.diameter.is_some_and(|diameter| tip > diameter)
        {
            issues.push(Issue::error(
                id,
                "geometry.tip_diameter",
                "The tip diameter must be between zero and the cutter diameter.",
                "Check the small diameter at the end of the tip.",
            ));
        }
    }
    match (geometry.min_pitch, geometry.max_pitch) {
        (Some(min), Some(max)) if min > max => issues.push(Issue::error(
            id,
            "geometry.max_pitch",
            "Maximum thread pitch is smaller than minimum thread pitch.",
            "Check the pitch range on the cutter drawing.",
        )),
        (Some(_), None) | (None, Some(_)) => issues.push(Issue::error(
            id,
            "geometry.max_pitch",
            "The thread pitch range has only one endpoint.",
            "Enter both the minimum and maximum supported pitches.",
        )),
        _ => {}
    }
    if kind == ToolKind::Tap {
        if geometry.pitch.is_none() {
            issues.push(Issue::error(
                id,
                "geometry.pitch",
                "The tap has no thread pitch.",
                "Enter the thread pitch in millimeters.",
            ));
        }
        if geometry
            .thread_size
            .as_deref()
            .is_none_or(|size| size.trim().is_empty())
        {
            issues.push(Issue::error(
                id,
                "geometry.thread_size",
                "The tap has no thread size.",
                "Enter the tap's nominal thread size, such as M6.",
            ));
        }
    }
}

fn validate_tapered_endmill(
    kind: ToolKind,
    geometry: &Geometry,
    id: Option<&str>,
    issues: &mut Vec<Issue>,
) {
    let ball = kind == ToolKind::BallEndmill;
    let tip_hint = if ball {
        "Enter the ball nose diameter (twice its radius) from the cutter drawing."
    } else {
        "Enter the diameter across the flat tip from the cutter drawing."
    };
    let tip_valid = match geometry.tip_diameter {
        None => {
            issues.push(Issue::error(
                id,
                "geometry.tip_diameter",
                "A tapered end mill requires geometry.tip_diameter.",
                tip_hint,
            ));
            false
        }
        Some(tip) if !tip.is_finite() || tip < 0.0 || (ball && tip == 0.0) => {
            let message = if ball {
                "A tapered ball end mill requires a positive geometry.tip_diameter."
            } else {
                "A tapered flat end mill requires a nonnegative geometry.tip_diameter."
            };
            issues.push(Issue::error(id, "geometry.tip_diameter", message, tip_hint));
            false
        }
        Some(_) => true,
    };
    let Some(length) = geometry.flute_length else {
        issues.push(Issue::error(
            id,
            "geometry.flute_length",
            "A tapered end mill requires geometry.flute_length.",
            "Enter the axial length from the tool tip to the end of the cutting flutes.",
        ));
        return;
    };
    if !tip_valid
        || !length.is_finite()
        || length <= 0.0
        || geometry.taper_angle.is_some_and(|angle| angle >= 90.0)
    {
        return;
    }
    let Some(expected) = geometry.tapered_cutting_diameter(kind) else {
        issues.push(Issue::error(
            id,
            "geometry.flute_length",
            "The tapered geometry must reach the end of the nose and give a finite positive cutting diameter at the flute end.",
            "Check the flute length, tip diameter, and taper angle on the cutter drawing.",
        ));
        return;
    };
    let tolerance = TAPERED_DIAMETER_TOLERANCE_MM;
    if geometry.diameter.is_some_and(|diameter| {
        diameter.is_finite()
            && diameter > 0.0
            && !(expected - tolerance..=expected + tolerance).contains(&diameter)
    }) {
        issues.push(Issue::error(
            id,
            "geometry.diameter",
            format!("geometry.diameter must agree within {tolerance} mm with the {expected:.6} mm flute-end diameter defined by geometry.tip_diameter, geometry.taper_angle, and geometry.flute_length."),
            "Correct the dimensions or omit geometry.diameter to compute it from the profile.",
        ));
    }
}

fn dimension(
    issues: &mut Vec<Issue>,
    id: Option<&str>,
    field: &str,
    label: &str,
    value: Option<f64>,
) {
    if value.is_some_and(|value| !value.is_finite() || value <= 0.0) {
        issues.push(Issue::error(
            id,
            field,
            format!("{label} must be greater than zero."),
            "Enter a positive measurement in millimeters.",
        ));
    }
}
