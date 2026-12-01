//! Tool-axis fields in the part frame. Every direction points toward the spindle.
//! Values supplied by a policy are primary requests, before axis constraints.

use std::f64::consts::PI;

use chipwise_geom::{Point3, Polyline3, Unit3};

use crate::pipeline::FingerprintHasher;

use super::{AxisCtx, AxisFreedom, AxisPolicy, AxisPolicyError, AxisRequest, PassPoint};

/// Orient relative to the contact normal and directed feed tangent.
///
/// Let `n` be the outward contact normal, or the chart normal before
/// contact. Let `f` be the unit feed tangent projected perpendicular to
/// `n`. Apply right-handed lead about `n × f`, then right-handed lean about
/// `f`, with both rotation axes taken in the original frame. Positive lead
/// points the spindle forward along feed. Positive lean points it toward
/// `f × n`. A feed parallel to `n` has no signed tangent frame and requests
/// `n` with zero lead and lean.
///
/// With a ball nose on a verified outward spherical source face, use the
/// sphere's radial normal through the located ball center.
#[derive(Debug, Clone, Copy)]
pub struct LeadLean {
    /// Right-handed rotation about `n × f`, in radians.
    pub lead: f64,
    /// Right-handed rotation about the projected feed `f`, in radians.
    pub lean: f64,
}

impl AxisPolicy for LeadLean {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/lead-lean");
        h.write_f64(self.lead);
        h.write_f64(self.lean);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let normal = at.contact_normal.unwrap_or(at.chart_normal);
        let n = normal.get().normalize();
        let desired = Unit3::new(n.cross(at.feed_direction.get()).cross(n))
            .and_then(|f| {
                let f = f.get();
                let (sin_lead, cos_lead) = self.lead.sin_cos();
                let (sin_lean, cos_lean) = self.lean.sin_cos();
                Unit3::new(cos_lead * (n * cos_lean - n.cross(f) * sin_lean) + f * sin_lead)
            })
            .unwrap_or(normal);
        AxisRequest::new(desired, AxisFreedom::Flexible)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        if !self.lead.is_finite() || !self.lean.is_finite() {
            return Err(AxisPolicyError::new(
                "Lead and lean must be finite radians.",
            ));
        }
        Ok(self.axis(at, ctx))
    }

    fn needs_contact_normal(&self) -> bool {
        true
    }

    fn prefers_source_normal(&self) -> bool {
        true
    }
}

/// Point the spindle toward a part-frame target, along `target - tip`.
///
/// Before contact, use the guide as the tip estimate. Coincident points
/// request the chart normal.
#[derive(Debug, Clone, Copy)]
pub struct TowardPoint(pub Point3);

impl AxisPolicy for TowardPoint {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/toward-point");
        h.write_value(&self.0);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        target_axis(at, self.0, false)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        validate_target(self.0)?;
        Ok(self.axis(at, ctx))
    }

    fn needs_contact(&self) -> bool {
        true
    }
}

/// Point the spindle away from a part-frame target, along `tip - target`.
///
/// Before contact, use the guide as the tip estimate. Coincident points
/// request the chart normal.
#[derive(Debug, Clone, Copy)]
pub struct FromPoint(pub Point3);

impl AxisPolicy for FromPoint {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/from-point");
        h.write_value(&self.0);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        target_axis(at, self.0, true)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        validate_target(self.0)?;
        Ok(self.axis(at, ctx))
    }

    fn needs_contact(&self) -> bool {
        true
    }
}

/// Point the spindle toward the curve point closest to the tip.
///
/// The part-frame polyline is searched by Euclidean distance to its segments.
/// Equal minima prefer the earliest position on the curve. Before contact,
/// use the guide as the tip estimate. At coincidence, use the chart normal.
#[derive(Debug, Clone)]
pub struct TowardCurve(pub Polyline3);

impl AxisPolicy for TowardCurve {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/toward-curve");
        h.write_value(&self.0);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        target_axis(
            at,
            self.0.closest_point(at.tip.unwrap_or(at.guide)).1,
            false,
        )
    }

    fn needs_contact(&self) -> bool {
        true
    }
}

/// Point the spindle away from the curve point closest to the tip.
///
/// The part-frame polyline is searched by Euclidean distance to its segments.
/// Equal minima prefer the earliest position on the curve. Before contact,
/// use the guide as the tip estimate. At coincidence, use the chart normal.
#[derive(Debug, Clone)]
pub struct FromCurve(pub Polyline3);

impl AxisPolicy for FromCurve {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/from-curve");
        h.write_value(&self.0);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        target_axis(at, self.0.closest_point(at.tip.unwrap_or(at.guide)).1, true)
    }

    fn needs_contact(&self) -> bool {
        true
    }
}

fn validate_target(target: Point3) -> Result<(), AxisPolicyError> {
    target
        .is_finite()
        .then_some(())
        .ok_or(AxisPolicyError::new("Axis target point must be finite."))
}

fn target_axis(at: &PassPoint, point: Point3, away: bool) -> AxisRequest {
    let tip = at.tip.unwrap_or(at.guide);
    let delta = point - tip;
    let delta = if delta.is_finite() {
        delta
    } else {
        point * 0.5 - tip * 0.5
    };
    let axis = Unit3::new(if away { -delta } else { delta }).unwrap_or(at.chart_normal);
    AxisRequest::new(axis, AxisFreedom::Flexible)
}

/// Project the contact normal into the equator of a part-frame rotary axis.
///
/// For rotary unit axis `a` and contact normal `n`, use the normalized
/// `(a × n) × a`. Before contact, and when `n` is parallel to `a`, project
/// the chart normal instead. If it too is parallel, use the first
/// deterministic perpendicular direction of [Unit3::any_orthonormal_pair].
#[derive(Debug, Clone, Copy)]
pub struct NormalToAxis {
    /// Part-frame rotary axis defining the plane of the projected normal.
    pub axis: Unit3,
}

impl AxisPolicy for NormalToAxis {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/normal-to-axis");
        h.write_value(&self.axis);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        let a = self.axis.get();
        let project = |n: Unit3| Unit3::new(a.cross(n.get()).cross(a));
        let desired = at
            .contact_normal
            .and_then(project)
            .or_else(|| project(at.chart_normal))
            .unwrap_or_else(|| self.axis.any_orthonormal_pair().0);
        AxisRequest::new(desired, AxisFreedom::Flexible)
    }

    fn needs_contact_normal(&self) -> bool {
        true
    }
}

/// A field of prescribed swarf rulings along the lifted guide.
pub trait RulingSource: Send + Sync {
    /// Return the part-frame spindle direction at guide arc length in mm.
    fn ruling(&self, guide_parameter: f64) -> Unit3;

    /// Append a stable identity and the complete input to the ruling field.
    /// The default opts an operation using these rulings out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }
}

/// Request the supplied ruling at each guide parameter with exact freedom.
///
/// Ruling directions already point from tip to spindle. The source supplies
/// a unit direction at every guide position, including its endpoints.
pub struct Ruled<'a> {
    /// Source of the prescribed directions.
    pub source: &'a dyn RulingSource,
}

impl AxisPolicy for Ruled<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/ruled");
        self.source.fingerprint(h);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.source.ruling(at.guide_parameter), AxisFreedom::Exact)
    }
}

/// Interpolate part-frame orientations at keyed guide arc lengths.
///
/// Between adjacent keys, rotate the first axis along the shortest spherical
/// arc by fraction `(s - s0) / (s1 - s0)`. A key is returned exactly and the
/// nearest end key is held outside the keyed interval. Adjacent equal
/// directions are constant. Opposite directions require an intermediate key.
#[derive(Debug, Clone)]
pub struct Interpolated {
    keys: Vec<(f64, Unit3)>,
}

impl Interpolated {
    /// Validate a nonempty list of increasing finite nonnegative lengths in mm.
    pub fn new(keys: Vec<(f64, Unit3)>) -> Result<Self, AxisPolicyError> {
        if keys.is_empty() || keys.iter().any(|(s, _)| !s.is_finite() || *s < 0.0) {
            return Err(AxisPolicyError::new(
                "Supply at least one key at a finite nonnegative guide length.",
            ));
        }
        for pair in keys.windows(2) {
            let [(start, a), (end, b)] = [pair[0], pair[1]];
            if start >= end {
                return Err(AxisPolicyError::new(
                    "Orientation key lengths must be strictly increasing.",
                ));
            }
            if a.angle_to(&b) >= PI - 1.0e-12 {
                return Err(AxisPolicyError::new(
                    "Antipodal orientation keys need an intermediate direction.",
                ));
            }
        }
        Ok(Self { keys })
    }

    /// The validated guide arc lengths and orientations.
    pub fn keys(&self) -> &[(f64, Unit3)] {
        &self.keys
    }

    fn sample(&self, s: f64) -> Unit3 {
        let index = self.keys.partition_point(|(key, _)| *key < s);
        if index == 0 {
            return self.keys[0].1;
        }
        let (s0, a) = self.keys[index - 1];
        let Some(&(s1, b)) = self.keys.get(index) else {
            return a;
        };
        if s1 == s {
            return b;
        }
        let theta = a.angle_to(&b);
        let u = a.get().normalize();
        let Some(tangent) = Unit3::new(u.cross(b.get()).cross(u)) else {
            return a;
        };
        let (sin, cos) = (theta * ((s - s0) / (s1 - s0))).sin_cos();
        Unit3::new(u * cos + tangent.get() * sin).unwrap_or(a)
    }
}

impl AxisPolicy for Interpolated {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/interpolated-axis");
        h.write_value(&self.keys);
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.sample(at.guide_parameter), AxisFreedom::Flexible)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        if !at.guide_parameter.is_finite() {
            return Err(AxisPolicyError::new("The guide arc length must be finite."));
        }
        Ok(self.axis(at, ctx))
    }

    fn guide_keys(&self) -> &[(f64, Unit3)] {
        self.keys()
    }
}
