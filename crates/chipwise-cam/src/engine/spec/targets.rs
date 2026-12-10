//! STEP target declarations shared by native resolution and the operation catalog.

use serde::Serialize;

/// Feature kinds use the same names as the workbench geometry list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FeatureKind {
    Any,
    Hole,
    Pocket,
    Chamfer,
    Slot,
    /// A flat level the part steps down to.
    #[serde(rename = "step_level")]
    StepLevel,
    /// A shoulder running right through the part: a floor and its wall,
    /// open at both ends.
    #[serde(rename = "through_step")]
    ThroughStep,
    /// The wall between two levels.
    Riser,
}

/// Hole subtypes can overlap (for example, a through hole with a counterbore).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HoleKind {
    Any,
    /// Cylindrical entry enlargements, including counterbores and spotfaces.
    Stepped,
    Threaded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FaceTarget {
    Surface,
    UpwardSurface,
    PlanarUp,
    Floor,
    BoreWall,
    Hole,
    Wall,
    OuterContourWall,
    AdjacentToChamferEdge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EdgeTarget {
    OpenChain,
    ClosedLoop,
}

/// Named presets accepted in a saved target selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetPreset {
    AllTopFaces,
    AllOuterTopEdges,
    AllHoleEdges,
}

impl TargetPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllTopFaces => "allTopFaces",
            Self::AllOuterTopEdges => "allOuterTopEdges",
            Self::AllHoleEdges => "allHoleEdges",
        }
    }
}

/// An explicit pilot setting allows targeting nominal bores as well as
/// recognized thread geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NominalHoleTargets {
    pub pilot_setting: &'static str,
    #[serde(skip)]
    pub(crate) template_kind: &'static str,
}

/// Target suitability in a setup. Reachability and topology are resolved against
/// the current part and templates, including when a feature matches these rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetSpec {
    pub feature_kinds: &'static [FeatureKind],
    pub hole_kinds: &'static [HoleKind],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal_holes: Option<NominalHoleTargets>,
    pub faces: &'static [FaceTarget],
    pub edges: &'static [EdgeTarget],
    /// Minimum resolved picks. Zero allows automatic targeting.
    pub min_count: usize,
    pub filters: &'static [TargetPreset],
    /// Match explicit face picks against a template's target faces first.
    pub picks_target_faces: bool,
    /// Other native template kinds reachable by picks on the contour loop.
    pub contour_edge_targets: &'static [&'static str],
    /// Other finishing operations avoid the flat faces assigned to this strategy.
    pub owns_flat_faces: bool,
    #[serde(skip)]
    pub(crate) resolution: Resolution,
    #[serde(skip)]
    pub(crate) template_kind: Option<&'static str>,
    #[serde(skip)]
    pub(crate) alternate_template_kind: Option<&'static str>,
    #[serde(skip)]
    pub(crate) empty_centers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resolution {
    Template,
    Facing,
    Roughing,
    Surface,
    Flat,
    Swarf,
    Rest,
    Chamfer,
}

impl TargetSpec {
    pub(crate) fn supports_selection(&self) -> bool {
        !self.feature_kinds.is_empty()
            || !self.faces.is_empty()
            || !self.edges.is_empty()
            || !self.filters.is_empty()
    }

    pub(crate) fn accepts_preset(&self, preset: TargetPreset) -> bool {
        self.filters.contains(&preset)
    }
}

pub(super) const NONE: TargetSpec = TargetSpec {
    feature_kinds: &[],
    hole_kinds: &[],
    nominal_holes: None,
    faces: &[],
    edges: &[],
    min_count: 0,
    filters: &[],
    picks_target_faces: false,
    contour_edge_targets: &[],
    owns_flat_faces: false,
    resolution: Resolution::Template,
    template_kind: None,
    alternate_template_kind: None,
    empty_centers: false,
};

pub(super) const FACING_TARGETS: TargetSpec = TargetSpec {
    faces: &[FaceTarget::PlanarUp],
    filters: &[TargetPreset::AllTopFaces],
    picks_target_faces: true,
    resolution: Resolution::Facing,
    ..NONE
};

pub(super) const ROUGHING_TARGETS: TargetSpec = TargetSpec {
    feature_kinds: &[
        FeatureKind::Pocket,
        FeatureKind::Hole,
        FeatureKind::Slot,
        FeatureKind::StepLevel,
        FeatureKind::ThroughStep,
        FeatureKind::Riser,
    ],
    hole_kinds: &[HoleKind::Any],
    faces: &[FaceTarget::PlanarUp, FaceTarget::BoreWall],
    resolution: Resolution::Roughing,
    ..NONE
};

const EDGE_CHAINS: &[EdgeTarget] = &[EdgeTarget::OpenChain, EdgeTarget::ClosedLoop];
const EDGE_FILTERS: &[TargetPreset] = &[TargetPreset::AllOuterTopEdges, TargetPreset::AllHoleEdges];

pub(super) const SURFACE: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Any],
    faces: &[FaceTarget::UpwardSurface],
    edges: EDGE_CHAINS,
    filters: &[
        TargetPreset::AllTopFaces,
        TargetPreset::AllOuterTopEdges,
        TargetPreset::AllHoleEdges,
    ],
    resolution: Resolution::Surface,
    template_kind: Some("parallel_finish"),
    ..NONE
};

pub(super) const REST: TargetSpec = TargetSpec {
    faces: &[FaceTarget::Surface],
    resolution: Resolution::Rest,
    template_kind: None,
    ..SURFACE
};

pub(super) const SWARF: TargetSpec = TargetSpec {
    min_count: 1,
    resolution: Resolution::Swarf,
    ..REST
};

/// One picked face of any shape, resolved as itself in any frame. Faces
/// only, so the workbench asks for a click on the floor itself.
pub(super) const WRAPPED_FLOOR: TargetSpec = TargetSpec {
    feature_kinds: &[],
    edges: &[],
    filters: &[],
    ..SWARF
};

/// Picked edges, traced as themselves; their faces resolve the pick.
pub(super) const WRAPPED_LINES: TargetSpec = TargetSpec {
    faces: &[],
    edges: EDGE_CHAINS,
    ..WRAPPED_FLOOR
};

/// Picked faces of any shape, finished all the way around the rotary.
pub(super) const ROTARY_SURFACE: TargetSpec = WRAPPED_FLOOR;

pub(super) const FLAT: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Pocket],
    faces: &[FaceTarget::PlanarUp, FaceTarget::Floor],
    filters: &[TargetPreset::AllTopFaces],
    owns_flat_faces: true,
    resolution: Resolution::Flat,
    ..NONE
};

pub(super) const CONTOUR: TargetSpec = TargetSpec {
    faces: &[FaceTarget::OuterContourWall],
    edges: &[EdgeTarget::ClosedLoop],
    filters: &[TargetPreset::AllOuterTopEdges],
    picks_target_faces: true,
    contour_edge_targets: &["wall_finish"],
    ..NONE
};

pub(super) const HOLE_TARGETS: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Hole],
    hole_kinds: &[HoleKind::Any],
    faces: &[FaceTarget::Hole],
    empty_centers: true,
    ..NONE
};

pub(super) const DRILLING: TargetSpec = TargetSpec {
    template_kind: Some("holes"),
    ..HOLE_TARGETS
};

pub(super) const COUNTERBORE: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Stepped],
    ..HOLE_TARGETS
};

pub(super) const TAP: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Threaded],
    nominal_holes: Some(NominalHoleTargets {
        pilot_setting: "tap_drill_mm",
        template_kind: "holes",
    }),
    alternate_template_kind: Some("thread"),
    ..HOLE_TARGETS
};

pub(super) const THREAD_TARGETS: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Threaded],
    alternate_template_kind: Some("tap"),
    ..HOLE_TARGETS
};

pub(super) const SLOT_TARGETS: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Pocket],
    faces: &[FaceTarget::Floor],
    ..NONE
};

pub(super) const WALL: TargetSpec = TargetSpec {
    faces: &[FaceTarget::Wall],
    picks_target_faces: true,
    ..NONE
};

pub(super) const CHAMFER: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Hole, FeatureKind::Chamfer],
    hole_kinds: &[HoleKind::Any],
    faces: &[FaceTarget::AdjacentToChamferEdge],
    edges: EDGE_CHAINS,
    filters: EDGE_FILTERS,
    resolution: Resolution::Chamfer,
    ..NONE
};

// Native kind names that planner code compares against.
pub const FACING: &str = "facing";
pub const ROUGHING: &str = "roughing";
pub const FLAT_FINISH: &str = "flat_finish";
pub const WALL_FINISH: &str = "wall_finish";
pub const SLOT: &str = "slot";
pub(crate) const DRILLING_KIND: &str = "drilling";
pub(crate) const REAMING_KIND: &str = "reaming";
pub(crate) const HOLES: &str = "holes";
pub(crate) const THREAD: &str = "thread";
pub const OUTSIDE_PROFILE: &str = "outside_profile";
pub(crate) const REST_FINISH: &str = "rest";
pub(crate) const REST_ROUGH: &str = "rest_rough";

pub(crate) fn is_roughing(kind: &str) -> bool {
    kind == ROUGHING
}

pub(crate) fn is_wall_finish(kind: &str) -> bool {
    kind == WALL_FINISH
}

pub(crate) fn is_holes(kind: &str) -> bool {
    kind == HOLES
}

/// The cycle a chosen hole method holds the shared hole planner to: a
/// helical bore, or a drill (never a mill) for Drill and Peck drill.
pub const DRILL_METHOD: &str = "drill";

/// The `hole_method` setting a created or switched-to kind sets, if any.
pub fn hole_method(kind: &str) -> Option<&'static str> {
    match kind {
        "bore" => Some("bore"),
        "drill" | "peck" => Some(DRILL_METHOD),
        _ => None,
    }
}

pub fn is_thread(kind: &str) -> bool {
    kind == THREAD
}

/// Chain shapes accepted by geometry selection for this native toolpath kind.
pub fn chain_kinds(kind: &str) -> &'static [&'static str] {
    match kind {
        FACING | ROUGHING | FLAT_FINISH | WALL_FINISH | SLOT | OUTSIDE_PROFILE | TRACE
        | EDGE_CHAMFER | WRAPPED_TRACE | SWARF_FINISH | PARALLEL_FINISH | WATERLINE_FINISH
        | STEEP_SHALLOW_FINISH | "scallop_finish" | "pencil" | REST_FINISH | REST_ROUGH | HOLES
        | THREAD | COUNTERBORE_KIND | SPOT | TAP_KIND | "drilling" | "bore" | "reaming" => {
            &["open", "closed"]
        }
        WRAPPED_POCKET | ROTARY_ROUGH | ROTARY_FINISH => &["closed"],
        _ => &[],
    }
}

/// Methods that consume independent tangent extensions on open guide chains.
pub fn chain_extensions(kind: &str) -> bool {
    matches!(kind, TRACE | OUTSIDE_PROFILE)
}

/// Tool types the automatic choice looks among, best first, in the flat
/// catalog's spelling: what the tool library offers for this kind.
pub fn tool_types(kind: &str) -> &'static [&'static str] {
    super::CuttingSpec::for_operation(kind).tool_preferences
}

/// Whether this kind taps, so needs a machine that taps rigidly.
pub fn taps(kind: &str) -> bool {
    super::CuttingSpec::for_operation(kind).model == super::CutModel::Tapping
}

/// Ways the area resolver can close an open wall selection against stock.
pub fn chain_closures(kind: &str) -> &'static [&'static str] {
    match kind {
        FACING | ROUGHING | FLAT_FINISH | PARALLEL_FINISH | WATERLINE_FINISH
        | STEEP_SHALLOW_FINISH | "scallop_finish" | "pencil" | REST_FINISH | REST_ROUGH => {
            &["tangent", "closest", "parallel", "join"]
        }
        _ => &[],
    }
}

/// Whether the kind's finished flat faces are protected from surface finishing.
pub(crate) fn owns_flat_faces(kind: &str) -> bool {
    super::native_targets(kind).is_some_and(|targets| targets.owns_flat_faces)
}

pub(crate) fn checks_finish_stock(kind: &str) -> bool {
    owns_flat_faces(kind) || is_wall_finish(kind)
}

/// Kinds whose cutting load follows the face-milling model in workholding checks.
const FACE_MILLING: &[&str] = &["facing"];

pub(crate) fn face_mills(kind: &str) -> bool {
    FACE_MILLING.contains(&kind)
}

pub(crate) const COUNTERBORE_KIND: &str = "counterbore";
pub const EDGE_CHAMFER: &str = "edge_chamfer";
pub const PARALLEL_FINISH: &str = "parallel_finish";
pub(crate) const SPOT: &str = "spot";
pub(crate) const SWARF_FINISH: &str = "swarf_finish";
pub(crate) const TAP_KIND: &str = "tap";
pub(crate) const TRACE: &str = "trace";
pub const WRAPPED_POCKET: &str = "wrapped_pocket";
pub const ROTARY_FINISH: &str = "rotary_finish";
pub const ROTARY_ROUGH: &str = "rotary_rough";
pub const WRAPPED_TRACE: &str = "wrapped_trace";
pub(crate) const WATERLINE_FINISH: &str = "waterline_finish";
pub const STEEP_SHALLOW_FINISH: &str = "steep_shallow_finish";

/// Keys on geometry records used during target resolution.
pub(crate) const ADJACENT_FACE_FIELD: &str = "face";
pub(crate) const WALL_PROFILE_FIELD: &str = "profile";
pub(crate) const BORE_THREAD_FIELD: &str = "thread";

/// Feature family in the STEP analysis document.
pub(crate) const HOLE_FEATURE_FAMILY: &str = "holes";
