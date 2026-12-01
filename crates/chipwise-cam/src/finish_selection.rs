//! Workbench finishing selection, expressed using stable STEP picks.

use crate::Part;
use chipwise_camcore::select::{Avoid, AvoidGeometry, ToolContainment};
use chipwise_geom::FaceId;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;

pub fn supports_kind(kind: &str) -> bool {
    matches!(
        kind,
        "parallel_finish" | "waterline_finish" | "scallop_finish"
    )
}

const SETTINGS: &[&str] = &[
    "boundary",
    "containment",
    "avoid",
    "height",
    "slope_from_deg",
    "slope_to_deg",
];

// Swarf, floor and rest patterns take centre rectangles and selection limits.
fn supports_setting(kind: &str, key: &str) -> bool {
    supports_kind(kind)
        || (matches!(kind, "swarf_finish" | "flat_finish")
            || crate::operation_targets::rest_kind(kind))
            && key != "boundary"
}

/// Check the saved restrictions before generating any cutting motion. Return
/// every offending setting so one reset can recover even a multiply-invalid file.
pub fn issues<'a>(
    kind: &str,
    part: Option<&Part>,
    get: impl Fn(&str) -> Option<&'a Value>,
) -> Vec<(&'static str, String)> {
    let value = |key: &str| {
        get(key)
            .filter(|v| !v.is_null())
            .or_else(|| get(slope_alias(key)).filter(|v| !v.is_null()))
    };
    let both_boundaries = value("boundary").is_some() && value("containment").is_some();
    let reversed_slope = value("slope_from_deg")
        .and_then(Value::as_f64)
        .zip(value("slope_to_deg").and_then(Value::as_f64))
        .is_some_and(|(min, max)| min > max);
    SETTINGS
        .iter()
        .filter_map(|&key| {
            let value = value(key)?;
            let alias = slope_alias(key);
            let message =
                if alias != key && get(alias).is_some_and(|a| get(key).is_some_and(|b| a != b)) {
                    format!("Conflicting saved values for {alias}.")
                } else if kind == "outside_profile" && key == "containment" {
                    "Contour containment is unsupported. Contour follows the selected walls.".into()
                } else if !supports_setting(kind, key) {
                    format!("{kind} does not support {key}.")
                } else if both_boundaries && matches!(key, "boundary" | "containment") {
                    "An operation can have only one boundary.".into()
                } else if reversed_slope && matches!(key, "slope_from_deg" | "slope_to_deg") {
                    "The minimum finishing slope exceeds the maximum.".into()
                } else {
                    validate_setting(kind, key, value, part).err()?
                };
            Some((key, message))
        })
        .collect()
}

pub fn native_key(key: &str) -> &str {
    match key {
        "slopeMin" => "slope_from_deg",
        "slopeMax" => "slope_to_deg",
        key => key,
    }
}

pub fn normalize_slopes(overrides: &mut serde_json::Map<String, Value>) {
    for native in ["slope_from_deg", "slope_to_deg"] {
        let alias = slope_alias(native);
        if !overrides.contains_key(native)
            && let Some(value) = overrides.remove(alias)
        {
            overrides.insert(native.into(), value);
        }
    }
}

pub fn slope_alias(key: &str) -> &str {
    match key {
        "slope_from_deg" => "slopeMin",
        "slope_to_deg" => "slopeMax",
        key => key,
    }
}

fn validate_setting(
    kind: &str,
    key: &str,
    value: &Value,
    part: Option<&Part>,
) -> Result<(), String> {
    let invalid = |err| format!("Invalid {key}: {err}");
    match key {
        "boundary" if !value.is_object() => Err(format!("Supply one {key} object.")),
        "boundary" => {
            let boundary = BoundarySpec::deserialize(value).map_err(invalid)?;
            boundary.validate()?;
            if let (Some(part), BoundarySource::EdgeLoop { edges }) = (part, &boundary.source) {
                part.edge_loop(edges)?;
            }
            Ok(())
        }
        "height" => height_range(kind, value).map(|_| ()),
        "avoid"
            if !value
                .as_array()
                .is_some_and(|zones| zones.iter().all(Value::is_object)) =>
        {
            Err("Supply avoid zones as a list of objects.".into())
        }
        "avoid" => Vec::<AvoidSpec>::deserialize(value)
            .map_err(invalid)?
            .into_iter()
            .try_for_each(|zone| zone.checked(part).map(|_| ())),
        "containment" => {
            let bounds = ["minX", "maxX", "minY", "maxY"].map(|field| value[field].as_f64());
            if matches!(bounds, [Some(a), Some(b), Some(c), Some(d)] if a < b && c < d) {
                Ok(())
            } else {
                Err("Containment needs ordered X and Y bounds.".into())
            }
        }
        _ if value
            .as_f64()
            .is_some_and(|angle| (0.0..=90.0).contains(&angle)) =>
        {
            Ok(())
        }
        _ => Err("Finishing slope must be between 0 and 90 degrees.".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundarySpec {
    pub source: BoundarySource,
    pub mode: ToolContainment,
    #[serde(default)]
    pub offset: f64,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BoundarySource {
    Rectangle {
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    },
    EdgeLoop {
        edges: Vec<String>,
    },
    Silhouette {},
}

impl BoundarySpec {
    pub fn validate(&self) -> Result<(), String> {
        if !self.offset.is_finite() {
            return Err("Boundary offset must be finite.".into());
        }
        match &self.source {
            BoundarySource::Rectangle {
                min_x,
                max_x,
                min_y,
                max_y,
            } if !(min_x < max_x && min_y < max_y) => {
                Err("Boundary rectangle needs ordered X and Y bounds.".into())
            }
            BoundarySource::EdgeLoop { edges } => {
                if edges.is_empty()
                    || edges.iter().any(|edge| pick_id(edge, "edge-").is_none())
                    || edges.iter().collect::<BTreeSet<_>>().len() != edges.len()
                {
                    return Err("Pick distinct edge IDs forming one closed boundary loop.".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeightSpec {
    pub bottom: Option<f64>,
    pub top: Option<f64>,
}

impl HeightSpec {
    pub fn range(&self) -> Result<(f64, f64), String> {
        if self.bottom.is_none() && self.top.is_none() {
            return Err("Height needs a bottom or a top.".into());
        }
        let range = (
            self.bottom.unwrap_or(-f64::MAX),
            self.top.unwrap_or(f64::MAX),
        );
        if range.0 > range.1 {
            return Err("Height bottom must be at or below the top.".into());
        }
        Ok(range)
    }
}

pub(crate) fn height_range(kind: &str, value: &Value) -> Result<(f64, f64), String> {
    let invalid = |err| format!("Invalid height: {err}");
    let height = if kind == "flat_finish" && value.is_array() {
        // Native floor jobs stored height as [bottom, top].
        let (bottom, top) = <(f64, f64)>::deserialize(value).map_err(invalid)?;
        HeightSpec {
            bottom: Some(bottom),
            top: Some(top),
        }
    } else if value.is_object() {
        HeightSpec::deserialize(value).map_err(invalid)?
    } else {
        return Err("Supply one height object.".into());
    };
    height.range()
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum AvoidSpec {
    Faces {
        name: String,
        faces: Vec<String>,
        #[serde(default)]
        clearance: f64,
    },
    Geometry(Avoid),
}

fn pick_id(id: &str, prefix: &str) -> Option<u32> {
    let digits = id.strip_prefix(prefix)?;
    let index: u32 = digits.parse().ok()?;
    (index.to_string() == digits).then_some(index)
}

impl AvoidSpec {
    pub fn resolve(self, part: &Part) -> Result<Avoid, String> {
        self.checked(Some(part))
    }

    fn checked(self, part: Option<&Part>) -> Result<Avoid, String> {
        let zone = match self {
            Self::Faces {
                name,
                faces,
                clearance,
            } => {
                let faces = faces
                    .iter()
                    .map(|face| {
                        pick_id(face, "face-").map(FaceId).ok_or_else(|| {
                            format!("Avoid zone {name:?} has invalid face ID {face:?}.")
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Avoid {
                    name,
                    clearance,
                    geometry: AvoidGeometry::Faces(faces),
                }
            }
            Self::Geometry(zone) => zone,
        };
        if zone.name.trim().is_empty() || !zone.clearance.is_finite() || zone.clearance < 0. {
            return Err("Each avoid zone needs a name and a nonnegative clearance.".into());
        }
        match &zone.geometry {
            AvoidGeometry::Faces(faces) => {
                if faces.is_empty()
                    || part.is_some_and(|part| {
                        faces.iter().any(|id| {
                            !part.analysis["faces"].as_array().is_some_and(|rows| {
                                rows.iter()
                                    .any(|face| face["id"].as_u64() == Some(u64::from(id.0)))
                            })
                        })
                    })
                {
                    return Err(format!(
                        "Select existing part faces for avoid zone {:?}.",
                        zone.name
                    ));
                }
            }
            AvoidGeometry::Boundary { contour, .. } if !contour.is_closed() => {
                return Err(format!(
                    "Avoid zone {:?} needs a closed contour.",
                    zone.name
                ));
            }
            AvoidGeometry::Volume(mesh) if !mesh.is_closed() => {
                return Err(format!("Avoid zone {:?} needs a closed volume.", zone.name));
            }
            _ => {}
        }
        Ok(zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floor_accepts_native_selection_limits() {
        let selection = json!({
            "containment": {"minX": 0, "maxX": 10, "minY": 0, "maxY": 10},
            "height": [-5, 0],
            "avoid": [{"name": "Island", "geometry": {"faces": [0]}}],
            "slope_from_deg": 0,
            "slope_to_deg": 5,
        });
        assert!(issues("flat_finish", None, |key| selection.get(key)).is_empty());
        assert_eq!(
            height_range("flat_finish", &selection["height"]),
            Ok((-5., 0.))
        );
        assert!(height_range("parallel_finish", &selection["height"]).is_err());
    }
}
