// Temporary WP-10 compatibility types. Replace these imports when pose.rs and error.rs land.
use chipwise_geom::{Aabb3, Bvh, GeomError, Part, Point3, Rigid, Tool, Unit3, Vec3};
use serde::{Deserialize, Serialize};
use std::fmt;

/// A programmed tool tip and unit direction toward the spindle, in the part frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolPose {
    /// Programmed tip in millimetres.
    pub tip: Point3,
    /// Unit axis from the tip toward the spindle.
    pub axis: Unit3,
}

impl ToolPose {
    /// Maps the part frame to the tool frame, with a deterministic perpendicular X.
    ///
    /// The tip must be finite. The orientation is still available at a zero origin
    /// if the given translation cannot be represented.
    pub fn to_tool_frame(self) -> Rigid<Part, Tool> {
        let (x, y) = self.axis.any_orthonormal_pair();
        Rigid::<Tool, Part>::from_axes(self.tip, x, y, 1e-12)
            .or_else(|_| Rigid::from_axes(Point3::ZERO, x, y, 1e-12))
            .map(|frame| frame.inverse())
            .unwrap_or_else(|_| {
                // Valid Unit3 values always supply a finite orthonormal basis.
                Rigid::<Tool, Part>::from_rotation_translation(
                    chipwise_geom::glam::DQuat::IDENTITY,
                    Vec3::ZERO,
                )
                .expect("identity rigid transform")
                .inverse()
            })
    }
}

pub(super) fn candidate_triangles(
    bvh: &Bvh<'_>,
    bounds: &Aabb3,
    out: &mut Vec<u32>,
) -> Result<(), GeomError> {
    bvh.triangles_in_aabb(bounds, out)
}

/// A contact query could not be evaluated from its supplied geometry or options.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ContactError {
    /// Invalid clearance input or unrepresentable geometry.
    Clearance {
        /// Part-frame location associated with the query.
        location: Point3,
        /// Explanation suitable for a planning error.
        message: String,
    },
}

impl fmt::Display for ContactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clearance { location, message } => {
                write!(f, "{message} at {location} mm")
            }
        }
    }
}

impl std::error::Error for ContactError {}

pub(super) fn invalid(location: Point3, message: impl Into<String>) -> ContactError {
    ContactError::Clearance {
        location,
        message: message.into(),
    }
}
