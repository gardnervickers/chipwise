use serde::{Deserialize, Serialize};

pub(crate) type Point = [f64; 3];

pub(crate) fn rounded(value: f64) -> f64 {
    let value = (value * 1000.0).round() / 1000.0;
    if value == 0.0 { 0.0 } else { value }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Direction {
    #[serde(rename = "+Z")]
    Top,
    #[serde(rename = "-Z")]
    Bottom,
    #[serde(rename = "+X")]
    Right,
    #[serde(rename = "-X")]
    Left,
    #[serde(rename = "+Y")]
    Back,
    #[serde(rename = "-Y")]
    Front,
}

impl Direction {
    pub(crate) const ALL: [Self; 6] = [
        Self::Top,
        Self::Bottom,
        Self::Right,
        Self::Left,
        Self::Back,
        Self::Front,
    ];

    pub(crate) fn axis(self) -> usize {
        match self {
            Self::Top | Self::Bottom => 2,
            Self::Right | Self::Left => 0,
            Self::Back | Self::Front => 1,
        }
    }

    pub(crate) fn sign(self) -> f64 {
        match self {
            Self::Top | Self::Right | Self::Back => 1.0,
            _ => -1.0,
        }
    }

    pub(crate) fn vector(self) -> Point {
        let mut vector = [0.0; 3];
        vector[self.axis()] = self.sign();
        vector
    }

    pub(crate) fn aligned(vector: Point) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|dir| vector[dir.axis()] * dir.sign() >= 0.9999)
    }

    pub(crate) fn opposite(self) -> Self {
        Self::ALL[self as usize ^ 1]
    }

    pub fn label(self) -> &'static str {
        ["+Z", "-Z", "+X", "-X", "+Y", "-Y"][self as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub xyz_mm: Point,
    pub face_ids: Vec<usize>,
}

impl Location {
    pub(crate) fn new(point: Point, mut face_ids: Vec<usize>) -> Self {
        face_ids.sort_unstable();
        face_ids.dedup();
        Self {
            xyz_mm: point.map(rounded),
            face_ids,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub location: Location,
    pub confidence: Confidence,
    pub method: String,
}

impl Evidence {
    pub(crate) fn new(
        point: Point,
        faces: Vec<usize>,
        confidence: Confidence,
        method: &str,
    ) -> Self {
        Self {
            location: Location::new(point, faces),
            confidence,
            method: method.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub value_mm: f64,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Ok,
    Warnings,
    Blockers,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub verdict: Verdict,
    pub findings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub severity: Verdict,
    pub message: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Units {
    pub declared: Option<String>,
    pub mm_per_step_unit: Option<f64>,
    pub converted_to_mm: bool,
    pub looks_like_inches: bool,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub min_mm: Point,
    pub max_mm: Point,
    pub size_mm: Point,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliverEdge {
    pub edge_id: usize,
    pub length: Measurement,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TinyFace {
    pub area_mm2: f64,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub units: Units,
    pub bbox: BoundingBox,
    pub volume_mm3: Option<f64>,
    pub solid_count: usize,
    pub closed: bool,
    pub manifold: bool,
    pub planar_loop_fault_face_ids: Vec<usize>,
    pub failed_tessellation_face_ids: Vec<usize>,
    pub limited_tessellation_face_ids: Vec<usize>,
    pub tiny_faces: Vec<TinyFace>,
    pub sliver_edges: Vec<SliverEdge>,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Corner {
    pub radius_mm: f64,
    pub max_tool_diameter_mm: f64,
    pub direction: Option<Direction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Corners {
    pub vertical: Vec<Corner>,
    pub floor: Vec<Corner>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepestPocket {
    pub feature_id: String,
    pub depth_mm: f64,
    pub opening_width_mm: f64,
    pub depth_to_width: f64,
    pub direction: Direction,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thickness {
    pub wall: Option<Measurement>,
    pub floor: Option<Measurement>,
    pub thin_wall_below_mm: f64,
    pub thin_floor_below_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleEnd {
    Through,
    Blind,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoleMouth {
    pub kind: MouthKind,
    pub diameter_mm: f64,
    pub depth_mm: f64,
    pub included_angle_deg: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouthKind {
    Counterbore,
    Spotface,
    Countersink,
    Chamfer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadBasis {
    TapDrillDiameter,
    NominalMajorDiameter,
    AuthoredThread,
}

/// Hand stated by the model independently of the thread's size provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadHand {
    Right,
    Left,
    Conflicting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadGuess {
    pub designation: String,
    pub basis: ThreadBasis,
    pub confidence: Confidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub major_diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tap_drill_diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_depth_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<ThreadHand>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HolePosition {
    pub feature_id: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HoleGroup {
    pub count: usize,
    pub diameter_mm: f64,
    pub depth_mm: f64,
    pub axis_into_part: Point,
    pub end: HoleEnd,
    pub mouth: Vec<HoleMouth>,
    pub positions: Vec<HolePosition>,
    pub thread_guess: Option<ThreadGuess>,
    pub fit_hint: Option<String>,
    pub circular_pocket: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectionCoverage {
    pub direction: Direction,
    pub reachable_area_mm2: f64,
    pub reachable_percent: f64,
    pub reachable_face_ids: Vec<usize>,
    pub partially_reachable_face_ids: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reachability {
    pub directions: Vec<DirectionCoverage>,
    pub undercut_faces: Vec<Location>,
    pub unevaluated_face_ids: Vec<usize>,
    pub tessellated_area_mm2: f64,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedDirection {
    pub direction: Direction,
    pub score: f64,
    pub reachable_percent: f64,
    pub flat_support_percent: f64,
    pub feature_count: usize,
    pub support_face_ids: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Setup {
    pub direction: Direction,
    pub covers_feature_ids: Vec<String>,
    pub covers_face_ids: Vec<usize>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupPlan {
    pub ranked_directions: Vec<RankedDirection>,
    pub first: Setup,
    pub second: Option<Setup>,
    pub flip_needed: bool,
    pub remaining_feature_ids: Vec<String>,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureKind {
    Pocket,
    Slot,
    Corner,
    FloorFillet,
    Hole,
    Region3d,
    Chamfer,
}

impl FeatureKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Pocket => "pocket",
            Self::Slot => "slot",
            Self::Corner => "corner",
            Self::FloorFillet => "floor fillet",
            Self::Hole => "hole",
            Self::Region3d => "3D region",
            Self::Chamfer => "chamfer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Dimensions {
    pub width_mm: Option<f64>,
    pub length_mm: Option<f64>,
    pub depth_mm: Option<f64>,
    pub diameter_mm: Option<f64>,
    pub radius_mm: Option<f64>,
    pub angle_deg: Option<f64>,
    pub surface_area_mm2: Option<f64>,
    pub axis: Option<Point>,
    pub hole_end: Option<HoleEnd>,
    pub hole_mouth: Vec<HoleMouth>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Feature {
    pub id: String,
    pub kind: FeatureKind,
    pub subtype: String,
    pub geometry_fingerprint: String,
    pub positioned_fingerprint: String,
    pub dimensions: Dimensions,
    pub approach_directions: Vec<Direction>,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitStatus {
    Fits,
    NoTool,
    NeedsReview,
    NotChecked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouthToolFit {
    pub mouth: HoleMouth,
    pub fitting_tool_ids: Vec<String>,
    pub best_tool_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolFit {
    pub feature_id: String,
    pub status: FitStatus,
    pub fitting_tool_ids: Vec<String>,
    pub best_tool_id: Option<String>,
    pub mouth_fits: Vec<MouthToolFit>,
    pub note: String,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub summary: Summary,
    pub source: String,
    pub health: Health,
    pub corners: Corners,
    pub deepest_pocket: Option<DeepestPocket>,
    pub thickness: Thickness,
    pub holes: Vec<HoleGroup>,
    pub reachability: Reachability,
    pub setup: SetupPlan,
    pub features: Vec<Feature>,
    pub tool_fits: Vec<ToolFit>,
    pub findings: Vec<Finding>,
}
