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
        let radial = axis.x.hypot(axis.y);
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
        let indices = if bands.len() == 1 {
            &self.indices
        } else {
            &self.union
        };
        Self::transform(&mut self.triangles, bvh, pose, frame, indices).map_err(|_| invalid())?;
        Ok(frame)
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
        for &index in indices {
            let vertices = mesh.triangles()[index as usize];
            // Subtract the guide before rotating to retain local precision.
            let points = vertices.map(|v| {
                frame
                    .apply_vec(VecIn::new(mesh.vertices()[v as usize] - pose.tip))
                    .into_inner()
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
