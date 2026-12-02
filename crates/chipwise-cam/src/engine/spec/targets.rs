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

pub(super) const FACING: TargetSpec = TargetSpec {
    faces: &[FaceTarget::PlanarUp],
    filters: &[TargetPreset::AllTopFaces],
    picks_target_faces: true,
    resolution: Resolution::Facing,
    ..NONE
};

pub(super) const ROUGHING: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Pocket, FeatureKind::Hole],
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

pub(super) const HOLES: TargetSpec = TargetSpec {
    feature_kinds: &[FeatureKind::Hole],
    hole_kinds: &[HoleKind::Any],
    faces: &[FaceTarget::Hole],
    empty_centers: true,
    ..NONE
};

pub(super) const DRILLING: TargetSpec = TargetSpec {
    template_kind: Some("holes"),
    ..HOLES
};

pub(super) const COUNTERBORE: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Stepped],
    ..HOLES
};

pub(super) const TAP: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Threaded],
    nominal_holes: Some(NominalHoleTargets {
        pilot_setting: "tap_drill_mm",
        template_kind: "holes",
    }),
    alternate_template_kind: Some("thread"),
    ..HOLES
};

pub(super) const THREAD: TargetSpec = TargetSpec {
    hole_kinds: &[HoleKind::Threaded],
    alternate_template_kind: Some("tap"),
    ..HOLES
};

pub(super) const SLOT: TargetSpec = TargetSpec {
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
