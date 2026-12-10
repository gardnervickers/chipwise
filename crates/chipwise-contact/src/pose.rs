//! Part-frame tool placement and shared BVH candidate gathering.

use chipwise_cutter::BoundingCylinder;
use chipwise_geom::glam::DQuat;
use chipwise_geom::{Bvh, Part, Point3, Rigid, Tool, Unit3, Vec3, VecIn};
use serde::{Deserialize, Serialize};

use crate::{ContactBackend, ContactError};

/// A programmed tip and its axis, both expressed in the part frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[repr(C)]
pub struct ToolPose {
    /// The programmed point in millimetres.
    pub tip: Point3,
    /// Direction from the tip toward the spindle.
    pub axis: Unit3,
}

impl ToolPose {
    /// Maps the tip to the origin and the axis to +Z.
    ///
    /// Tool X is the part-frame +X rotated by the shortest rotation from
    /// +Z to the axis. At the singular direction -Z the rotation is 180°
    /// about +X. Revolved cutter geometry is independent of this roll.
    /// Returns an error for a non-finite or unrepresentable tip.
    pub fn to_tool_frame(self) -> Result<Rigid<Part, Tool>, ContactError> {
        let axis = self.axis.get().normalize();
        let radial = chipwise_trig::hypot(axis.x, axis.y);
        let from_tool = if radial == 0.0 {
            if axis.z < 0.0 {
                DQuat::from_xyzw(1.0, 0.0, 0.0, 0.0)
            } else {
                DQuat::IDENTITY
            }
        } else {
            // The half-angle formula avoids subtracting nearly equal
            // numbers close to either pole.
            let (sin, cos) = if axis.z >= 0.0 {
                let cos = ((1.0 + axis.z) / 2.0).sqrt();
                (radial / (2.0 * cos), cos)
            } else {
                let sin = ((1.0 - axis.z) / 2.0).sqrt();
                (sin, radial / (2.0 * sin))
            };
            DQuat::from_xyzw(-axis.y / radial * sin, axis.x / radial * sin, 0.0, cos)
        };
        let rotation = from_tool.conjugate();
        Rigid::from_rotation_translation(rotation, rotation * -self.tip).map_err(|_| {
            ContactError::NonFinite {
                what: "Tool frame origin",
                location: self.tip.is_finite().then_some(self.tip),
            }
        })
    }
}

pub(crate) struct ToolTriangle {
    pub(crate) index: u32,
    pub(crate) vertices: [u32; 3],
    pub(crate) points: [Point3; 3],
}

#[derive(Default)]
pub(crate) struct CandidateScratch {
    indices: Vec<u32>,
    simd: bool,
    union: Vec<u32>,
    pub(crate) triangles: Vec<ToolTriangle>,
}

impl CandidateScratch {
    pub(crate) fn batch(backend: ContactBackend) -> Self {
        Self {
            simd: backend == ContactBackend::Simd,
            ..Self::default()
        }
    }

    /// Gather the caller's closed axial bands. The sweep range shifts each
    /// band along the pose axis. Use [0, 0] for stationary clearance.
    /// The transformed triangles retain source indices and winding.
    pub(crate) fn gather(
        &mut self,
        bvh: &Bvh<'_>,
        pose: ToolPose,
        bands: &[BoundingCylinder],
        sweep: [f64; 2],
        padding: f64,
    ) -> Result<Rigid<Part, Tool>, ContactError> {
        let frame = pose.to_tool_frame()?;
        self.gather_bounds(bvh, pose, bands, sweep, padding)?;
        let indices = if bands.len() == 1 {
            &self.indices
        } else {
            &self.union
        };
        Self::transform(&mut self.triangles, bvh, pose, frame, indices).map_err(|_| {
            ContactError::NonFinite {
                what: "Swept tool bounds or relative mesh coordinates",
                location: Some(pose.tip),
            }
        })?;
        Ok(frame)
    }

    pub(crate) fn gather_bounds(
        &mut self,
        bvh: &Bvh<'_>,
        pose: ToolPose,
        bands: &[BoundingCylinder],
        sweep: [f64; 2],
        padding: f64,
    ) -> Result<&[u32], ContactError> {
        let axis = pose.axis.get().normalize();
        let invalid = || ContactError::NonFinite {
            what: "Swept tool bounds or relative mesh coordinates",
            location: Some(pose.tip),
        };
        self.union.clear();
        self.triangles.clear();
        for band in bands {
            let a = pose.tip + axis * (sweep[0] + band.z_low);
            let b = pose.tip + axis * (sweep[1] + band.z_high);
            bvh.triangles_near_segment_cylinder_with_simd(
                a,
                b,
                band.r_max + padding,
                &mut self.indices,
                self.simd,
            )
            .map_err(|_| invalid())?;
            if bands.len() > 1 {
                self.union.extend_from_slice(&self.indices);
            }
        }
        if bands.len() > 1 {
            self.union.sort_unstable();
            self.union.dedup();
        }
        Ok(if bands.len() == 1 {
            &self.indices
        } else {
            &self.union
        })
    }

    /// Transforms an ordered conservative candidate list for this pose.
    pub(crate) fn gather_indices(
        &mut self,
        bvh: &Bvh<'_>,
        pose: ToolPose,
        indices: &[u32],
    ) -> Result<Rigid<Part, Tool>, ContactError> {
        let frame = pose.to_tool_frame()?;
        self.triangles.clear();
        Self::transform(&mut self.triangles, bvh, pose, frame, indices).map_err(|()| {
            ContactError::NonFinite {
                what: "Relative mesh coordinates",
                location: Some(pose.tip),
            }
        })?;
        Ok(frame)
    }

    fn transform(
        triangles: &mut Vec<ToolTriangle>,
        bvh: &Bvh<'_>,
        pose: ToolPose,
        frame: Rigid<Part, Tool>,
        indices: &[u32],
    ) -> Result<(), ()> {
        let mesh = bvh.mesh();
        let z_up = pose.axis.get().normalize() == Vec3::Z;
        for &index in indices {
            let vertices = mesh.triangles()[index as usize];
            // Subtract the guide before rotating to retain local precision.
            let points = vertices.map(|v| {
                let point = mesh.vertices()[v as usize] - pose.tip;
                if z_up {
                    relative_z_up(point, frame)
                } else {
                    frame.apply_vec(VecIn::new(point)).into_inner()
                }
            });
            if !points.iter().all(|p| p.is_finite()) {
                return Err(());
            }
            triangles.push(ToolTriangle {
                index,
                vertices,
                points,
            });
        }
        Ok(())
    }
}

/// With the identity rotation, each finite nonzero component is unchanged.
/// Preserve the quaternion expression for signed zeros and invalid inputs.
#[inline]
pub(crate) fn relative_z_up(point: Point3, frame: Rigid<Part, Tool>) -> Point3 {
    if point.is_finite() && point.x != 0.0 && point.y != 0.0 && point.z != 0.0 {
        point
    } else {
        frame.apply_vec(VecIn::new(point)).into_inner()
    }
}

pub(crate) fn checked_direction(
    direction: Vec3,
    what: &'static str,
    location: Point3,
) -> Result<Unit3, ContactError> {
    if !direction.is_finite() {
        return Err(ContactError::NonFinite {
            what,
            location: location.is_finite().then_some(location),
        });
    }
    Unit3::new(direction).ok_or(ContactError::ZeroDirection { what, location })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_frame_fast_path_matches_quaternion_bits() {
        let pose = ToolPose {
            tip: Point3::new(-0.0, 9.0, -0.0),
            axis: Unit3::Z,
        };
        let frame = pose.to_tool_frame().unwrap();
        let values = [-0.0, 0.0, f64::MIN_POSITIVE, f64::from_bits(1), f64::MAX];
        let nan = f64::from_bits(0x7ff8_0000_0000_0042);
        for x in values {
            for y in values {
                for z in values.into_iter().chain([nan, f64::INFINITY]) {
                    let p = Point3::new(x, y, z);
                    let expected = frame.apply_vec(VecIn::new(p)).into_inner();
                    assert_eq!(
                        expected.to_array().map(f64::to_bits),
                        relative_z_up(p, frame).to_array().map(f64::to_bits)
                    );
                }
            }
        }
    }
}
