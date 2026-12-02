//! How operation kinds read their target picks. Kinds are native engine kinds.

/// Kinds whose picked faces are their target faces.
const PICKED_TARGET_FACES: &[&str] = &["facing", "wall_finish", "outside_profile"];

/// Contour edge picks may also resolve onto candidates of these kinds.
const CONTOUR_EDGE_TARGETS: &[(&str, &[&str])] = &[("outside_profile", &["wall_finish"])];

/// Kinds whose cutting load follows the face-milling model in workholding checks.
const FACE_MILLING: &[&str] = &["facing"];

/// Kinds whose finished flat faces the surface finishing strategies avoid.
pub(crate) const FLAT_FACE_OWNERS: &[&str] = &["flat_finish"];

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
