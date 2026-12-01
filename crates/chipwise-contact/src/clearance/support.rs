//! Clearance helpers over the shared WP-10 pose and error types.

use chipwise_geom::{Aabb3, Bvh, GeomError, Point3};

pub(super) use crate::{ContactError, ToolPose};

pub(super) fn candidate_triangles(
    bvh: &Bvh<'_>,
    bounds: &Aabb3,
    out: &mut Vec<u32>,
) -> Result<(), GeomError> {
    bvh.triangles_in_aabb_with_simd(bounds, out, bvh.simd_candidates_enabled())
}

pub(super) fn invalid(location: Point3, message: impl Into<String>) -> ContactError {
    ContactError::Clearance {
        location,
        message: message.into(),
    }
}
