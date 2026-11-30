//! Part-frame clearance routes for L3 sweep. Machine-space routing belongs to L4.

use std::f64::consts::FRAC_PI_4;

use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_toolpath::{Clearance, Feed, MoveKind, Pose};

use super::{AxisArc, Intent, MOVE_LIMIT, SpanReplay, pose};
use crate::Error;

// Keep synthetic clearance points inclusive when rigid transforms put an
// originally coplanar or co-radial endpoint a few ulps inside the surface.
const NUMERICAL_CLEARANCE_MM: f64 = 1e-10;
const NUMERICAL_AXIS_RAD: f64 = 1e-14;

impl SpanReplay<'_> {
    pub(super) fn reposition(
        &mut self,
        from: Pose,
        to: Pose,
        via: Clearance,
        tolerance: f64,
    ) -> Result<(), Error> {
        match via {
            Clearance::Plane { point, normal } => {
                if !point.is_finite() {
                    return Err(self.invalid("Clearance plane requires a finite point"));
                }
                let outward = normal.get().normalize();
                let project = |p: Point3| {
                    let lift = (point - p).dot(outward);
                    if !lift.is_finite() || lift > NUMERICAL_CLEARANCE_MM {
                        p + outward * lift
                    } else {
                        p
                    }
                };
                let a = pose(project(from.tip), from.axis);
                let b = pose(project(to.tip), to.axis);
                self.rapid(0, from, a, MoveKind::Retract, outward)?;
                self.rapid(1, a, b, MoveKind::Link, outward)?;
                self.rapid(2, b, to, MoveKind::Rapid, outward)
            }
            Clearance::Cylinder {
                point,
                axis,
                radius,
            } => self.radial_reposition(
                from,
                to,
                Radial {
                    center: point,
                    axis: Some(axis),
                    radius,
                    tolerance,
                },
            ),
            Clearance::Sphere { center, radius } => self.radial_reposition(
                from,
                to,
                Radial {
                    center,
                    axis: None,
                    radius,
                    tolerance,
                },
            ),
        }
    }

    fn rapid(
        &mut self,
        item: usize,
        from: Pose,
        to: Pose,
        kind: MoveKind,
        turn_hint: Vec3,
    ) -> Result<(), Error> {
        if (to.tip - from.tip).abs().max_element() <= NUMERICAL_CLEARANCE_MM
            && from.axis.angle_to(&to.axis) <= NUMERICAL_AXIS_RAD
        {
            return Ok(());
        }
        self.interpolate(
            item,
            from,
            to,
            Intent::untagged(kind, Feed::Rapid),
            Some(turn_hint),
        )
    }

    fn radial_reposition(&mut self, from: Pose, to: Pose, via: Radial) -> Result<(), Error> {
        if !via.center.is_finite()
            || !via.radius.is_finite()
            || via.radius <= 0.0
            || !via.tolerance.is_finite()
            || via.tolerance <= 0.0
        {
            return Err(self.invalid(
                "Radial clearance requires a finite centre, positive radius and chord tolerance",
            ));
        }
        let axial_direction = via.axis.map_or(Vec3::ZERO, |axis| axis.get().normalize());
        let a = via.coordinates(from, axial_direction).ok_or_else(|| {
            self.invalid("Cannot determine an outward clearance direction at the start pose")
        })?;
        let b = via.coordinates(to, axial_direction).ok_or_else(|| {
            self.invalid("Cannot determine an outward clearance direction at the destination pose")
        })?;
        let radial_hint = via
            .axis
            .map_or(from.axis.get(), |_| axial_direction.cross(a.radial.get()));
        let arc = AxisArc::new(a.radial, b.radial, Some(radial_hint))
            .ok_or_else(|| self.invalid("Cannot determine the clearance rotation"))?;
        let axes = AxisArc::new(from.axis, to.axis, Some(arc.tangent))
            .ok_or_else(|| self.invalid("Cannot determine the clearance tool-axis rotation"))?;
        let radius = via.radius.max(a.radius).max(b.radius);
        let max_step = ((8.0 * via.tolerance).sqrt() / radius.sqrt()).min(FRAC_PI_4);
        let count = (arc.angle / max_step).ceil().max(1.0);
        if !count.is_finite() || count > MOVE_LIMIT.saturating_sub(self.motion.moves.len()) as f64 {
            return Err(self.invalid("Clearance route exceeds the L3 subdivision budget"));
        }
        let count = count as usize;
        // A circumscribed path keeps chord midpoints outside the requested
        // clearance cylinder or sphere. Both terminal legs travel radially.
        let envelope = radius / (arc.angle / (2.0 * count as f64)).cos();
        let outer = |fraction: f64| {
            let axial = a.axial + (b.axial - a.axial) * fraction;
            pose(
                via.center + axial_direction * axial + arc.at(fraction).get() * envelope,
                axes.at(fraction),
            )
        };
        let mut previous = outer(0.0);
        self.rapid(0, from, previous, MoveKind::Retract, radial_hint)?;
        for index in 1..=count {
            let next = outer(index as f64 / count as f64);
            self.rapid(1, previous, next, MoveKind::Link, radial_hint)?;
            previous = next;
        }
        self.rapid(2, previous, to, MoveKind::Rapid, radial_hint)
    }
}

struct Radial {
    center: Point3,
    axis: Option<Unit3>,
    radius: f64,
    tolerance: f64,
}

struct Coordinates {
    axial: f64,
    radial: Unit3,
    radius: f64,
}

impl Radial {
    fn coordinates(&self, pose: Pose, axial_direction: Vec3) -> Option<Coordinates> {
        let delta = pose.tip - self.center;
        let axial = delta.dot(axial_direction);
        let ray = delta - axial_direction * axial;
        if !ray.is_finite() {
            return None;
        }
        let radius = ray.x.hypot(ray.y).hypot(ray.z);
        let tool_axis = pose.axis.get();
        let hint = tool_axis - axial_direction * tool_axis.dot(axial_direction);
        let radial = Unit3::new(ray).or_else(|| Unit3::new(hint))?;
        Some(Coordinates {
            axial,
            radial,
            radius,
        })
    }
}
