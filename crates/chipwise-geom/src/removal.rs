//! Closed convex volumes where an operation may remove design material.

use serde::{Deserialize, Serialize};

use crate::{Aabb3, Point3, Unit3, Vec3};

/// A half-space whose interior lies against the outward normal.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovalPlane {
    /// A point on the plane.
    pub at: Point3,
    /// Outward normal in the part frame.
    pub normal: Unit3,
}

impl RemovalPlane {
    fn distance(self, point: Point3) -> f64 {
        (point - self.at).dot(self.normal.get())
    }
}

/// A bounded convex volume described by its outward planes and an enclosing box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovalVolume {
    bounds: Aabb3,
    planes: Vec<RemovalPlane>,
}

impl RemovalVolume {
    /// The enclosure is also applied as six additional planes. Supply finite
    /// coordinates and the inward side of every face of the closed solid.
    pub fn new(bounds: Aabb3, planes: Vec<RemovalPlane>) -> Option<Self> {
        (bounds.min.is_finite()
            && bounds.max.is_finite()
            && bounds.min.cmplt(bounds.max).all()
            && !planes.is_empty()
            && planes.iter().all(|plane| plane.at.is_finite()))
        .then_some(Self { bounds, planes })
    }

    /// Enclosing axes-aligned bounds in the part frame.
    pub fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    /// Half-spaces defining the volume, in addition to the enclosing box.
    pub fn planes(&self) -> &[RemovalPlane] {
        &self.planes
    }

    /// Point membership, including the boundary.
    pub fn contains(&self, point: Point3) -> bool {
        self.bounds.contains_point(point) && self.planes.iter().all(|p| p.distance(point) <= 0.0)
    }

    /// Certifies coverage of a target box by this single convex cell.
    pub fn covers_box(&self, bounds: Aabb3) -> bool {
        self.bounds.contains_point(bounds.min)
            && self.bounds.contains_point(bounds.max)
            && self.planes.iter().all(|plane| {
                let n = plane.normal.get();
                let support = Vec3::select(n.cmpge(Vec3::ZERO), bounds.max, bounds.min);
                plane.distance(support) <= 0.0
            })
    }
}

/// A finite union of closed removal volumes. Membership does not depend on
/// which cell covers a point, so overlapping curve segments and joins are valid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RemovalVolumes(Vec<RemovalVolume>);

impl RemovalVolumes {
    /// Collect the convex cells for one operation.
    pub fn new(cells: Vec<RemovalVolume>) -> Self {
        Self(cells)
    }

    /// Whether the union has no cells.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Convex cells in deterministic construction order.
    pub fn cells(&self) -> &[RemovalVolume] {
        &self.0
    }

    /// Tests part-frame membership in the union.
    pub fn contains(&self, point: Point3) -> bool {
        self.0.iter().any(|cell| cell.contains(point))
    }
}
