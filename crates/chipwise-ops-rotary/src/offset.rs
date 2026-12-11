//! Holding the tool off the rotary axis line: the contact offset.
//!
//! The tool stays parallel to the radial direction it would have had, but
//! its axis passes the rotary axis at a sideways distance, so it touches a
//! round away from its own centre: off the dead centre of a ball, where the
//! cutting speed is zero, or on the outer teeth of a flat end mill. Fusion
//! calls this Tool Offset, Creo TOOL_AXIS_OFFSET, the turn-milling
//! literature eccentricity.

use chipwise_camcore::{
    axis::{AxisCtx, AxisFreedom, AxisPolicy, AxisRequest, PassPoint},
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{FingerprintHasher, PlanError, Projection},
};
use chipwise_geom::{Point3, Unit3, glam::DQuat};

/// The chart's outward direction turned about the rotary axis so that the
/// tool's axis line passes the rotary axis `offset` millimetres to the side,
/// positive turning the same way as the chart's arcs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffsetNormal {
    /// A point on the rotary axis.
    pub origin: Point3,
    /// The rotary axis direction.
    pub direction: Unit3,
    /// Sideways distance of the tool's axis line from the rotary axis, mm.
    pub offset: f64,
}

impl OffsetNormal {
    /// The tool axis for a guide point whose chart normal is `normal`.
    pub fn turned(&self, guide: Point3, normal: Unit3) -> Unit3 {
        let from = guide - self.origin;
        let axis = self.direction.get();
        let radius = (from - axis * from.dot(axis)).length();
        if radius <= self.offset.abs() {
            return normal;
        }
        // The line through the guide along the turned axis passes the
        // rotary axis at the offset.
        let turn = -chipwise_trig::asin(self.offset / radius);
        Unit3::new(DQuat::from_axis_angle(axis, turn) * normal.get()).unwrap_or(normal)
    }
}

impl AxisPolicy for OffsetNormal {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-offset-normal");
        for value in self.origin.to_array() {
            h.write_f64(value);
        }
        for value in self.direction.get().to_array() {
            h.write_f64(value);
        }
        h.write_f64(self.offset);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(
            self.turned(at.guide, at.chart_normal),
            AxisFreedom::Flexible,
        )
    }
}

/// A pattern whose chart passes are located along the tool's axis rather
/// than the chart normal, as an offset tool's must be.
pub struct AlongTool<'a>(pub &'a dyn Pattern);

impl Pattern for AlongTool<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = self.0.generate(ctx)?;
        for pass in &mut passes {
            if let Pass::Chart { projection, .. } = pass {
                *projection = Some(Projection::ToolAxis);
            }
        }
        Ok(passes)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        self.0.fingerprint(h);
        h.write_str("chipwise/along-tool");
    }
}

#[cfg(test)]
mod tests {
    use chipwise_geom::Vec3;

    use super::*;

    /// The turned axis through a guide passes the rotary axis at the offset.
    #[test]
    fn the_turned_axis_passes_the_rotary_axis_at_the_offset() {
        let policy = OffsetNormal {
            origin: Point3::ZERO,
            direction: Unit3::X,
            offset: 2.0,
        };
        let guide = Point3::new(5.0, 0.0, 10.0);
        let axis = policy.turned(guide, Unit3::Z).get();
        // Distance from the X axis to the line guide + s axis.
        let along = Vec3::X;
        let normal = axis.cross(along).normalize();
        let distance = guide.dot(normal).abs();
        assert!((distance - 2.0).abs() < 1e-9, "{distance}");
        // Still square to the rotary axis.
        assert!(axis.x.abs() < 1e-12);
        // Inside the offset the axis is left alone.
        assert_eq!(
            policy.turned(Point3::new(0.0, 0.0, 1.0), Unit3::Z),
            Unit3::Z
        );
    }
}
