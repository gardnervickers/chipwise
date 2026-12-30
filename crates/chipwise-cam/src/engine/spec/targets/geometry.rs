//! The geometry roles each strategy makes available for authoring. These
//! describe how a selection is used. TargetSpec separately describes which
//! model entities qualify in the current setup.

use serde::Serialize;

use crate::{feature_groups::SurfaceRole, spec::OpKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GeometryRoleId {
    Primary,
    StockOutline,
    RotaryBoundary,
    LowerGuide,
    UpperGuide,
    SurfaceGroups,
    Axial,
    HoleCenters,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GeometryInput {
    Faces,
    Chain,
    FaceContours,
    AxialSites,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum FeatureMode {
    Edges,
    Pockets,
}

/// The physical meaning of picks, independent of shape eligibility.
/// In particular a face can describe contact, a level, a profile, or
/// the extent of turns. A picked trim is a different input from a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum GeometryPurpose {
    Surface,
    Floor,
    Profile,
    RotaryBand,
    RotaryFinish,
    GuidedSurface,
    Flank,
    WrappedFloor,
    TraceGuide,
    SlotGuide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum FaceCompletion {
    Seat,
    Cylinder,
    WrappedEnds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GeometryAbsence {
    /// The kind has a named automatic selection.
    Scope,
    /// The author must supply geometry.
    Required,
    /// There is no fixed default. Eligibility depends on machining settings.
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SurfaceMembership {
    ModelFaces,
    ResolvedFaces,
    ResolvedGroups,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SurfaceAdjustment {
    AdditionalAxialStock,
    LeaveFloors,
}

const fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeometryRole {
    pub id: GeometryRoleId,
    pub label: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<GeometryPurpose>,
    pub inputs: &'static [GeometryInput],
    /// Minimum members when the role is used.
    pub min: u8,
    /// The order of selected members carries machining intent.
    pub ordered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<u8>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    requires: &'static [GeometryRoleId],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    feature_modes: &'static [FeatureMode],
    #[serde(skip_serializing_if = "Option::is_none")]
    face_completion: Option<FaceCompletion>,
    /// Maximum distinct target faces when a separate chain limits them.
    /// Without a chain the selected faces retain their own trims.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_faces_with_chains: Option<u8>,
    /// When chains define a floor themselves, its points must be within
    /// this distance of a common radius about the setup's rotary line.
    #[serde(skip_serializing_if = "Option::is_none")]
    floor_radius_tolerance_mm: Option<f64>,
    #[serde(skip_serializing_if = "is_false")]
    planar_rims: bool,
    #[serde(skip_serializing_if = "is_false")]
    contour_side: bool,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub chain_kinds: &'static [&'static str],
    #[serde(skip_serializing_if = "is_false")]
    pub chain_extensions: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub chain_placement: bool,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub chain_closures: &'static [&'static str],
    #[serde(rename = "actions", skip_serializing_if = "<[_]>::is_empty")]
    pub surface_actions: &'static [SurfaceRole],
    #[serde(skip_serializing_if = "Option::is_none")]
    membership: Option<SurfaceMembership>,
    #[serde(skip_serializing_if = "Option::is_none")]
    adjustment: Option<SurfaceAdjustment>,
}

const EMPTY: GeometryRole = GeometryRole {
    id: GeometryRoleId::Primary,
    label: "",
    purpose: None,
    inputs: &[],
    min: 1,
    ordered: false,
    max: None,
    requires: &[],
    feature_modes: &[],
    face_completion: None,
    max_faces_with_chains: None,
    floor_radius_tolerance_mm: None,
    planar_rims: false,
    contour_side: false,
    chain_kinds: &[],
    chain_extensions: false,
    chain_placement: false,
    chain_closures: &[],
    surface_actions: &[],
    membership: None,
    adjustment: None,
};

use FeatureMode::{Edges as PickEdges, Pockets as PickPockets};
use GeometryInput::{AxialSites, Chain, FaceContours, Faces};

const OPEN_CLOSED: &[&str] = &["open", "closed"];
const CLOSED: &[&str] = &["closed"];
const CLOSURES: &[&str] = &["tangent", "closest", "parallel", "join"];

const AREA: GeometryRole = GeometryRole {
    label: "Machining area",
    inputs: &[Chain, Faces, FaceContours],
    planar_rims: true,
    chain_kinds: OPEN_CLOSED,
    chain_closures: CLOSURES,
    ..EMPTY
};

const FACING: GeometryRole = GeometryRole {
    label: "Facing area",
    ..AREA
};
const ROUGHING: GeometryRole = GeometryRole {
    feature_modes: &[PickPockets],
    ..AREA
};
const SURFACE: GeometryRole = GeometryRole {
    label: "Surfaces to finish",
    purpose: Some(GeometryPurpose::Surface),
    ..AREA
};
const FLAT: GeometryRole = GeometryRole {
    label: "Floors to finish",
    purpose: Some(GeometryPurpose::Floor),
    ..ROUGHING
};
const SLOTS: GeometryRole = GeometryRole {
    label: "Slots",
    purpose: Some(GeometryPurpose::SlotGuide),
    ordered: true,
    chain_closures: &[],
    ..ROUGHING
};

const STOCK_OUTLINE: GeometryRole = GeometryRole {
    id: GeometryRoleId::StockOutline,
    label: "Stock contours",
    inputs: &[Chain],
    chain_kinds: CLOSED,
    ..EMPTY
};

const CONTOUR: GeometryRole = GeometryRole {
    label: "Contours",
    purpose: Some(GeometryPurpose::Profile),
    face_completion: Some(FaceCompletion::Cylinder),
    inputs: &[Chain, Faces, FaceContours],
    ordered: true,
    planar_rims: true,
    contour_side: true,
    chain_kinds: OPEN_CLOSED,
    chain_extensions: true,
    chain_placement: true,
    ..EMPTY
};

const CHAMFER: GeometryRole = GeometryRole {
    label: "Edges",
    inputs: &[Chain, Faces, FaceContours],
    ordered: true,
    feature_modes: &[PickEdges, PickPockets],
    face_completion: Some(FaceCompletion::Seat),
    planar_rims: true,
    chain_kinds: OPEN_CLOSED,
    ..EMPTY
};

const WRAPPED_TRACE: GeometryRole = GeometryRole {
    label: "Curves",
    inputs: &[Chain, FaceContours],
    ordered: true,
    chain_kinds: OPEN_CLOSED,
    ..EMPTY
};

const TRACE: GeometryRole = GeometryRole {
    purpose: Some(GeometryPurpose::TraceGuide),
    inputs: &[Chain, Faces, FaceContours],
    chain_extensions: true,
    ..WRAPPED_TRACE
};

const WRAPPED_POCKET: GeometryRole = GeometryRole {
    label: "Pocket floor",
    purpose: Some(GeometryPurpose::WrappedFloor),
    inputs: &[Chain, Faces, FaceContours],
    face_completion: Some(FaceCompletion::WrappedEnds),
    max_faces_with_chains: Some(1),
    floor_radius_tolerance_mm: Some(super::FLOOR_FACE_TOLERANCE_MM),
    chain_kinds: CLOSED,
    ..EMPTY
};

const ROTARY_FACES: GeometryRole = GeometryRole {
    label: "Rotary band",
    purpose: Some(GeometryPurpose::RotaryBand),
    inputs: &[Faces],
    ..EMPTY
};

const ROTARY_FINISH_FACES: GeometryRole = GeometryRole {
    purpose: Some(GeometryPurpose::RotaryFinish),
    ..ROTARY_FACES
};

const ROTARY_BOUNDARY: GeometryRole = GeometryRole {
    id: GeometryRoleId::RotaryBoundary,
    label: "Machining boundary",
    inputs: &[Chain],
    chain_kinds: CLOSED,
    requires: &[GeometryRoleId::Primary],
    ..EMPTY
};

const SWARF_WALLS: GeometryRole = GeometryRole {
    label: "Walls",
    purpose: Some(GeometryPurpose::Flank),
    inputs: &[Faces],
    ..EMPTY
};

const LOWER_GUIDE: GeometryRole = GeometryRole {
    id: GeometryRoleId::LowerGuide,
    label: "Lower guide",
    inputs: &[Chain],
    ordered: true,
    max: Some(1),
    chain_kinds: OPEN_CLOSED,
    ..EMPTY
};

const UPPER_GUIDE: GeometryRole = GeometryRole {
    id: GeometryRoleId::UpperGuide,
    label: "Upper guide",
    ..LOWER_GUIDE
};

const AXIAL: GeometryRole = GeometryRole {
    id: GeometryRoleId::Axial,
    label: "Holes",
    inputs: &[AxialSites],
    ordered: true,
    ..EMPTY
};

const HOLE_CENTERS: GeometryRole = GeometryRole {
    id: GeometryRoleId::HoleCenters,
    label: "Hole containment",
    inputs: &[Chain],
    chain_kinds: CLOSED,
    requires: &[GeometryRoleId::Axial],
    ..EMPTY
};

const FLOOR_GROUPS: GeometryRole = GeometryRole {
    id: GeometryRoleId::SurfaceGroups,
    label: "Surface Manager",
    inputs: &[Faces],
    ordered: true,
    surface_actions: &[SurfaceRole::Machine],
    membership: Some(SurfaceMembership::ResolvedFaces),
    adjustment: Some(SurfaceAdjustment::AdditionalAxialStock),
    ..EMPTY
};

const SURFACE_GROUPS: GeometryRole = GeometryRole {
    surface_actions: &[SurfaceRole::Machine, SurfaceRole::Avoid],
    membership: Some(SurfaceMembership::ModelFaces),
    adjustment: None,
    ..FLOOR_GROUPS
};

const WALL_GROUPS: GeometryRole = GeometryRole {
    membership: Some(SurfaceMembership::ResolvedGroups),
    adjustment: Some(SurfaceAdjustment::LeaveFloors),
    ..FLOOR_GROUPS
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct GeometryScope {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeometryDeclaration {
    pub label: &'static str,
    pub absence: GeometryAbsence,
    /// A pair of projected model references can bound an open strip.
    #[serde(skip_serializing_if = "is_false")]
    pub parallel_limits: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<GeometryScope>,
    pub roles: &'static [GeometryRole],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    alternatives: &'static [&'static [GeometryRoleId]],
}

use GeometryAbsence::{Required, Scope, Settings};
use GeometryRoleId::{LowerGuide, Primary, UpperGuide};

impl GeometryDeclaration {
    pub(super) fn role(self, id: GeometryRoleId) -> Option<&'static GeometryRole> {
        self.roles.iter().find(|role| role.id == id)
    }

    /// Primary cutting chains and specialist guides use the operation chain
    /// fields. Extent limits have their own fields and constraints.
    pub(super) fn main_chain(self) -> Option<&'static GeometryRole> {
        self.roles.iter().find(|role| {
            matches!(
                role.id,
                Primary | LowerGuide | GeometryRoleId::RotaryBoundary
            ) && role.inputs.contains(&Chain)
        })
    }
}

fn declared(roles: &'static [GeometryRole]) -> GeometryDeclaration {
    GeometryDeclaration {
        label: roles[0].label,
        absence: Required,
        parallel_limits: false,
        scope: None,
        roles,
        alternatives: &[],
    }
}

fn scoped(
    roles: &'static [GeometryRole],
    id: &'static str,
    label: &'static str,
) -> GeometryDeclaration {
    GeometryDeclaration {
        absence: Scope,
        scope: Some(GeometryScope { id, label }),
        ..declared(roles)
    }
}

/// The operation kind owns its geometry contract, including what happens
/// when the host has no authored selection. Every kind is covered here.
pub fn geometry_declaration(kind: OpKind) -> GeometryDeclaration {
    use OpKind::*;

    match kind {
        Facing => scoped(&[FACING, STOCK_OUTLINE], "part-top", "Part top"),
        Roughing => GeometryDeclaration {
            parallel_limits: true,
            ..scoped(&[ROUGHING, STOCK_OUTLINE], "setup-model", "Setup model")
        },
        Rest | RestRough | Pencil => scoped(&[AREA], "setup-model", "Setup model"),
        ParallelFinish | WaterlineFinish | SteepShallowFinish | ScallopFinish => scoped(
            &[SURFACE, SURFACE_GROUPS],
            "setup-surfaces",
            "Model surfaces",
        ),
        FlatFinish => scoped(
            &[FLAT, STOCK_OUTLINE, FLOOR_GROUPS],
            "setup-floors",
            "Setup floors",
        ),
        Groove => declared(&[GeometryRole {
            label: "Groove floor or underside of lip",
            inputs: &[Faces],
            ..EMPTY
        }]),
        Slot => scoped(&[SLOTS], "recognized-slots", "All slots"),
        OutsideProfile => scoped(&[CONTOUR, WALL_GROUPS], "part-outline", "Part outline"),
        Trace => declared(&[TRACE]),
        WrappedTrace => declared(&[WRAPPED_TRACE]),
        Drilling | Reaming | Holes | Bore => {
            scoped(&[AXIAL, HOLE_CENTERS], "recognized-holes", "All holes")
        }
        Counterbore => scoped(
            &[AXIAL, HOLE_CENTERS],
            "recognized-counterbores",
            "All counterbores",
        ),
        Thread => scoped(&[AXIAL, HOLE_CENTERS], "recognized-threads", "All threads"),
        Tap => GeometryDeclaration {
            absence: Settings,
            ..declared(&[AXIAL, HOLE_CENTERS])
        },
        Spot => declared(&[AXIAL, HOLE_CENTERS]),
        EdgeChamfer => scoped(&[CHAMFER], "recognized-edges", "Recognized edges"),
        GuidedFinish => GeometryDeclaration {
            alternatives: &[&[Primary, LowerGuide, UpperGuide]],
            ..declared(&[
                GeometryRole {
                    label: "Surface between guides",
                    purpose: Some(GeometryPurpose::GuidedSurface),
                    inputs: &[Faces],
                    ..EMPTY
                },
                GeometryRole {
                    label: "First guide",
                    ..LOWER_GUIDE
                },
                GeometryRole {
                    label: "Second guide",
                    ..UPPER_GUIDE
                },
            ])
        },
        SwarfFinish => GeometryDeclaration {
            alternatives: &[
                &[Primary],
                &[LowerGuide, UpperGuide],
                &[Primary, LowerGuide, UpperGuide],
            ],
            ..declared(&[SWARF_WALLS, LOWER_GUIDE, UPPER_GUIDE])
        },
        WrappedPocket => declared(&[WRAPPED_POCKET]),
        RotaryRough => scoped(&[ROTARY_FACES], "turned-faces", "Turned faces"),
        RotaryFinish => scoped(
            &[ROTARY_FINISH_FACES, ROTARY_BOUNDARY],
            "turned-faces",
            "Turned faces",
        ),
    }
}

/// The surface assignments this operation accepts, if it supports them.
pub fn surface_groups(kind: OpKind) -> Option<&'static GeometryRole> {
    geometry_declaration(kind).role(GeometryRoleId::SurfaceGroups)
}

#[test]
fn wall_selection_preserves_contour_chains_and_the_automatic_outline() {
    let kind = OpKind::OutsideProfile;
    let geometry = geometry_declaration(kind);
    assert_eq!(geometry.scope.unwrap().id, "part-outline");
    let role = geometry.main_chain().unwrap();
    assert!(role.inputs.contains(&Faces) && role.inputs.contains(&FaceContours));
    assert_eq!(role.face_completion, Some(FaceCompletion::Cylinder));
    assert_eq!(role.chain_kinds, OPEN_CLOSED);
    assert!(role.chain_extensions && role.chain_placement);
    let groups = surface_groups(kind).unwrap();
    assert_eq!(groups.membership, Some(SurfaceMembership::ResolvedGroups));
    assert_eq!(groups.adjustment, Some(SurfaceAdjustment::LeaveFloors));
}
