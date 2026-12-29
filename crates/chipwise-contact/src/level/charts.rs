use std::f64::consts::TAU;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use chipwise_geom::{
    Aabb2, Chart, ChartGeometry, Part, Point2, Point3, PointIn, Rigid, StandardChart, Unit3,
    UnitIn, Vec3,
};
use rayon::prelude::*;

use super::fibres::{LevelContact, insert, intersect};
use super::rotary::RotarySweep;
use super::{Fibre, FibreDirection, LevelChart, finite_error};
use crate::clearance::level_probe_span;
use crate::pose::checked_direction;
use crate::{ContactError, LocateQuery, ToolPose};

/// A chart perpendicular to a fixed tool axis.
///
/// The chart frame's +Z is the tool axis. A chart point (x, y) lifts at the
/// supplied signed height in the frame, measured from its origin.
pub struct PlanarLevel<'c, 'm> {
    contact: &'c LevelContact<'m>,
    frame: Rigid<Chart, Part>,
    height: f64,
    axes: [Unit3; 3],
    stop: Option<&'c AtomicBool>,
}

impl<'c, 'm> PlanarLevel<'c, 'm> {
    /// Define the chart and its signed height in millimetres.
    pub fn new(
        contact: &'c LevelContact<'m>,
        frame: Rigid<Chart, Part>,
        height: f64,
    ) -> Result<Self, ContactError> {
        let axes = [Unit3::X, Unit3::Y, Unit3::Z]
            .map(|axis| frame.apply_unit(UnitIn::new(axis)).into_inner());
        let level = Self {
            contact,
            frame,
            height,
            axes,
            stop: None,
        };
        level.pose(Point2::ZERO)?;
        Ok(level)
    }

    /// Poll a request's stop flag during planar casts. A stopped cast
    /// returns [ContactError::Stopped] and supplies no partial fibre.
    pub fn with_stop(mut self, stop: &'c AtomicBool) -> Self {
        self.stop = Some(stop);
        self
    }

    fn check_stop(&self, location: Point3) -> Result<(), ContactError> {
        if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return Err(ContactError::Stopped { location });
        }
        Ok(())
    }

    /// Use the frame of a standard plane. The tool axis follows its normal.
    pub fn from_chart(
        contact: &'c LevelContact<'m>,
        chart: &dyn ChartGeometry,
        depth: f64,
    ) -> Result<Option<Self>, ContactError> {
        match chart.standard() {
            Some(StandardChart::Plane(frame)) => Self::new(contact, frame, depth).map(Some),
            _ => Ok(None),
        }
    }
}

impl LevelChart for PlanarLevel<'_, '_> {
    fn numerical_tolerance(&self) -> f64 {
        self.contact.numerical_tolerance()
    }

    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
        let local = point.extend(self.height);
        if !local.is_finite() {
            return Err(finite_error("Planar level point and height", None));
        }
        let tip = self.frame.apply_point(PointIn::new(local)).into_inner();
        if !tip.is_finite() {
            return Err(finite_error("Planar level tip", None));
        }
        self.check_stop(tip)?;
        Ok(ToolPose {
            tip,
            axis: self.axes[2],
        })
    }

    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        let (along, coordinate) = match direction {
            FibreDirection::X => (self.axes[0], Point2::Y),
            FibreDirection::Y => (self.axes[1], Point2::X),
        };
        let guides: Result<Vec<_>, _> = fixed
            .iter()
            .map(|&cross| self.pose(coordinate * cross).map(|pose| pose.tip))
            .collect();
        let guides = guides?;
        let result =
            self.contact
                .blocked_fibres(&guides, self.axes[2].get(), along.get(), limits)?;
        if let Some(&guide) = guides.first() {
            self.check_stop(guide)?;
        }
        Ok(result)
    }

    fn linear_fibre(&self, from: Point2, to: Point2) -> Result<Option<Fibre>, ContactError> {
        let guide = self.pose(from)?.tip;
        let delta = to - from;
        let length = delta.length();
        if length == 0.0 {
            return Ok(None);
        }
        let direction = self.axes[0].get() * delta.x + self.axes[1].get() * delta.y;
        let basis = self
            .contact
            .basis(guide, self.axes[2].get(), direction, [0.0, length])?;
        let fibre =
            self.contact
                .fibre(guide, basis, [0.0, length], &mut Default::default(), false)?;
        self.check_stop(guide)?;
        Ok(Some(fibre))
    }

    fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
        self.contact.blocked_at(self.pose(point)?)
    }
}

/// A radial chart on a cylinder around a fixed axis line.
///
/// Coordinates are `(x, s)`, in axial millimetres and arc length at the
/// reference radius. The direct constructor uses the level radius as its
/// reference. The second coordinate wraps at `2πR`. At `s=0` the tip
/// lies along the seam radial and positive `s` turns around the rotary
/// axis by the right-hand rule. The tool axis always points radially out.
pub struct CylinderLevel<'c, 'm> {
    contact: &'c LevelContact<'m>,
    origin: Point3,
    rotary: Unit3,
    seam: Unit3,
    tangent: Vec3,
    radius: f64,
    reference_radius: f64,
    arc_stretch: f64,
    period: f64,
    motion_per_arc: f64,
    axial_extent: [f64; 2],
    sweep: OnceLock<Option<RotarySweep>>,
}

impl<'c, 'm> CylinderLevel<'c, 'm> {
    /// Define a cylinder. The two input directions must be perpendicular.
    pub fn new(
        contact: &'c LevelContact<'m>,
        origin: Point3,
        rotary_axis: Vec3,
        seam_radial: Vec3,
        radius: f64,
    ) -> Result<Self, ContactError> {
        Self::with_reference_radius(contact, origin, rotary_axis, seam_radial, radius, radius)
    }

    /// Use a standard cylinder's origin, axis, seam and reference period.
    /// The depth changes the physical radius while the chart coordinates
    /// remain in arc length at the standard cylinder's reference radius.
    pub fn from_chart(
        contact: &'c LevelContact<'m>,
        chart: &dyn ChartGeometry,
        depth: f64,
    ) -> Result<Option<Self>, ContactError> {
        match chart.standard() {
            Some(StandardChart::Cylinder {
                origin,
                axis,
                radius,
                radial,
                ..
            }) => Self::with_reference_radius(
                contact,
                origin,
                axis.get(),
                radial.get(),
                radius + depth,
                radius,
            )
            .map(Some),
            _ => Ok(None),
        }
    }

    fn with_reference_radius(
        contact: &'c LevelContact<'m>,
        origin: Point3,
        rotary_axis: Vec3,
        seam_radial: Vec3,
        radius: f64,
        reference_radius: f64,
    ) -> Result<Self, ContactError> {
        if !origin.is_finite() || !radius.is_finite() {
            return Err(finite_error(
                "Cylinder level origin or radius",
                origin.is_finite().then_some(origin),
            ));
        }
        let period = TAU * reference_radius;
        let arc_stretch = radius / reference_radius;
        // A tool point has radial coordinate at most R + z in magnitude
        // along the cylinder normal, with a tangential offset at most r.
        let [a, b] = contact.z.map(|z| (radius + z).abs());
        let motion_per_arc = chipwise_trig::hypot(a.max(b), contact.radius) / reference_radius;
        if radius <= 0.0
            || period <= 0.0
            || !period.is_finite()
            || arc_stretch <= 0.0
            || !arc_stretch.is_finite()
            || !motion_per_arc.is_finite()
        {
            return Err(ContactError::InvalidGrid {
                location: origin,
                what: "Supply a positive, representable cylinder radius",
            });
        }
        let rotary = checked_direction(rotary_axis, "Rotary axis", origin)?;
        let seam = checked_direction(seam_radial, "Cylinder seam radial", origin)?;
        if rotary.get().dot(seam.get()).abs() > 16.0 * f64::EPSILON {
            return Err(ContactError::InvalidPushDirection {
                location: Some(origin),
            });
        }
        let tangent = rotary.get().cross(seam.get()).normalize();
        let seam = checked_direction(tangent.cross(rotary.get()), "Cylinder seam radial", origin)?;
        Ok(Self {
            contact,
            origin,
            rotary,
            seam,
            tangent,
            radius,
            reference_radius,
            arc_stretch,
            period,
            motion_per_arc,
            axial_extent: contact.projection_range(origin, rotary.get()),
            sweep: OnceLock::new(),
        })
    }

    fn axial(&self, s: f64, limits: [f64; 2]) -> Result<Fibre, ContactError> {
        let pose = self.pose(Point2::new(0.0, s))?;
        let basis = self
            .contact
            .basis(pose.tip, pose.axis.get(), self.rotary.get(), limits)?;
        self.contact
            .fibre(pose.tip, basis, limits, &mut Default::default(), false)
    }

    fn angular(&self, x: f64, limits: [f64; 2]) -> Result<Fibre, ContactError> {
        let origin = self.pose(Point2::new(x, limits[0]))?;
        let threshold = self.sign_threshold(origin);
        let tolerance = self.numerical_tolerance();
        let [axial_low, axial_high] = self.axial_extent;
        let pad = 64.0
            * f64::EPSILON
            * (1.0 + origin.tip.abs().max_element() + self.contact.radius + x.abs());
        if x + self.contact.radius < axial_low - pad || x - self.contact.radius > axial_high + pad {
            return Ok(Fibre::default());
        }
        if limits[0] == limits[1] {
            let blocked = self.blocked(Point2::new(x, limits[0]))?;
            return Ok(Fibre {
                blocked: if blocked { vec![limits] } else { vec![] },
                unresolved: vec![],
            });
        }
        // A grazing approach can have a much smaller distance derivative
        // than the motion bound. Sample more finely than the requested
        // boundary bracket so a shallow crossing can still fit inside it.
        let min_step = (tolerance / 1024.0).min(self.contact.tolerance * 0.125);
        let (bvh, profile) = self.contact.rotary_inputs();
        let sweep = self.sweep.get_or_init(|| {
            if self.contact.rotary_ball_has_shank() {
                return None;
            }
            RotarySweep::new(
                bvh,
                profile,
                self.origin,
                self.rotary.get(),
                self.seam.get(),
                self.tangent,
                self.radius,
            )
        });
        let fibre = sweep.as_ref().map(|sweep| sweep.fibre(x));
        let (bottom, top) = profile.z_range();
        // The weave frequently requests short, clipped fibres. Cast past
        // each limit to establish an opposite phase for a boundary that
        // lands within its uncertainty bracket near that limit.
        let clipped = limits[1] - limits[0] < self.period * 0.75;
        let work_limits = if fibre.is_some() && clipped {
            [limits[0] - 2.0 * tolerance, limits[1] + 2.0 * tolerance]
        } else {
            limits
        };
        let classify = |s: f64, half: f64| -> Result<Option<bool>, ContactError> {
            let state = if let Some(fibre) = &fibre {
                let angle = TAU * (s.rem_euclid(self.period) / self.period);
                match fibre.surface(angle, half / self.reference_radius) {
                    Some(false) if fibre.is_closed() && !fibre.probe_reaches_part() => Some(false),
                    Some(false) => {
                        let pose = self.pose(Point2::new(x, s))?;
                        let z = bottom.midpoint(top);
                        let probe = pose.tip + z * pose.axis.get();
                        if fibre.is_closed() {
                            Some(bvh.is_inside(probe))
                        } else {
                            let reach = 2.0
                                * (self.radius + z).abs()
                                * chipwise_trig::sin(
                                    (half / self.reference_radius).min(std::f64::consts::PI) * 0.5,
                                );
                            level_probe_span(self.contact.rotary_mesh_source(), probe, reach)
                        }
                    }
                    state => state,
                }
            } else {
                let travel = self.motion_per_arc * half;
                let query_tolerance = (travel * 0.125).clamp(self.contact.tolerance * 0.0001, 0.02);
                let distance = self.contact.distance(
                    self.pose(Point2::new(x, s))?,
                    query_tolerance,
                    threshold,
                    travel,
                )?;
                if distance.free_radius >= travel {
                    Some(false)
                } else if distance.blocked_radius > travel {
                    Some(true)
                } else {
                    None
                }
            };
            Ok(state)
        };
        let mut result = Fibre::default();
        let mut stack = Vec::new();
        let mut pending: Option<[f64; 2]> = None;
        let mut prior = None;
        let mut work = 0;
        let width = work_limits[1] - work_limits[0];
        let (chunks, work_limit) = if fibre.is_some() {
            (
                (8.0 * (width / self.period)).ceil().clamp(1.0, 64.0) as usize,
                8192,
            )
        } else {
            (1, 65_536)
        };
        let mut chunk = 0;
        let mut start = work_limits[0];
        loop {
            if stack.is_empty() {
                if chunk == chunks {
                    break;
                }
                chunk += 1;
                let end = if chunk == chunks {
                    work_limits[1]
                } else {
                    width.mul_add(chunk as f64 / chunks as f64, work_limits[0])
                };
                stack.push([start, end]);
                start = end;
                work = 0;
            }
            let Some([low, high]) = stack.pop() else {
                break;
            };
            work += 1;
            let mid = low.midpoint(high);
            let half = (high - mid).max(mid - low);
            let state = classify(mid, half)?;
            if fibre.is_some()
                && clipped
                && state.is_none()
                && high - low <= tolerance
                && let Some(before) = classify(low, 0.0)?
                && let Some(after) = classify(high, 0.0)?
                && before != after
            {
                if let Some(span) = pending.take() {
                    record_transition(&mut result, span, prior, before, tolerance);
                }
                // Every possible transition in this slab lies inside the
                // accepted bracket. Include it through its free-side end.
                insert(&mut result.blocked, [low, high]);
                prior = Some(after);
                continue;
            }
            if state.is_none()
                && high - low > min_step
                && mid != low
                && mid != high
                && work < work_limit
            {
                stack.push([mid, high]);
                stack.push([low, mid]);
                continue;
            }
            if let Some(blocked) = state {
                if let Some(span) = pending.take() {
                    record_transition(&mut result, span, prior, blocked, tolerance);
                }
                if blocked {
                    insert(&mut result.blocked, [low, high]);
                }
                prior = Some(blocked);
            } else {
                let start = pending.map_or(low, |span| span[0]);
                pending = Some([start, high]);
            }
        }
        if let Some(span) = pending {
            insert(&mut result.unresolved, span);
        }
        if work_limits != limits {
            result.blocked = result
                .blocked
                .into_iter()
                .filter_map(|span| intersect(span, limits))
                .collect();
            result.unresolved = result
                .unresolved
                .into_iter()
                .filter_map(|span| intersect(span, limits))
                .collect();
        }
        Ok(result)
    }

    fn sign_threshold(&self, pose: ToolPose) -> f64 {
        (128.0
            * f64::EPSILON
            * (1.0
                + pose.tip.abs().max_element()
                + self.contact.radius
                + self.contact.z[0].abs().max(self.contact.z[1].abs())))
        .min(self.numerical_tolerance() * 0.125)
    }
}

fn record_transition(
    result: &mut Fibre,
    span: [f64; 2],
    prior: Option<bool>,
    after: bool,
    tolerance: f64,
) {
    if prior.is_some_and(|before| before != after) && span[1] - span[0] <= tolerance {
        insert(&mut result.blocked, span);
    } else {
        insert(&mut result.unresolved, span);
    }
}

impl LevelChart for CylinderLevel<'_, '_> {
    fn period(&self) -> Option<f64> {
        Some(self.period)
    }

    fn metric_stretch(&self, _cell: Aabb2) -> Option<f64> {
        Some(self.arc_stretch.max(1.0))
    }

    fn numerical_tolerance(&self) -> f64 {
        (self.contact.contact_share * 0.01).max(self.contact.numerical_tolerance())
    }

    fn pose(&self, point: Point2) -> Result<ToolPose, ContactError> {
        if !point.is_finite() {
            return Err(finite_error("Cylinder level point", Some(self.origin)));
        }
        let angle = TAU * (point.y.rem_euclid(self.period) / self.period);
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        let axis = checked_direction(
            cos * self.seam.get() + sin * self.tangent,
            "Radial tool axis",
            self.origin,
        )?;
        let tip = self.origin + point.x * self.rotary.get() + self.radius * axis.get();
        if !tip.is_finite() {
            return Err(finite_error("Cylinder level tip", Some(self.origin)));
        }
        Ok(ToolPose { tip, axis })
    }

    fn lift_chord_deviation(&self, from: Point2, to: Point2) -> f64 {
        let arc = (to.y - from.y).abs();
        arc * (arc / self.reference_radius) * 0.125 * self.arc_stretch
    }

    fn fibres(
        &self,
        direction: FibreDirection,
        fixed: &[f64],
        limits: [f64; 2],
    ) -> Result<Vec<Fibre>, ContactError> {
        LocateQuery::new(self.origin, Vec3::Z, Vec3::X, limits[0], limits[1])?;
        let fibres: Vec<_> = fixed
            .par_iter()
            .map(|&coordinate| match direction {
                FibreDirection::X => self.axial(coordinate, limits),
                FibreDirection::Y => self.angular(coordinate, limits),
            })
            .collect();
        fibres.into_iter().collect()
    }

    fn blocked(&self, point: Point2) -> Result<bool, ContactError> {
        self.contact.blocked_at(self.pose(point)?)
    }
}
