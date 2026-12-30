//! STEP target declarations shared by native resolution and the operation catalog.

use serde::Serialize;

mod geometry;
pub use geometry::{
    GeometryAbsence, GeometryDeclaration, GeometryInput, GeometryRole, GeometryRoleId,
    geometry_declaration, surface_groups,
};

use super::OpKind;

/// Radial tolerance of a wrapped pocket's floor trims, in millimetres.
pub(crate) const FLOOR_FACE_TOLERANCE_MM: f64 = 0.01;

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
    AllSlots,
    AllHoles,
    AllCounterbores,
    AllThreads,
}

impl TargetPreset {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllTopFaces => "allTopFaces",
            Self::AllOuterTopEdges => "allOuterTopEdges",
            Self::AllHoleEdges => "allHoleEdges",
            Self::AllSlots => "allSlots",
            Self::AllHoles => "allHoles",
            Self::AllCounterbores => "allCounterbores",
            Self::AllThreads => "allThreads",
        }
    }
}

/// An explicit pilot setting allows targeting nominal bores as well as
/// recognized thread geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NominalHoleTargets {
    pub pilot_setting: &'static str,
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
    /// Other finishing operations avoid the flat faces assigned to this strategy.
    pub owns_flat_faces: bool,
    #[serde(skip)]
    pub(crate) resolution: Resolution,
    #[serde(skip)]
    pub(crate) template_kind: Option<OpKind>,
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

    /// A complete set of recognized features is an explicit alternative
    /// to individual picks. It cannot be mixed with a manual selection.
    pub fn feature_scope(&self) -> Option<TargetPreset> {
        self.filters.iter().copied().find(|preset| {
            matches!(
                preset,
                TargetPreset::AllSlots
                    | TargetPreset::AllHoles
                    | TargetPreset::AllCounterbores
                    | TargetPreset::AllThreads
            )
        })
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
    owns_flat_faces: false,
    resolution: Resolution::Template,
    template_kind: None,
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
    template_kind: Some(PARALLEL_FINISH),
    ..NONE
};

pub(super) const GUIDED: TargetSpec = TargetSpec {
    faces: &[FaceTarget::Surface],
    feature_kinds: &[],
    filters: &[],
    min_count: 1,
    ..SURFACE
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

/// Qualify a picked floor face in part space. The chart resolver also takes
/// authored closed chains and derives a suitable floor where possible.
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

pub(super) const TRACE_TARGETS: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Any],
    faces: &[FaceTarget::Surface],
    edges: EDGE_CHAINS,
    min_count: 1,
    ..NONE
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
    faces: &[FaceTarget::OuterContourWall, FaceTarget::Wall],
    edges: EDGE_CHAINS,
    filters: &[TargetPreset::AllOuterTopEdges],
    picks_target_faces: true,
    ..NONE
};

pub(super) const HOLE_TARGETS: TargetSpec = TargetSpec {
    filters: &[TargetPreset::AllHoles],
    min_count: 1,
    feature_kinds: &[FeatureKind::Hole],
    hole_kinds: &[HoleKind::Any],
    faces: &[FaceTarget::Hole],
    ..NONE
};

pub(super) const SPOT_TARGETS: TargetSpec = TargetSpec {
    filters: &[],
    ..HOLE_TARGETS
};

pub(super) const DRILLING: TargetSpec = TargetSpec {
    template_kind: Some(HOLES),
    ..HOLE_TARGETS
};

pub(super) const COUNTERBORE: TargetSpec = TargetSpec {
    filters: &[TargetPreset::AllCounterbores],
    hole_kinds: &[HoleKind::Stepped],
    ..HOLE_TARGETS
};

pub(super) const TAP: TargetSpec = TargetSpec {
    filters: &[],
    hole_kinds: &[HoleKind::Threaded],
    nominal_holes: Some(NominalHoleTargets {
        pilot_setting: "tap_drill_mm",
    }),
    ..HOLE_TARGETS
};

pub(super) const THREAD_TARGETS: TargetSpec = TargetSpec {
    filters: &[TargetPreset::AllThreads],
    hole_kinds: &[HoleKind::Threaded],
    ..HOLE_TARGETS
};

pub(super) const GROOVE: TargetSpec = TargetSpec {
    faces: &[FaceTarget::Surface],
    min_count: 1,
    ..NONE
};

pub(super) const SLOT_TARGETS: TargetSpec = TargetSpec {
    filters: &[TargetPreset::AllSlots],
    min_count: 1,
    feature_kinds: &[FeatureKind::Pocket, FeatureKind::Slot],
    faces: &[FaceTarget::Floor],
    edges: EDGE_CHAINS,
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
pub const FACING: OpKind = OpKind::Facing;
pub const ROUGHING: OpKind = OpKind::Roughing;
pub const FLAT_FINISH: OpKind = OpKind::FlatFinish;
pub const SLOT: OpKind = OpKind::Slot;
pub(crate) const DRILLING_KIND: OpKind = OpKind::Drilling;
pub(crate) const REAMING_KIND: OpKind = OpKind::Reaming;
pub(crate) const HOLES: OpKind = OpKind::Holes;
pub(crate) const THREAD: OpKind = OpKind::Thread;
pub const OUTSIDE_PROFILE: OpKind = OpKind::OutsideProfile;

pub(crate) fn is_roughing(kind: OpKind) -> bool {
    kind == ROUGHING
}

pub(crate) fn is_holes(kind: OpKind) -> bool {
    kind == HOLES
}

/// Toolpath kinds that consume an authored set of holemaking sites.
pub const fn axial_selection(kind: OpKind) -> bool {
    matches!(
        kind,
        OpKind::Holes
            | OpKind::Drilling
            | OpKind::Bore
            | OpKind::Reaming
            | OpKind::Spot
            | OpKind::Counterbore
            | OpKind::Tap
            | OpKind::Thread
    )
}

/// Geometry options compatible with the cycle for an axial toolpath.
pub struct AxialCapabilities {
    pub points: bool,
    pub height_references: bool,
    pub conical_faces: bool,
    pub boss_faces: bool,
    pub rim_edges: bool,
}

pub fn axial_capabilities(kind: OpKind, method: Option<&str>) -> Option<AxialCapabilities> {
    axial_selection(kind).then(|| AxialCapabilities {
        points: kind == OpKind::Drilling || kind == OpKind::Holes && method == Some(DRILL_METHOD),
        height_references: matches!(
            kind,
            OpKind::Holes | OpKind::Drilling | OpKind::Bore | OpKind::Reaming
        ),
        conical_faces: kind == OpKind::Spot,
        boss_faces: kind == OpKind::Thread,
        rim_edges: true,
    })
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

pub fn is_thread(kind: OpKind) -> bool {
    kind == THREAD
}

/// Whether an explicit whole-scope selection uses the generic `whole` flag.
/// Recognized feature scopes and axial sites have their own vocabularies.
pub fn accepts_whole(kind: OpKind) -> bool {
    geometry_declaration(kind).absence == GeometryAbsence::Scope
        && kind.spec().targets.feature_scope().is_none()
        && !axial_selection(kind)
}

/// Chain shapes accepted by the operation's cutting target or guides.
pub fn chain_kinds(kind: OpKind) -> &'static [&'static str] {
    geometry_declaration(kind)
        .main_chain()
        .map_or(&[], |role| role.chain_kinds)
}

/// Operations that can use derived face loops as their cutting geometry.
pub fn face_contours(kind: OpKind) -> bool {
    geometry_declaration(kind)
        .main_chain()
        .is_some_and(|role| role.inputs.contains(&GeometryInput::FaceContours))
}

/// Methods that consume independent tangent extensions on open guide chains.
pub fn chain_extensions(kind: OpKind) -> bool {
    geometry_declaration(kind)
        .main_chain()
        .is_some_and(|role| role.chain_extensions)
}

/// Methods that take a cutter side and signed offset on each guide chain.
pub fn chain_placement(kind: OpKind) -> bool {
    geometry_declaration(kind)
        .main_chain()
        .is_some_and(|role| role.chain_placement)
}

/// Methods that interpret closed stock contours as the blank's XY limits.
pub fn stock_contours(kind: OpKind) -> bool {
    geometry_declaration(kind)
        .role(GeometryRoleId::StockOutline)
        .is_some()
}

/// Cutter types available for a workbench method, before picking geometry.
pub fn tool_types(kind: OpKind, method: &str) -> &'static [&'static str] {
    super::CuttingSpec::for_operation(kind).selectable_types(hole_method(method))
}

/// Whether this kind taps, so needs a machine that taps rigidly.
pub fn taps(kind: OpKind) -> bool {
    super::CuttingSpec::for_operation(kind).model == super::CutModel::Tapping
}

/// Ways the area resolver can close an open wall selection against stock.
pub fn chain_closures(kind: OpKind) -> &'static [&'static str] {
    geometry_declaration(kind)
        .main_chain()
        .map_or(&[], |role| role.chain_closures)
}

/// Whether the kind's finished flat faces are protected from surface finishing.
pub(crate) fn owns_flat_faces(kind: OpKind) -> bool {
    kind.spec().targets.owns_flat_faces
}

/// Whether the kind's cutting load follows the face-milling model in
/// workholding checks.
pub(crate) fn face_mills(kind: OpKind) -> bool {
    kind == FACING
}

pub(crate) const COUNTERBORE_KIND: OpKind = OpKind::Counterbore;
pub const EDGE_CHAMFER: OpKind = OpKind::EdgeChamfer;
pub const PARALLEL_FINISH: OpKind = OpKind::ParallelFinish;
pub(crate) const SPOT: OpKind = OpKind::Spot;
pub(crate) const SWARF_FINISH: OpKind = OpKind::SwarfFinish;
pub(crate) const TAP_KIND: OpKind = OpKind::Tap;
pub(crate) const TRACE: OpKind = OpKind::Trace;
pub const WRAPPED_POCKET: OpKind = OpKind::WrappedPocket;
pub const ROTARY_FINISH: OpKind = OpKind::RotaryFinish;
pub const ROTARY_ROUGH: OpKind = OpKind::RotaryRough;
pub const WRAPPED_TRACE: OpKind = OpKind::WrappedTrace;
pub(crate) const WATERLINE_FINISH: OpKind = OpKind::WaterlineFinish;
pub const STEEP_SHALLOW_FINISH: OpKind = OpKind::SteepShallowFinish;

/// Keys on geometry records used during target resolution.
pub(crate) const ADJACENT_FACE_FIELD: &str = "face";
pub(crate) const WALL_PROFILE_FIELD: &str = "profile";
pub(crate) const BORE_THREAD_FIELD: &str = "thread";

/// Feature family in the STEP analysis document.
pub(crate) const HOLE_FEATURE_FAMILY: &str = "holes";
