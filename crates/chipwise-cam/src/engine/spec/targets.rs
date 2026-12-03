//! How operation kinds read their target picks. Kinds are native engine kinds.

pub(crate) const FACING: &str = "facing";
pub const ROUGHING: &str = "roughing";
pub const FLAT_FINISH: &str = "flat_finish";
pub const WALL_FINISH: &str = "wall_finish";
pub const SLOT: &str = "slot";
pub(crate) const HOLES: &str = "holes";
pub(crate) const THREAD: &str = "thread";
pub(crate) const OUTSIDE_PROFILE: &str = "outside_profile";

/// Kinds whose picked faces are their target faces.
const PICKED_TARGET_FACES: &[&str] = &[FACING, WALL_FINISH, OUTSIDE_PROFILE];

/// Contour edge picks may also resolve onto candidates of these kinds.
const CONTOUR_EDGE_TARGETS: &[(&str, &[&str])] = &[(OUTSIDE_PROFILE, &[WALL_FINISH])];

/// Kinds whose cutting load follows the face-milling model in workholding checks.
const FACE_MILLING: &[&str] = &["facing"];

/// Kinds whose finished flat faces the surface finishing strategies avoid.
pub(crate) const FLAT_FACE_OWNERS: &[&str] = &[FLAT_FINISH];

pub(crate) fn is_facing(kind: &str) -> bool {
    kind == FACING
}

pub(crate) fn is_roughing(kind: &str) -> bool {
    kind == ROUGHING
}

pub(crate) fn is_wall_finish(kind: &str) -> bool {
    kind == WALL_FINISH
}

pub(crate) fn is_holes(kind: &str) -> bool {
    kind == HOLES
}

pub fn is_thread(kind: &str) -> bool {
    kind == THREAD
}

pub(crate) fn checks_finish_stock(kind: &str) -> bool {
    owns_flat_faces(kind) || is_wall_finish(kind)
}

pub(crate) fn picks_target_faces(kind: &str) -> bool {
    PICKED_TARGET_FACES.contains(&kind)
}

pub(crate) fn takes_contour_edges(kind: &str) -> bool {
    CONTOUR_EDGE_TARGETS
        .iter()
        .any(|(source, _)| *source == kind)
}

pub(crate) fn contour_edges_reach(source: &str, candidate: &str) -> bool {
    CONTOUR_EDGE_TARGETS
        .iter()
        .any(|(kind, targets)| *kind == source && targets.contains(&candidate))
}

pub(crate) fn owns_flat_faces(kind: &str) -> bool {
    FLAT_FACE_OWNERS.contains(&kind)
}

pub(crate) fn face_mills(kind: &str) -> bool {
    FACE_MILLING.contains(&kind)
}
