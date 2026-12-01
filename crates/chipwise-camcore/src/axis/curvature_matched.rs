use std::f64::consts::TAU;

use chipwise_cutter::{Cutter, CutterShape, ProfilePoint, ProfileSegment};
use chipwise_geom::{Point3, SurfaceCurvature, Unit3, Vec3, tolerance::ToleranceStage};

use crate::pipeline::FingerprintHasher;

use super::{
    AdmissibleAxes, AxisCtx, AxisFreedom, AxisPolicy, AxisPolicyError, AxisRequest, ContactSeed,
    LeadLean, PassPoint,
};

// Require a positive quadratic height difference. At osculation the
// quadratic cusp model cannot determine a finite stepover.
const MIN_RELATIVE_CURVATURE: f64 = 1.0e-8;
const REACHABLE_RAD: f64 = 1.0e-10;

/// Normal-plane and swept curvature for a barrel making point contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarrelMatch {
    /// Part-frame axis toward the spindle.
    pub axis: Unit3,
    /// Contact in the cutter meridian, in millimetres from the programmed tip.
    pub contact: ProfilePoint,
    /// Cutter curvature in the normal section across the pass, in inverse mm.
    pub cross_curvature: f64,
    /// Swept cutter curvature relative to the surface, in inverse mm.
    pub relative_curvature: f64,
    /// Surface normal pointing toward the cutter.
    normal: Unit3,
    radial: Unit3,
}

impl BarrelMatch {
    /// Programmed tip that places this cutting edge at the given surface point.
    pub fn tip(self, point: Point3) -> Point3 {
        point - self.contact.z * self.axis.get() - self.contact.r * self.radial.get()
    }

    /// Surface normal into the tool at contact.
    pub const fn normal(self) -> Unit3 {
        self.normal
    }

    /// Effective cutting diameter at the controlled contact, in millimetres.
    pub fn effective_diameter_mm(self) -> f64 {
        2.0 * self.contact.r
    }

    /// Effective cutter radius in the cross-pass normal plane, in millimetres.
    pub fn effective_radius_mm(self) -> f64 {
        self.cross_curvature.recip()
    }

    /// Same-height stepover for the local quadratic cusp estimate, in mm.
    ///
    /// Assumes neighboring passes have comparable contact frames and the step
    /// is small relative to the curvature and contact-zone length scales.
    pub fn stepover_mm(self, cusp_mm: f64) -> Result<f64, AxisPolicyError> {
        let stepover = (8.0 * cusp_mm / self.relative_curvature).sqrt();
        if cusp_mm.is_finite() && cusp_mm > 0.0 && stepover.is_finite() && stepover > 0.0 {
            Ok(stepover)
        } else {
            Err(AxisPolicyError::new(
                "Barrel cusp height must yield a finite positive stepover.",
            ))
        }
    }

    /// Residual cusp height for a symmetric pair of nearby passes, in mm.
    pub fn cusp_mm(self, stepover_mm: f64) -> Result<f64, AxisPolicyError> {
        let cusp = 0.125 * self.relative_curvature * stepover_mm * stepover_mm;
        if stepover_mm.is_finite() && stepover_mm >= 0.0 && cusp.is_finite() {
            Ok(cusp)
        } else {
            Err(AxisPolicyError::new(
                "Barrel stepover must yield a finite non-negative cusp height.",
            ))
        }
    }
}

/// Circle-segment axis policy with an explicit contact-zone position.
///
/// The contact fraction is measured along the selected arc, from the tip side
/// to the spindle side. Both endpoints are excluded so the requested contact
/// lies on a smooth part of the arc. The feed tangent defines the cross-pass
/// plane. The policy minimizes cutter curvature in that plane over the contact
/// cone, subject to positive local clearance in all tangent directions.
/// Ball and bullnose cutters use the supplied lead/lean policy.
#[derive(Debug, Clone, Copy)]
pub struct CurvatureMatched {
    contact_fraction: f64,
    fallback: LeadLean,
}

impl CurvatureMatched {
    /// Construct a policy with a contact fraction strictly between zero and one.
    pub fn new(contact_fraction: f64, fallback: LeadLean) -> Result<Self, AxisPolicyError> {
        if !(contact_fraction > 0.0 && contact_fraction < 1.0) {
            return Err(AxisPolicyError::new(
                "Barrel contact fraction must be strictly inside the cutting zone (0 to 1).",
            ));
        }
        if !fallback.lead.is_finite() || !fallback.lean.is_finite() {
            return Err(AxisPolicyError::new(
                "Lead and lean must be finite radians.",
            ));
        }
        Ok(Self {
            contact_fraction,
            fallback,
        })
    }

    /// Resolve the controlled contact on a known local surface frame.
    ///
    /// For unrestricted axes this uses the analytic feasible azimuth extrema.
    /// With travel bounds, it also considers other azimuths and rechecks
    /// projected candidates against the exact profile and its cutting zone.
    pub fn sample(
        &self,
        cutter: &Cutter,
        surface: SurfaceCurvature,
        feed: Unit3,
        admissible: Option<&dyn AdmissibleAxes>,
    ) -> Result<BarrelMatch, AxisPolicyError> {
        let arc = ContactArc::new(cutter)?;
        let frame = ContactFrame::new(surface, feed)?;
        let angle = (arc.high - arc.low).mul_add(self.contact_fraction, arc.low);
        let (sin, cos) = angle.sin_cos();
        let section = arc.section(angle)?;
        let [first, second] = surface.principal_directions().map(Unit3::get);
        let form = frame.form(section);
        let preferred = if section.meridian <= section.hoop {
            frame.cross
        } else {
            frame.feed
        };
        let axis = |meridian: Vec3| Unit3::new(cos * meridian - sin * surface.normal().get());
        let score = |sample: &BarrelMatch| sample.cross_curvature;
        let constrained = |direction: Unit3| {
            let projection = admissible.map(|axes| axes.project(direction));
            if let Some(projected) = projection
                && !(0.0..=REACHABLE_RAD).contains(&projected.error_rad)
            {
                return None;
            }
            frame.evaluate(direction, section)
        };
        let select = |meridian| axis(meridian).and_then(constrained);
        if let Some(best) = select(preferred) {
            return Ok(best);
        }
        if let Some(best) = select(-preferred) {
            return Ok(best);
        }

        // At fixed polar angle the determinant of the relative curvature
        // tensor minus its required margin is affine in (m dot e0)^2.
        let [k0, k1] = surface.principal_curvatures();
        let [base0, base1] = [k0, k1].map(|k| section.hoop + k - MIN_RELATIVE_CURVATURE);
        let trace = base0 + base1 + form.delta;
        let determinant0 = (base0 + form.delta) * base1;
        let determinant1 = base0 * (base1 + form.delta);
        if trace < 0.0 || determinant0.max(determinant1) < 0.0 {
            return Err(AxisPolicyError::new(
                "The barrel's controlled contact cannot clear the local surface curvature.",
            ));
        }
        let mut best = None;
        if determinant0.min(determinant1) < 0.0 {
            let edge = -determinant1 / (determinant0 - determinant1);
            // Move just inside the boundary to avoid rounding the determinant
            // outside the feasible set when constructing the part-frame axis.
            let inside = if determinant0 > determinant1 {
                1.0
            } else {
                0.0
            };
            let squared = (inside - edge).mul_add(1.0e-9, edge).clamp(0.0, 1.0);
            let (u, v) = (squared.sqrt(), (1.0 - squared).sqrt());
            for side0 in [1.0, -1.0] {
                for side1 in [1.0, -1.0] {
                    let meridian = first * (side0 * u) + second * (side1 * v);
                    if meridian.dot(preferred) >= 0.0 {
                        for direction in [meridian, -meridian] {
                            if let Some(sample) = select(direction)
                                && best.as_ref().is_none_or(|old| score(&sample) < score(old))
                            {
                                best = Some(sample);
                            }
                        }
                    }
                }
            }
        }
        if let Some(best) = best {
            return Ok(best);
        }

        // General machine profiles can rule out both analytic optima. Sample
        // the contact cone and try projected candidates, preferring preserved
        // contact over a projection that moves it within the allowed zone.
        if let Some(axes) = admissible {
            let mut projected_best = None;
            const PROBES: usize = 96;
            for index in 0..PROBES {
                let phase = TAU * index as f64 / PROBES as f64;
                let (sin, cos) = phase.sin_cos();
                let Some(direction) = axis(cos * frame.cross + sin * frame.feed) else {
                    continue;
                };
                let projection = axes.project(direction);
                if !(0.0..=std::f64::consts::PI).contains(&projection.error_rad) {
                    continue;
                }
                if projection.error_rad <= REACHABLE_RAD {
                    if let Some(sample) = frame.evaluate(direction, section)
                        && best.as_ref().is_none_or(|old| score(&sample) < score(old))
                    {
                        best = Some(sample);
                    }
                } else if let Some(sample) = frame.at_axis(arc, projection.axis) {
                    let error = (sample.contact.z - section.point.z)
                        .hypot(sample.contact.r - section.point.r);
                    if projected_best.as_ref().is_none_or(
                        |&(old_error, old): &(f64, BarrelMatch)| {
                            error.total_cmp(&old_error).is_lt()
                                || (error == old_error && score(&sample) < score(&old))
                        },
                    ) {
                        projected_best = Some((error, sample));
                    }
                }
            }
            if let Some(best) = best.or(projected_best.map(|(_, sample)| sample)) {
                return Ok(best);
            }
        }
        Err(AxisPolicyError::new(
            "No reachable barrel orientation keeps the contact inside its cutting zone and clears the local surface curvature.",
        ))
    }

    /// Re-evaluate the barrel after an axis adjustment. The new contact must
    /// stay on the selected cutting arc and pass the local curvature check.
    pub fn at_axis(
        &self,
        cutter: &Cutter,
        surface: SurfaceCurvature,
        feed: Unit3,
        axis: Unit3,
    ) -> Result<BarrelMatch, AxisPolicyError> {
        let arc = ContactArc::new(cutter)?;
        ContactFrame::new(surface, feed)?
            .at_axis(arc, axis)
            .ok_or_else(|| {
                AxisPolicyError::new(
                    "The tilted barrel contact leaves its cutting zone or gouges the local surface.",
                )
            })
    }

    fn local_surface(
        at: &PassPoint,
        ctx: &AxisCtx<'_>,
    ) -> Result<(Point3, SurfaceCurvature), AxisPolicyError> {
        let Some(env) = ctx.env else {
            return Err(AxisPolicyError::new(
                "Curvature-matched barrel axes require a target surface.",
            ));
        };
        let found = env
            .part_bvh
            .closest_point(at.guide, f64::MAX)
            .and_then(|hit| {
                let tolerance = ctx.tolerance.share(ToleranceStage::Tessellation);
                SurfaceCurvature::at_hit(env.part_bvh.mesh(), &hit, tolerance)
                    .map(|surface| (hit.point, surface))
            });
        found.ok_or_else(|| {
            AxisPolicyError::new(
                "The guide has no regular surface neighborhood for barrel contact.",
            )
        })
    }
}

impl AxisPolicy for CurvatureMatched {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/curvature-matched");
        h.write_f64(self.contact_fraction);
        self.fallback.fingerprint(h);
    }

    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        self.try_axis(at, ctx)
            .unwrap_or_else(|_| self.fallback.axis(at, ctx))
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        match ctx.cutter.shape() {
            CutterShape::Ball { .. } | CutterShape::Bull { .. } => self.fallback.try_axis(at, ctx),
            CutterShape::Barrel { .. } => {
                let (_, surface) = Self::local_surface(at, ctx)?;
                let found = self.sample(
                    ctx.cutter,
                    surface,
                    at.feed_direction,
                    ctx.env.map(|env| env.admissible),
                )?;
                Ok(AxisRequest::new(found.axis, AxisFreedom::Flexible))
            }
            _ => Err(AxisPolicyError::new(
                "Curvature matching requires a circle-segment, ball, or bullnose cutter.",
            )),
        }
    }

    fn controls_contact(&self, cutter: &Cutter) -> bool {
        matches!(cutter.shape(), CutterShape::Barrel { .. })
    }

    fn contact_seed(
        &self,
        at: &PassPoint,
        ctx: &AxisCtx<'_>,
        axis: Unit3,
    ) -> Result<ContactSeed, AxisPolicyError> {
        let (point, surface) = Self::local_surface(at, ctx)?;
        let matched = self.at_axis(ctx.cutter, surface, at.feed_direction, axis)?;
        Ok(ContactSeed {
            tip: matched.tip(point),
            normal: matched.normal(),
        })
    }

    fn permits_contact(&self, cutter: &Cutter, contact: ProfilePoint, tolerance: f64) -> bool {
        ContactArc::new(cutter).is_ok_and(|arc| arc.contains(contact, tolerance))
    }

    fn needs_contact_normal(&self) -> bool {
        self.fallback.needs_contact_normal()
    }

    fn prefers_source_normal(&self) -> bool {
        self.fallback.prefers_source_normal()
    }
}

#[derive(Clone, Copy)]
struct ContactArc {
    center: ProfilePoint,
    radius: f64,
    low: f64,
    high: f64,
}

impl ContactArc {
    fn new(cutter: &Cutter) -> Result<Self, AxisPolicyError> {
        let Some((
            ProfileSegment::Arc {
                start, end, center, ..
            },
            length,
        )) = cutter.barrel_contact_zone()
        else {
            return Err(AxisPolicyError::new(
                "The cutter has no circular barrel contact zone.",
            ));
        };
        let radius = (start.r - center.r).hypot(start.z - center.z);
        let start_angle = (start.z - center.z).atan2(start.r - center.r);
        let end_angle = (end.z - center.z).atan2(end.r - center.r);
        let center_angle = start_angle.midpoint(end_angle);
        let half = 0.5 * length / radius;
        let (low, high) = (
            (center_angle - half).max(start_angle),
            (center_angle + half).min(end_angle),
        );
        if !(radius.is_finite() && radius > 0.0 && low < high) {
            return Err(AxisPolicyError::new(
                "The barrel contact zone does not define a convex, ascending circular edge.",
            ));
        }
        Ok(Self {
            center: *center,
            radius,
            low,
            high,
        })
    }

    fn contains(self, point: ProfilePoint, tolerance: f64) -> bool {
        let r = point.r - self.center.r;
        let z = point.z - self.center.z;
        let angle = z.atan2(r);
        let angle_tolerance = tolerance / self.radius;
        (r.hypot(z) - self.radius).abs() <= tolerance
            && angle >= self.low - angle_tolerance
            && angle <= self.high + angle_tolerance
    }

    fn section(self, angle: f64) -> Result<Section, AxisPolicyError> {
        let (sin, cos) = angle.sin_cos();
        let r = self.radius.mul_add(cos, self.center.r);
        let z = self.radius.mul_add(sin, self.center.z);
        let hoop = cos / r;
        let meridian = self.radius.recip();
        if r.is_finite()
            && z.is_finite()
            && hoop.is_finite()
            && meridian.is_finite()
            && r > 0.0
            && cos > 0.0
        {
            Ok(Section {
                point: ProfilePoint::new(r, z),
                meridian,
                hoop,
            })
        } else {
            Err(AxisPolicyError::new(
                "The requested barrel contact has no usable cutting radius.",
            ))
        }
    }
}

#[derive(Clone, Copy)]
struct Section {
    point: ProfilePoint,
    meridian: f64,
    hoop: f64,
}

#[derive(Clone, Copy)]
struct ContactFrame {
    surface: SurfaceCurvature,
    feed: Vec3,
    cross: Vec3,
}

struct ContactForm {
    xx: f64,
    xy: f64,
    yy: f64,
    delta: f64,
}

impl ContactFrame {
    fn new(surface: SurfaceCurvature, feed: Unit3) -> Result<Self, AxisPolicyError> {
        let normal = surface.normal().get();
        let cross = Unit3::new(normal.cross(feed.get()))
            .ok_or_else(|| {
                AxisPolicyError::new("Barrel feed must have a nonzero surface tangent.")
            })?
            .get();
        Ok(Self {
            surface,
            feed: cross.cross(normal),
            cross,
        })
    }

    fn at_axis(self, arc: ContactArc, axis: Unit3) -> Option<BarrelMatch> {
        let sine = -self.surface.normal().get().dot(axis.get());
        let angle = sine.clamp(-1.0, 1.0).asin();
        if !(arc.low < angle && angle < arc.high) {
            return None;
        }
        self.evaluate(axis, arc.section(angle).ok()?)
    }

    fn form(self, section: Section) -> ContactForm {
        ContactForm {
            xx: section.hoop + self.surface.form(self.cross, self.cross),
            xy: self.surface.form(self.cross, self.feed),
            yy: section.hoop + self.surface.form(self.feed, self.feed),
            delta: section.meridian - section.hoop,
        }
    }

    fn evaluate(self, axis: Unit3, section: Section) -> Option<BarrelMatch> {
        let normal = self.surface.normal();
        let n = normal.get();
        let a = axis.get();
        let sine = -a.dot(n);
        let meridian = Unit3::new(a + sine * n)?.get();
        let radial = Unit3::new(sine * a + n).map(|direction| -direction)?;
        let x = meridian.dot(self.cross);
        let y = meridian.dot(self.feed);
        let form = self.form(section);
        let xx = form.delta.mul_add(x * x, form.xx);
        let xy = form.delta.mul_add(x * y, form.xy);
        let yy = form.delta.mul_add(y * y, form.yy);
        let shifted = (xx - MIN_RELATIVE_CURVATURE) * (yy - MIN_RELATIVE_CURVATURE) - xy * xy;
        let relative = xx - xy * xy / yy;
        (xx >= MIN_RELATIVE_CURVATURE
            && yy >= MIN_RELATIVE_CURVATURE
            && shifted >= 0.0
            && relative.is_finite()
            && relative >= MIN_RELATIVE_CURVATURE)
            .then_some(BarrelMatch {
                axis,
                contact: section.point,
                cross_curvature: section.meridian * x * x + section.hoop * y * y,
                relative_curvature: relative,
                normal,
                radial,
            })
    }
}
