//! Workbench finishing selection, expressed using stable STEP picks.

use crate::Part;
use chipwise_camcore::select::{Avoid, AvoidGeometry, ToolContainment};
use chipwise_geom::FaceId;
use serde::Deserialize;
use std::collections::BTreeSet;

pub fn supports_kind(kind: &str) -> bool {
    matches!(
        kind,
        "parallel_finish" | "waterline_finish" | "scallop_finish"
    )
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
                    || faces.iter().any(|id| {
                        !part.analysis["faces"].as_array().is_some_and(|rows| {
                            rows.iter()
                                .any(|face| face["id"].as_u64() == Some(u64::from(id.0)))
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
