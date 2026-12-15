//! Authored holemaking geometry and its resolved, ordered site provenance.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AxialSelection {
    pub mode: AxialMode,
    pub range: Option<DiameterRange>,
    pub tolerance_mm: Option<f64>,
    pub same_depth: bool,
    pub same_top: bool,
    pub auto_merge: bool,
    pub top_reference: Option<AxialSpan>,
    pub bottom_reference: Option<AxialSpan>,
    pub order: AxialOrder,
    pub reverse: bool,
    pub check_occlusions: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub containment: Vec<crate::GeometryChain>,
    pub exclude: Vec<String>,
    pub points: Vec<AxialPoint>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AxialMode {
    #[default]
    Faces,
    SameDiameter,
    DiameterRange,
    All,
    Points,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AxialSpan {
    Segment,
    Hole,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AxialOrder {
    #[default]
    Selection,
    ShortestDistance,
    InsideOut,
    X,
    Y,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiameterRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AxialPoint {
    pub id: String,
    /// Fixed coordinates in the owning operation frame, in millimeters.
    pub position: [f64; 3],
    /// Signed tip height in the same frame.
    pub bottom_z: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AxialSite {
    pub id: String,
    pub feature: Option<String>,
    pub faces: Vec<u64>,
    pub center: [f64; 2],
    pub diameter: Option<f64>,
    pub segment_top_z: Option<f64>,
    pub segment_bottom_z: Option<f64>,
    pub hole_top_z: Option<f64>,
    pub hole_bottom_z: Option<f64>,
    pub top_z: f64,
    pub bottom_z: f64,
    pub seed_ids: Vec<String>,
}
