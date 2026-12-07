//! Closed volumes where an operation may remove design material.

use serde::{Deserialize, Serialize};

use crate::{Aabb3, Frame, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3};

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

    fn transformed<A: Frame, B: Frame>(self, transform: &Rigid<A, B>) -> Self {
        Self {
            at: transform.apply_point(PointIn::new(self.at)).into_inner(),
            normal: transform.apply_unit(UnitIn::new(self.normal)).into_inner(),
        }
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

    fn transformed<A: Frame, B: Frame>(&self, transform: &Rigid<A, B>) -> Option<Self> {
        // The old box contributes six planes. A rotated enclosing box may
        // include additional space, so keep those exact planes as well.
        let bounds = Aabb3::from_points((0..8).map(|corner| {
            let p = Point3::from_array(std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    self.bounds.min[axis]
                } else {
                    self.bounds.max[axis]
                }
            }));
            transform.apply_point(PointIn::new(p)).into_inner()
        }));
        let mut planes = self.planes.clone();
        for axis in [Unit3::X, Unit3::Y, Unit3::Z] {
            planes.push(RemovalPlane {
                at: self.bounds.min,
                normal: -axis,
            });
            planes.push(RemovalPlane {
                at: self.bounds.max,
                normal: axis,
            });
        }
        Self::new(
            bounds,
            planes
                .into_iter()
                .map(|plane| plane.transformed(transform))
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum RemovalShape {
    Convex(RemovalVolume),
    Cylinder(RemovalCylinder),
}

/// A finite union of closed removal volumes. Membership does not depend on
/// which cell covers a point, so overlapping curve segments and joins are valid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RemovalVolumes(Vec<RemovalShape>);

impl RemovalVolumes {
    /// Collect the convex cells for one operation.
    pub fn new(cells: Vec<RemovalVolume>) -> Self {
        Self(cells.into_iter().map(RemovalShape::Convex).collect())
    }

    /// Collect finite, analytical cylinders for one operation.
    pub fn from_cylinders(cylinders: Vec<RemovalCylinder>) -> Self {
        Self(cylinders.into_iter().map(RemovalShape::Cylinder).collect())
    }

    /// Adds another set's volumes to this one.
    pub fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// Whether the union has no cells.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Convex cells in deterministic construction order.
    pub fn cells(&self) -> impl Iterator<Item = &RemovalVolume> {
        self.0.iter().filter_map(|shape| match shape {
            RemovalShape::Convex(cell) => Some(cell),
            RemovalShape::Cylinder(_) => None,
        })
    }

    /// Analytical cylinders in deterministic construction order.
    pub fn cylinders(&self) -> impl Iterator<Item = &RemovalCylinder> {
        self.0.iter().filter_map(|shape| match shape {
            RemovalShape::Cylinder(cylinder) => Some(cylinder),
            RemovalShape::Convex(_) => None,
        })
    }

    /// Whether any analytical cylinders are authorized.
    pub fn has_cylinders(&self) -> bool {
        self.cylinders().next().is_some()
    }

    /// Tests part-frame membership in the union.
    pub fn contains(&self, point: Point3) -> bool {
        self.deviation_distance(point) <= 0.0
    }

    /// Distance to authorized removal for stock deviation measurements.
    /// Convex cells provide membership and cylinders also provide their exact exterior distance.
    pub fn deviation_distance(&self, point: Point3) -> f64 {
        let mut nearest = f64::INFINITY;
        for shape in &self.0 {
            let distance = match shape {
                RemovalShape::Convex(cell) if cell.contains(point) => return 0.0,
                RemovalShape::Convex(_) => f64::INFINITY,
                RemovalShape::Cylinder(cylinder) => cylinder.signed_distance(point),
            };
            if distance <= 0.0 {
                return 0.0;
            }
            nearest = nearest.min(distance);
        }
        nearest
    }

    /// Express every volume in another rigid frame.
    pub fn transformed<A: Frame, B: Frame>(&self, transform: &Rigid<A, B>) -> Option<Self> {
        self.0
            .iter()
            .map(|shape| match shape {
                RemovalShape::Convex(cell) => cell.transformed(transform).map(RemovalShape::Convex),
                RemovalShape::Cylinder(cylinder) => {
                    cylinder.transformed(transform).map(RemovalShape::Cylinder)
                }
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_convex_volume_encoding_and_thread_cylinders_roundtrip() {
        let convex = RemovalVolume::new(
            Aabb3 {
                min: Point3::ZERO,
                max: Point3::ONE,
            },
            vec![RemovalPlane {
                at: Point3::Z,
                normal: Unit3::Z,
            }],
        )
        .unwrap();
        let existing = serde_json::to_string(&vec![convex.clone()]).unwrap();
        let volumes = RemovalVolumes::new(vec![convex]);
        assert_eq!(serde_json::to_string(&volumes).unwrap(), existing);
        assert_eq!(
            serde_json::from_str::<RemovalVolumes>(&existing).unwrap(),
            volumes
        );

        let cylinder = RemovalCylinder::new(Point3::ZERO, Unit3::Z, 4.0, 2.5).unwrap();
        let volumes = RemovalVolumes::from_cylinders(vec![cylinder]);
        let json = serde_json::to_string(&volumes).unwrap();
        let decoded: RemovalVolumes = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, volumes);
        assert_eq!(decoded.deviation_distance(Point3::new(2.5, 0.0, -2.0)), 0.0);
        assert_eq!(
            decoded.deviation_distance(Point3::new(2.75, 0.0, -2.0)),
            0.25
        );
        assert_eq!(
            decoded.deviation_distance(Point3::new(2.0, 0.0, -4.25)),
            0.25
        );
    }
}
