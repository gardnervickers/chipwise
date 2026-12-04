//! Wrap frames for operations planned on a cylinder chart.
//!
//! A wrap frame is a reference cylinder in the part frame. Chart coordinates
//! are (distance along the axis, arc length at the reference radius), and
//! the tool axis of a wrapped pass is the outward radial direction. Any
//! machine whose admissible orientations include those directions can run
//! the operation. No rotary layout is assumed.

pub mod pocket;

use std::fmt;

use chipwise_camcore::chart::{ChartGeometry, CylinderChart};
use chipwise_geom::{FaceId, GeomError, Point2, Point3, Polyline2, SurfaceHint, TriMesh, Unit3};
use chipwise_kinematics::{Admissible, MachineModel, Setup};
use chipwise_tools::RotarySide;

pub use pocket::WrappedPocket;

/// Directions sampled per turn when certifying that a wrap is reachable.
const REACH_SAMPLES_PER_TURN: f64 = 72.0;

/// A wrapped operation's reference cylinder could not be used.
#[derive(Debug)]
pub enum WrapError {
    /// The face has no analytic cylinder to wrap on.
    NotCylindrical(FaceId),
    /// The machine has no table rotary that carries the part.
    NoPartRotary,
    /// The setup or cylinder cannot define a chart.
    Geometry(GeomError),
    /// A radial tool direction on the cylinder is outside the machine's orientations.
    Unreachable {
        /// Radial direction that was requested, in the part frame.
        axis: Unit3,
        /// Angular distance to the nearest admissible direction, in radians.
        error_rad: f64,
    },
    /// A point to unroll lies off the reference cylinder.
    OffCylinder {
        /// The offending part-frame point.
        point: Point3,
        /// Its signed radial distance from the reference radius, in millimetres.
        deviation_mm: f64,
    },
}

impl fmt::Display for WrapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotCylindrical(face) => {
                write!(f, "Face {} is not a cylinder to wrap on", face.0)
            }
            Self::NoPartRotary => f.write_str("The machine has no rotary table carrying the part"),
            Self::Geometry(error) => error.fmt(f),
            Self::Unreachable { axis, error_rad } => write!(
                f,
                "The machine cannot hold the tool radial to the wrap cylinder at {:?}. Nearest orientation is {:.3}° away",
                axis.get().to_array(),
                error_rad.to_degrees()
            ),
            Self::OffCylinder {
                point,
                deviation_mm,
            } => write!(
                f,
                "Geometry at {point} is {deviation_mm:.4} mm off the wrap cylinder"
            ),
        }
    }
}

impl std::error::Error for WrapError {}

impl From<GeomError> for WrapError {
    fn from(error: GeomError) -> Self {
        Self::Geometry(error)
    }
}

/// A reference cylinder and its seam in the part frame.
#[derive(Clone, Copy, Debug)]
pub struct WrapFrame {
    chart: CylinderChart,
    origin: Point3,
    axis: Unit3,
    radius: f64,
}

impl WrapFrame {
    /// Wrap on an explicit cylinder. The seam direction sets chart arc zero.
    pub fn on_cylinder(
        origin: Point3,
        axis: Unit3,
        radius: f64,
        seam: Unit3,
    ) -> Result<Self, WrapError> {
        Ok(Self {
            chart: CylinderChart::with_seam(origin, axis, radius, seam)?,
            origin,
            axis,
            radius,
        })
    }

    /// Wrap on an analytic cylindrical face of the part.
    pub fn from_face(part: &TriMesh, face: FaceId, seam: Unit3) -> Result<Self, WrapError> {
        let hint = part
            .faces()
            .iter()
            .find(|info| info.id == face)
            .map(|info| info.hint);
        match hint {
            Some(SurfaceHint::Cylinder {
                axis_point,
                axis,
                radius_mm,
            }) => Self::on_cylinder(axis_point, axis, radius_mm, seam),
            _ => Err(WrapError::NotCylindrical(face)),
        }
    }

    /// Wrap about the rotary table that carries the part, at a radius.
    ///
    /// The cylinder axis is that table's physical axis expressed in the part
    /// frame through the setup, so it stays fixed in the part as the table turns.
    pub fn about_part_rotary(
        machine: &MachineModel,
        setup: &Setup,
        radius: f64,
        seam: Unit3,
    ) -> Result<Self, WrapError> {
        let rotary = machine
            .rotaries()
            .first()
            .filter(|rotary| rotary.side == RotarySide::Table)
            .ok_or(WrapError::NoPartRotary)?;
        let (origin, [x, y, z]) = crate::indexed::mounting(setup);
        let to_part = |v: Point3| x * v.x + y * v.y + z * v.z;
        let axis = Unit3::new(to_part(rotary.direction.get())).ok_or(GeomError::Degenerate {
            what: "rotary axis in the part frame",
            value_mm: 0.0,
        })?;
        let point = origin + to_part(Point3::from_array(rotary.pivot));
        Self::on_cylinder(point, axis, radius, seam)
    }

    /// The planning chart.
    pub fn chart(&self) -> &CylinderChart {
        &self.chart
    }

    /// Reference radius in millimetres.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Cylinder axis direction in the part frame.
    pub fn axis(&self) -> Unit3 {
        self.axis
    }

    /// Certify that the machine can hold the tool radial over a chart arc
    /// range, given in continuous arc millimetres at the reference radius.
    ///
    /// Orientation sets of the supported machines are unions of great
    /// circles, bands and points, so a radial family is inside one exactly
    /// when its samples are, up to the angular tolerance.
    pub fn check_reachable(
        &self,
        machine: &MachineModel,
        setup: &Setup,
        arc: std::ops::RangeInclusive<f64>,
        tolerance_rad: f64,
    ) -> Result<(), WrapError> {
        let admissible = Admissible::for_machine(machine, setup);
        let turn = std::f64::consts::TAU * self.radius;
        let span = (arc.end() - arc.start()).clamp(0.0, turn);
        let steps = (span / turn * REACH_SAMPLES_PER_TURN).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let v = arc.start() + span * i as f64 / steps as f64;
            let axis = self.chart.lift(Point2::new(0.0, v), 0.0)?.normal;
            let projection = admissible.project(axis);
            if projection.error_rad > tolerance_rad {
                return Err(WrapError::Unreachable {
                    axis,
                    error_rad: projection.error_rad,
                });
            }
        }
        Ok(())
    }

    /// Unroll part-frame points on the cylinder into one continuous chart
    /// polyline. Winding is preserved: each point takes the branch nearest
    /// its predecessor, so a path that circles the part keeps every turn.
    ///
    /// Points farther than `tolerance_mm` from the reference radius are
    /// refused instead of being projected.
    pub fn unroll(&self, points: &[Point3], tolerance_mm: f64) -> Result<Polyline2, WrapError> {
        let mut unrolled: Vec<Point2> = Vec::with_capacity(points.len());
        for &point in points {
            let offset = point - self.origin;
            let radial = offset - self.axis.get() * offset.dot(self.axis.get());
            let deviation_mm = radial.length() - self.radius;
            if !deviation_mm.is_finite() || deviation_mm.abs() > tolerance_mm {
                return Err(WrapError::OffCylinder {
                    point,
                    deviation_mm,
                });
            }
            let q = self.chart.to_chart(point)?;
            unrolled.push(match unrolled.last() {
                Some(&previous) => self.chart.unwrap_near(q, previous),
                None => q,
            });
        }
        Ok(Polyline2::new(unrolled)?)
    }
}

#[cfg(test)]
mod tests;
