//! Canonical part-frame replay of a clearance request. This describes a
//! geometric route for stock and fixture queries. Physical machine travel
//! still requires independent joint lowering and clearance checks.

use crate::{Clearance, MoveKind, Pose};
use chipwise_geom::{Point3, Unit3, Vec3};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

// A rigid transform can put an endpoint a few ulps inside its own surface.
const NUMERICAL_CLEARANCE_MM: f64 = 1e-10;
const NUMERICAL_AXIS_RAD: f64 = 1e-14;

/// One part-frame segment, with the source phase of the reposition.
pub struct ClearanceLeg {
    /// Withdrawal (0), surface traverse (1), or approach (2).
    pub item: usize,
    /// Non-cutting movement intent.
    pub kind: MoveKind,
    /// Starting tool pose.
    pub from: Pose,
    /// Ending tool pose.
    pub to: Pose,
}

/// A clearance request could not be represented as a bounded pose sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteError {
    /// Invalid surface or undefined outward direction.
    Geometry(&'static str),
    /// The route needs more chords than the caller can accept.
    Budget,
}

impl RouteError {
    /// Reason for refusing the route.
    pub fn message(self) -> &'static str {
        match self {
            Self::Geometry(reason) => reason,
            Self::Budget => "Clearance route exceeds the subdivision budget",
        }
    }
}

struct Orbit {
    arc: AxisArc,
    radius: f64,
}

impl Clearance {
    /// Withdraw, traverse outside the specified surface, then approach.
    /// Curved transfers use circumscribed chords. Split tool-axis turns at
    /// most 90 degrees apart so no segment needs an ambiguous half-turn.
    /// The two terminal legs do not count against the subdivision budget.
    pub fn replay_legs(
        self,
        from: Pose,
        to: Pose,
        chord_mm: f64,
        max_chords: usize,
    ) -> Result<impl Iterator<Item = ClearanceLeg>, RouteError> {
        use RouteError::Geometry;
        if !from.tip.is_finite() || !to.tip.is_finite() {
            return Err(Geometry("Clearance endpoints must be finite"));
        }
        let (start, end, orbit, hint) = match self {
            Self::Plane { point, normal } => {
                if !point.is_finite() {
                    return Err(Geometry("Clearance plane requires a finite point"));
                }
                let outward = normal.get().normalize();
                let project = |p: Point3| {
                    let lift = (point - p).dot(outward);
                    if lift > NUMERICAL_CLEARANCE_MM {
                        p + outward * lift
                    } else {
                        p
                    }
                };
                (project(from.tip), project(to.tip), None, outward)
            }
            radial => {
                let via = match radial {
                    Self::Cylinder {
                        point,
                        axis,
                        radius,
                    } => Radial {
                        center: point,
                        axis: Some(axis),
                        radius,
                    },
                    Self::Sphere { center, radius } => Radial {
                        center,
                        axis: None,
                        radius,
                    },
                    Self::Plane { .. } => unreachable!(),
                };
                if !via.center.is_finite()
                    || !via.radius.is_finite()
                    || via.radius <= 0.0
                    || !chord_mm.is_finite()
                    || chord_mm <= 0.0
                {
                    return Err(Geometry(
                        "Radial clearance requires a finite centre, positive radius and chord tolerance",
                    ));
                }
                let axial = via.axis.map_or(Vec3::ZERO, |axis| axis.get().normalize());
                let a = via.coordinates(from, axial).ok_or(Geometry(
                    "Cannot determine an outward clearance direction at the start pose",
                ))?;
                let b = via.coordinates(to, axial).ok_or(Geometry(
                    "Cannot determine an outward clearance direction at the destination pose",
                ))?;
                let radial_hint = via
                    .axis
                    .map_or(from.axis.get(), |_| axial.cross(a.radial.get()));
                let arc = AxisArc::new(a.radial, b.radial, Some(radial_hint))
                    .ok_or(Geometry("Cannot determine the clearance rotation"))?;
                let hint = arc.tangent;
                let radius = via.radius.max(a.radius).max(b.radius);
                (
                    via.center + axial * a.axial,
                    via.center + axial * b.axial,
                    Some(Orbit { arc, radius }),
                    hint,
                )
            }
        };
        let axes = AxisArc::new(from.axis, to.axis, Some(hint)).ok_or(Geometry(
            "Cannot determine the clearance tool-axis rotation",
        ))?;
        let mut count = (axes.angle / FRAC_PI_2).ceil().max(1.0);
        if let Some(orbit) = &orbit {
            // A tangent polygon reaches r / cos(step/2) at its vertices.
            // Solve for the step using tan to retain precision for a tiny
            // chord tolerance relative to the radius.
            let ratio = chord_mm / orbit.radius;
            let step = (2. * chipwise_trig::atan((ratio * (2. + ratio)).sqrt())).min(FRAC_PI_4);
            count = count.max((orbit.arc.angle / step).ceil());
        }
        if !count.is_finite() || count > max_chords as f64 || count >= (usize::MAX - 2) as f64 {
            return Err(RouteError::Budget);
        }
        let count = count as usize;
        // Tangency at every chord midpoint keeps the entire transfer
        // outside the requested cylinder or sphere.
        let envelope = orbit
            .as_ref()
            .map_or(0., |o| o.radius / chipwise_trig::cos(o.arc.angle / (2. * count as f64)));
        if !envelope.is_finite() || !start.is_finite() || !end.is_finite() {
            return Err(Geometry("Clearance route is not representable"));
        }
        let mut previous = from;
        Ok((0..=count + 1).filter_map(move |i| {
            let (next, item, kind) = if i > count {
                (to, 2, MoveKind::Rapid)
            } else {
                let f = i as f64 / count as f64;
                let mut tip = if i == count { end } else { start.lerp(end, f) };
                if let Some(ref orbit) = orbit {
                    tip += orbit.arc.at(f).get() * envelope;
                }
                let kind = if i == 0 {
                    MoveKind::Retract
                } else {
                    MoveKind::Link
                };
                (
                    Pose {
                        tip,
                        axis: axes.at(f),
                    },
                    usize::from(i != 0),
                    kind,
                )
            };
            if (next.tip - previous.tip).abs().max_element() <= NUMERICAL_CLEARANCE_MM
                && next.axis.angle_to(&previous.axis) <= NUMERICAL_AXIS_RAD
            {
                return None;
            }
            let leg = ClearanceLeg {
                from: previous,
                to: next,
                item,
                kind,
            };
            previous = next;
            Some(leg)
        }))
    }
}

struct Radial {
    center: Point3,
    axis: Option<Unit3>,
    radius: f64,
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
        let radius = chipwise_trig::hypot(chipwise_trig::hypot(ray.x, ray.y), ray.z);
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

/// Shortest rotation of a direction, with a chosen tangent for a half turn.
pub struct AxisArc {
    from: Unit3,
    to: Unit3,
    tangent: Vec3,
    angle: f64,
}

impl AxisArc {
    /// Antipodal directions require a turn hint. If that hint is parallel to
    /// the starting axis, use a deterministic perpendicular direction.
    pub fn new(from: Unit3, to: Unit3, turn_hint: Option<Vec3>) -> Option<Self> {
        let a = from.get().normalize();
        let b = to.get().normalize();
        let cross = a.cross(b);
        let sine = chipwise_trig::hypot(chipwise_trig::hypot(cross.x, cross.y), cross.z);
        let cosine = a.dot(b);
        let angle = chipwise_trig::atan2(sine, cosine);
        let tangent = if sine > 0.0 {
            (cross / sine).cross(a)
        } else if cosine > 0.0 {
            Vec3::ZERO
        } else {
            let hint = turn_hint?;
            Unit3::new(hint - a * hint.dot(a))
                .unwrap_or_else(|| from.any_orthonormal_pair().0)
                .get()
        };
        Some(Self {
            from,
            to,
            tangent,
            angle,
        })
    }

    /// Total rotation in radians.
    pub fn angle(&self) -> f64 {
        self.angle
    }

    /// Orientation at a fraction of the turn, clamped to its two endpoints.
    pub fn at(&self, fraction: f64) -> Unit3 {
        if fraction <= 0.0 {
            return self.from;
        }
        if fraction >= 1.0 {
            return self.to;
        }
        let (sin, cos) = chipwise_trig::sin_cos(fraction * self.angle);
        Unit3::new(self.from.get() * cos + self.tangent * sin).unwrap_or(self.from)
    }
}
