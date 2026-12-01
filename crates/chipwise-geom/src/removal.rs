use serde::{Deserialize, Serialize};

use crate::{Frame, Point3, PointIn, Rigid, Unit3, UnitIn};

/// A finite part-frame volume in which a specific operation may cut the target.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CylinderDimensions")]
pub struct RemovalCylinder {
    mouth: Point3,
    axis_out: Unit3,
    depth_mm: f64,
    radius_mm: f64,
}

#[derive(Deserialize)]
struct CylinderDimensions {
    mouth: Point3,
    axis_out: Unit3,
    depth_mm: f64,
    radius_mm: f64,
}

impl TryFrom<CylinderDimensions> for RemovalCylinder {
    type Error = &'static str;

    fn try_from(dimensions: CylinderDimensions) -> Result<Self, Self::Error> {
        Self::new(
            dimensions.mouth,
            dimensions.axis_out,
            dimensions.depth_mm,
            dimensions.radius_mm,
        )
        .ok_or("Removal cylinder needs finite dimensions and positive radius and depth")
    }
}

impl RemovalCylinder {
    /// The cylinder extends `depth_mm` from `mouth` opposite `axis_out`.
    pub fn new(mouth: Point3, axis_out: Unit3, depth_mm: f64, radius_mm: f64) -> Option<Self> {
        (mouth.is_finite()
            && depth_mm.is_finite()
            && depth_mm > 0.0
            && radius_mm.is_finite()
            && radius_mm > 0.0
            && (mouth - axis_out.get() * depth_mm).is_finite())
        .then_some(Self {
            mouth,
            axis_out,
            depth_mm,
            radius_mm,
        })
    }

    /// Centre of the top cap in the part frame.
    pub fn mouth(self) -> Point3 {
        self.mouth
    }

    /// Unit axis pointing out of the mouth.
    pub fn axis_out(self) -> Unit3 {
        self.axis_out
    }

    /// Separation of the two caps in millimetres.
    pub fn depth_mm(self) -> f64 {
        self.depth_mm
    }

    /// Distance of the side from the axis in millimetres.
    pub fn radius_mm(self) -> f64 {
        self.radius_mm
    }

    /// Express the cylinder in another rigid frame.
    pub fn transformed<A: Frame, B: Frame>(self, transform: &Rigid<A, B>) -> Option<Self> {
        Self::new(
            transform.apply_point(PointIn::new(self.mouth)).into_inner(),
            transform
                .apply_unit(UnitIn::new(self.axis_out))
                .into_inner(),
            self.depth_mm,
            self.radius_mm,
        )
    }

    /// Signed Euclidean distance, negative within the finite cylinder.
    pub fn signed_distance(self, point: Point3) -> f64 {
        let delta = point - self.mouth;
        let axis = self.axis_out.get();
        let z = delta.dot(axis);
        let radial = delta.cross(axis).length() - self.radius_mm;
        let axial = z.max(-self.depth_mm - z);
        radial.max(0.0).hypot(axial.max(0.0)) + radial.max(axial).min(0.0)
    }
}
