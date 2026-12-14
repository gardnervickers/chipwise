use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse};
use serde::{Deserialize, Deserializer, Serialize};

use crate::CutterError;

const JOIN_TOLERANCE: f64 = 1e-9;
const ANGLE_ROUNDOFF: f64 = 16.0 * f64::EPSILON;

/// Point in the cutter meridian, with coordinates in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfilePoint {
    /// Radial distance from the tool axis.
    pub r: f64,
    /// Axial coordinate measured toward the spindle.
    pub z: f64,
}

impl ProfilePoint {
    /// Creates a meridian point. A profile validates its use as an endpoint.
    pub const fn new(r: f64, z: f64) -> Self {
        Self { r, z }
    }

    fn distance(self, other: Self) -> f64 {
        (self.r - other.r).hypot(self.z - other.z)
    }

    fn reflect(self) -> Self {
        Self::new(self.r, if self.z == 0.0 { 0.0 } else { -self.z })
    }
}

/// Whether a meridian surface participates in cutting or clearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentRole {
    /// Active cutting surface.
    Cutting,
    /// Body or mounting surface for clearance.
    NonCutting,
}

/// A directed meridian segment. In the `(r, z)` plane, CCW runs from +r toward +z.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileSegment {
    /// A straight side or a radial face at constant z.
    Line {
        /// Lower/first endpoint.
        start: ProfilePoint,
        /// Upper/last endpoint.
        end: ProfilePoint,
        /// Surface use.
        role: SegmentRole,
    },
    /// A directed circular arc. The center can lie on either side of the axis.
    Arc {
        /// Lower/first endpoint.
        start: ProfilePoint,
        /// Upper/last endpoint.
        end: ProfilePoint,
        /// Meridian circle center.
        center: ProfilePoint,
        /// Traverse counterclockwise when true and clockwise when false.
        ccw: bool,
        /// Surface use.
        role: SegmentRole,
    },
}

impl ProfileSegment {
    /// First endpoint in axial chain order.
    pub const fn start(&self) -> ProfilePoint {
        match *self {
            Self::Line { start, .. } | Self::Arc { start, .. } => start,
        }
    }

    /// Last endpoint in axial chain order.
    pub const fn end(&self) -> ProfilePoint {
        match *self {
            Self::Line { end, .. } | Self::Arc { end, .. } => end,
        }
    }

    /// Whether the surface cuts or is used for clearance.
    pub const fn role(&self) -> SegmentRole {
        match *self {
            Self::Line { role, .. } | Self::Arc { role, .. } => role,
        }
    }

    pub(crate) fn arc_dimensions(self) -> Option<(f64, f64)> {
        let arc = self.arc()?;
        Some((arc.radius, arc.radius * arc.sweep.abs()))
    }

    fn with_start(self, new_start: ProfilePoint) -> Self {
        match self {
            Self::Line { end, role, .. } => Self::Line {
                start: new_start,
                end,
                role,
            },
            Self::Arc {
                end,
                center,
                ccw,
                role,
                ..
            } => Self::Arc {
                start: new_start,
                end,
                center,
                ccw,
                role,
            },
        }
    }

    fn map_points(self, map: impl Fn(ProfilePoint) -> ProfilePoint, reverse: bool) -> Self {
        let start = map(if reverse { self.end() } else { self.start() });
        let end = map(if reverse { self.start() } else { self.end() });
        match self {
            Self::Line { role, .. } => Self::Line { start, end, role },
            Self::Arc {
                center, ccw, role, ..
            } => Self::Arc {
                start,
                end,
                center: map(center),
                // Reflection in z and path reversal each change orientation.
                ccw,
                role,
            },
        }
    }

    fn arc(self) -> Option<Arc> {
        let Self::Arc {
            start,
            end,
            center,
            ccw,
            ..
        } = self
        else {
            return None;
        };
        Some(Arc::new(start, end, center, ccw))
    }

    pub(crate) fn radius_at(self, z: f64) -> f64 {
        self.radius_at_with_arc(z, || self.arc())
    }

    fn radius_at_with_arc(self, z: f64, arc: impl FnOnce() -> Option<Arc>) -> f64 {
        let start = self.start();
        let end = self.end();
        if start.z == end.z {
            return start.r.max(end.r);
        }
        if z == start.z {
            return start.r;
        }
        if z == end.z {
            return end.r;
        }
        if let Some(arc) = arc() {
            let u = (z - arc.center.z).abs().min(arc.radius);
            let axial_gap = if z < arc.center.z {
                z - (arc.center.z - arc.radius)
            } else {
                arc.center.z + arc.radius - z
            };
            let gap = if axial_gap.is_finite() {
                axial_gap.clamp(0.0, arc.radius)
            } else {
                arc.radius - u
            };
            let radial =
                (gap.sqrt() * arc.radius.sqrt() * (1.0 + u / arc.radius).sqrt()).min(arc.radius);
            return arc.center.r + if arc.outer() { radial } else { -radial };
        }
        let fraction = (z - start.z) / (end.z - start.z);
        start.r + (end.r - start.r) * fraction
    }

    fn max_radius(self, low: f64, high: f64) -> f64 {
        let mut result = self.radius_at(low).max(self.radius_at(high));
        if let Some(arc) = self.arc()
            && (low..=high).contains(&arc.center.z)
            && arc.contains_angle(0.0)
        {
            result = result.max(arc.center.r + arc.radius);
        }
        result
    }

    fn distance(self, point: ProfilePoint) -> f64 {
        let start = self.start();
        let end = self.end();
        if let Some(arc) = self.arc() {
            if arc.contains_angle(angle(point, arc.center)) {
                return (point.distance(arc.center) - arc.radius).abs();
            }
            return point.distance(start).min(point.distance(end));
        }
        let dr = end.r - start.r;
        let dz = end.z - start.z;
        let length = dr.hypot(dz);
        let radial = dr / length;
        let axial = dz / length;
        let along = (point.r - start.r) * radial + (point.z - start.z) * axial;
        if along <= 0.0 {
            return point.distance(start);
        }
        if along >= length {
            return point.distance(end);
        }
        ((point.r - start.r) * axial - (point.z - start.z) * radial).abs()
    }
}

#[derive(Clone, Copy)]
struct Arc {
    center: ProfilePoint,
    radius: f64,
    start_angle: f64,
    sweep: f64,
}

impl Arc {
    fn new(start: ProfilePoint, end: ProfilePoint, center: ProfilePoint, ccw: bool) -> Self {
        let start_angle = angle(start, center);
        let direction = if ccw { 1.0 } else { -1.0 };
        let sweep = direction * directed_delta(start_angle, angle(end, center), direction);
        Self {
            center,
            radius: start.distance(center).max(end.distance(center)),
            start_angle,
            sweep,
        }
    }

    fn distance_along(&self, angle: f64) -> f64 {
        directed_delta(self.start_angle, angle, self.sweep.signum())
    }

    fn contains_angle(&self, angle: f64) -> bool {
        self.distance_along(angle) <= self.sweep.abs()
    }

    fn crosses_angle(&self, angle: f64) -> bool {
        let distance = self.distance_along(angle);
        distance > ANGLE_ROUNDOFF && distance < self.sweep.abs() - ANGLE_ROUNDOFF
    }

    fn outer(&self) -> bool {
        self.sweep > 0.0
    }

    fn point_at(&self, fraction: f64) -> ProfilePoint {
        let (sin, cos) = (self.start_angle + self.sweep * fraction).sin_cos();
        ProfilePoint::new(
            self.center.r + self.radius * cos,
            self.center.z + self.radius * sin,
        )
    }
}

fn angle(point: ProfilePoint, center: ProfilePoint) -> f64 {
    (point.z - center.z).atan2(point.r - center.r)
}

fn directed_delta(start: f64, end: f64, direction: f64) -> f64 {
    ((end - start) * direction).rem_euclid(TAU)
}

/// Conservative radial envelope over a closed axial band.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoundingCylinder {
    /// Lowest z covered by the band.
    pub z_low: f64,
    /// Highest z covered by the band.
    pub z_high: f64,
    /// Maximum meridian radius anywhere in the band.
    pub r_max: f64,
    /// Surface use. A mixed range is marked non-cutting.
    pub role: SegmentRole,
}

/// Elementary contact surface and its role.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    /// Exact elementary surface of revolution.
    pub surface: BandSurface,
    /// Surface use.
    pub role: SegmentRole,
}

/// An elementary surface of revolution restricted to a meridian segment.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BandSurface {
    /// Radial face or annulus.
    Disc {
        /// Plane of the face.
        z: f64,
        /// Smallest radius of the face.
        r_inner: f64,
        /// Largest radius of the face.
        r_outer: f64,
    },
    /// Constant-radius axial side.
    Cylinder {
        /// Lower endpoint.
        z_low: f64,
        /// Upper endpoint.
        z_high: f64,
        /// Surface radius.
        r: f64,
    },
    /// Linear radial taper, increasing or decreasing toward the spindle.
    Cone {
        /// Lower endpoint.
        z_low: f64,
        /// Upper endpoint.
        z_high: f64,
        /// Radius at the lower endpoint.
        r_low: f64,
        /// Radius at the upper endpoint.
        r_high: f64,
    },
    /// Circle centered on the tool axis.
    Sphere {
        /// Center on the tool axis.
        center_z: f64,
        /// Sphere radius.
        radius: f64,
        /// Lower endpoint.
        z_low: f64,
        /// Upper endpoint.
        z_high: f64,
    },
    /// Revolved off-axis circle segment. The signed center can be negative for a barrel.
    Torus {
        /// Signed meridian center radius.
        center_r: f64,
        /// Meridian center height.
        center_z: f64,
        /// Meridian circle radius.
        radius: f64,
        /// Lower endpoint.
        z_low: f64,
        /// Upper endpoint.
        z_high: f64,
        /// True for the positive square-root branch measured from the circle center.
        outer: bool,
    },
}

/// Validated radial solid of revolution, represented by its meridian.
///
/// Each section is a filled disc extending from the axis to the largest
/// radius on the chain at that height. Radial shoulders belong to the
/// boundary. An off-axis last endpoint has an implicit top face for solid
/// queries. It remains open for assembly construction and surface bands.
#[derive(Clone, Serialize)]
pub struct Profile {
    segments: Vec<ProfileSegment>,
    #[serde(skip)]
    arcs: Vec<Option<Arc>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reflected_cap: bool,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile")
            .field("segments", &self.segments)
            .field("reflected_cap", &self.reflected_cap)
            .finish()
    }
}

impl PartialEq for Profile {
    fn eq(&self, other: &Self) -> bool {
        self.segments == other.segments && self.reflected_cap == other.reflected_cap
    }
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Data {
            segments: Vec<ProfileSegment>,
            #[serde(default)]
            reflected_cap: bool,
        }

        let data = Data::deserialize(deserializer)?;
        let mut profile = Self::new(data.segments).map_err(serde::de::Error::custom)?;
        if data.reflected_cap
            && !matches!(profile.segments[0], ProfileSegment::Line { start, end, role: SegmentRole::NonCutting }
                if start.z == end.z && end.r > 0.0)
        {
            return Err(serde::de::Error::custom(
                "A reflected cap must be the first radial non-cutting face.",
            ));
        }
        profile.reflected_cap = data.reflected_cap;
        Ok(profile)
    }
}

impl Profile {
    /// Validates the meridian and joins endpoints separated by at most 1e-9 mm.
    ///
    /// The first point is on the tool axis at any finite tip z. Arc centers can
    /// be off-axis or at negative r, but the traversed arc stays at r >= 0.
    pub fn new(mut segments: Vec<ProfileSegment>) -> Result<Self, CutterError> {
        let first = segments.first().ok_or(CutterError::EmptyProfile)?.start();
        let mut previous = ProfilePoint::new(0.0, first.z);
        let mut arcs = Vec::new();
        for (index, segment) in segments.iter_mut().enumerate() {
            validate_coordinates(*segment, index)?;
            if index == 0 && first.r > JOIN_TOLERANCE {
                return Err(CutterError::OffAxisStart { radius: first.r });
            }
            if segment.start().distance(previous) > JOIN_TOLERANCE {
                return Err(CutterError::Gap { segment: index });
            }
            *segment = segment.with_start(previous);
            let end = segment.end();
            if previous == end {
                return Err(CutterError::DegenerateSegment { segment: index });
            }
            if end.z < previous.z {
                return Err(CutterError::DecreasingZ { segment: index });
            }
            if let Some(arc) = segment.arc() {
                arcs.resize(index, None);
                arcs.push(Some(arc));
                let start_radius = previous.distance(arc.center);
                let end_radius = end.distance(arc.center);
                let radius_tolerance = JOIN_TOLERANCE
                    .min(arc.radius * 1e-7)
                    .max(ANGLE_ROUNDOFF * arc.radius);
                if !arc.radius.is_finite()
                    || !end_radius.is_finite()
                    || arc.radius == 0.0
                    || start_radius == 0.0
                    || end_radius == 0.0
                    || arc.sweep == 0.0
                    || (start_radius - end_radius).abs() > radius_tolerance
                {
                    return Err(CutterError::InvalidArcRadius { segment: index });
                }
                if end.z == previous.z
                    || arc.sweep.signum() * (arc.start_angle + arc.sweep / 2.0).cos() <= 0.0
                    || arc.crosses_angle(FRAC_PI_2)
                    || arc.crosses_angle(-FRAC_PI_2)
                {
                    return Err(CutterError::DecreasingZ { segment: index });
                }
                if arc.crosses_angle(PI) && arc.center.r < arc.radius {
                    return Err(CutterError::NegativeRadius { segment: index });
                }
            }
            previous = end;
        }
        let profile = Self {
            segments,
            arcs,
            reflected_cap: false,
        };
        if first.z == previous.z || profile.max_radius() == 0.0 {
            return Err(CutterError::DegenerateProfile);
        }
        Ok(profile)
    }

    /// Directed meridian segments in increasing axial order.
    pub fn segments(&self) -> &[ProfileSegment] {
        &self.segments
    }

    /// At each height through `z`, the solid includes every smaller-height
    /// cross section. Translating it along +Z therefore sweeps no new
    /// volume at or below that height. A neck above `z` does not matter.
    pub fn widens_upward_to(&self, z: f64) -> bool {
        if !z.is_finite() || z > self.z_range().1 {
            return false;
        }
        // Profiles are continuous and ordered by increasing Z. A radial
        // face belongs to the wider section, so stop before the closing cap.
        for &segment in self.segments() {
            let start = segment.start();
            if start.z >= z {
                break;
            }
            let end = segment.end();
            let widens = match segment {
                ProfileSegment::Line { .. } => end.r >= start.r,
                // On the outer branch radius increases up to the equator,
                // on the inner branch only after it. Endpoint radii alone
                // miss a turning point in the interior of an arc.
                ProfileSegment::Arc {
                    center, ccw: true, ..
                } => end.z.min(z) <= center.z,
                ProfileSegment::Arc {
                    center, ccw: false, ..
                } => start.z >= center.z,
            };
            if !widens {
                return false;
            }
        }
        true
    }

    /// Heap storage charged when retaining this profile for a stock query.
    /// The bound includes the derived arc for every segment.
    pub fn retained_bytes(&self) -> usize {
        self.segments.capacity() * size_of::<ProfileSegment>()
            + self.arcs.capacity() * size_of::<Option<Arc>>()
    }

    fn first(&self) -> ProfilePoint {
        self.segments[0].start()
    }

    fn last(&self) -> ProfilePoint {
        self.segments[self.segments.len() - 1].end()
    }

    /// Closed axial extent from the first and last endpoints.
    pub fn z_range(&self) -> (f64, f64) {
        (self.first().z, self.last().z)
    }

    /// Minimum and maximum endpoints of active cutting surfaces, if any.
    ///
    /// The range encloses any intervening non-cutting regions.
    pub fn cutting_z_range(&self) -> Option<(f64, f64)> {
        let mut cutting = self
            .segments
            .iter()
            .filter(|segment| segment.role() == SegmentRole::Cutting);
        let first = cutting.next()?;
        let last = cutting.next_back().unwrap_or(first);
        Some((first.start().z, last.end().z))
    }

    /// Largest radius at z from line interpolation or the directed circle branch.
    ///
    /// At a radial shoulder or end face this is the maximum of all incident
    /// segment radii. Returns `None` outside the closed axial range.
    pub fn radius_at(&self, z: f64) -> Option<f64> {
        self.segments
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, segment)| (segment.start().z..=segment.end().z).contains(&z))
            .map(|(i, segment)| {
                // These constants were built from the same joined endpoints.
                segment.radius_at_with_arc(z, || self.arcs.get(i).copied().flatten())
            })
            .reduce(f64::max)
    }

    /// Solid radial interval `[0, r_max]` at z, using [Self::radius_at].
    ///
    /// The monotone meridian and axis closure describe a solid with no radial
    /// holes. The same interval convention applies at a shoulder.
    pub fn radius_interval_at(&self, z: f64) -> Option<(f64, f64)> {
        self.radius_at(z).map(|radius| (0.0, radius))
    }

    /// Maximum of the endpoint radii and rightmost interior circle extrema.
    pub fn max_radius(&self) -> f64 {
        self.segments
            .iter()
            .map(|s| s.max_radius(s.start().z, s.end().z))
            .fold(0.0, f64::max)
    }

    /// One closed bounding band per segment in chain order.
    ///
    /// Each radius is the maximum of the endpoint radii and the circle's
    /// rightmost point if it lies on the arc.
    pub fn bounding_cylinders(&self) -> Vec<BoundingCylinder> {
        self.segments
            .iter()
            .map(|segment| {
                let z_low = segment.start().z;
                let z_high = segment.end().z;
                BoundingCylinder {
                    z_low,
                    z_high,
                    r_max: segment.max_radius(z_low, z_high),
                    role: segment.role(),
                }
            })
            .collect()
    }

    /// Bounding cylinder over the intersection of the requested and profile ranges.
    ///
    /// Takes the largest radius of the clipped segments, using their endpoints
    /// and any contained rightmost circle extreme. Marks a mixed range
    /// non-cutting. Returns `None` for invalid or disjoint ranges.
    pub fn bounding_cylinder(&self, z_low: f64, z_high: f64) -> Option<BoundingCylinder> {
        if !z_low.is_finite() || !z_high.is_finite() || z_low > z_high {
            return None;
        }
        self.segments
            .iter()
            .filter_map(|segment| {
                let low = z_low.max(segment.start().z);
                let high = z_high.min(segment.end().z);
                (low <= high).then(|| BoundingCylinder {
                    z_low: low,
                    z_high: high,
                    r_max: segment.max_radius(low, high),
                    role: segment.role(),
                })
            })
            .reduce(|left, right| BoundingCylinder {
                z_low: left.z_low.min(right.z_low),
                z_high: left.z_high.max(right.z_high),
                r_max: left.r_max.max(right.r_max),
                role: if left.role == right.role {
                    left.role
                } else {
                    SegmentRole::NonCutting
                },
            })
    }

    /// Exact contact primitives in meridian order, omitting any implicit cap.
    ///
    /// Lines produce discs, cylinders or cones. Circles produce spheres or
    /// toroidal meridian branches, depending on the signed radial center.
    pub fn bands(&self) -> Vec<Band> {
        self.segments
            .iter()
            .map(|segment| {
                let start = segment.start();
                let end = segment.end();
                let (z_low, z_high) = (start.z, end.z);
                let surface = match segment.arc() {
                    Some(arc) if arc.center.r == 0.0 => BandSurface::Sphere {
                        center_z: arc.center.z,
                        radius: arc.radius,
                        z_low,
                        z_high,
                    },
                    Some(arc) => BandSurface::Torus {
                        center_r: arc.center.r,
                        center_z: arc.center.z,
                        radius: arc.radius,
                        z_low,
                        z_high,
                        outer: arc.outer(),
                    },
                    None if z_low == z_high => BandSurface::Disc {
                        z: z_low,
                        r_inner: start.r.min(end.r),
                        r_outer: start.r.max(end.r),
                    },
                    None if start.r == end.r => BandSurface::Cylinder {
                        z_low,
                        z_high,
                        r: start.r,
                    },
                    None => BandSurface::Cone {
                        z_low,
                        z_high,
                        r_low: start.r,
                        r_high: end.r,
                    },
                };
                Band {
                    surface,
                    role: segment.role(),
                }
            })
            .collect()
    }

    /// Moves the entire meridian by `dz` along the spindle axis.
    pub fn translated(&self, dz: f64) -> Result<Self, CutterError> {
        if !dz.is_finite() {
            return Err(CutterError::InvalidDimension {
                field: "dz".into(),
                message: "Axial translation must be finite.".into(),
            });
        }
        let mut result = Self::new(
            self.segments
                .iter()
                .map(|segment| {
                    segment.map_points(|point| ProfilePoint::new(point.r, point.z + dz), false)
                })
                .collect(),
        )?;
        result.reflected_cap = self.reflected_cap;
        Ok(result)
    }

    /// Reflects the solid through the programmed tip plane `z = 0`.
    ///
    /// Radii and roles are preserved as z changes sign. An open top becomes
    /// a non-cutting radial face at the reflected bottom and is restored as
    /// an open top by a second inversion. Use this frame for inverse-tool
    /// stock sweeps.
    pub fn inverted(&self) -> Self {
        let last = self.last();
        let mut segments = Vec::with_capacity(self.segments.len() + usize::from(last.r > 0.0));
        if last.r > 0.0 {
            let end = last.reflect();
            segments.push(ProfileSegment::Line {
                start: ProfilePoint::new(0.0, end.z),
                end,
                role: SegmentRole::NonCutting,
            });
        }
        segments.extend(
            self.segments[usize::from(self.reflected_cap)..]
                .iter()
                .rev()
                .map(|segment| segment.map_points(ProfilePoint::reflect, true)),
        );
        let arcs = if self.arcs.is_empty() {
            Vec::new()
        } else {
            segments.iter().map(|segment| segment.arc()).collect()
        };
        Self {
            segments,
            arcs,
            reflected_cap: last.r > 0.0,
        }
    }

    /// Minimum signed Euclidean distance to the revolved solid boundary.
    ///
    /// In a plane through the axis, nearest points reduce to clamped
    /// perpendicular projections onto lines or radial projections onto
    /// circles with endpoint fallback. Includes any implicit top face.
    /// Interior distances are negative. The axis is interior away from
    /// end faces or points where the meridian touches it.
    pub fn signed_distance(&self, r: f64, z: f64) -> Result<f64, CutterError> {
        if !r.is_finite() || r < 0.0 {
            return Err(CutterError::InvalidDimension {
                field: "r".into(),
                message: "Query radius must be finite and non-negative.".into(),
            });
        }
        if !z.is_finite() {
            return Err(CutterError::InvalidDimension {
                field: "z".into(),
                message: "Query height must be finite.".into(),
            });
        }
        let point = ProfilePoint::new(r, z);
        let mut distance = f64::INFINITY;
        let mut segments = self.segments.iter().peekable();
        while let Some(segment) = segments.next() {
            let start = segment.start();
            let mut end = segment.end();
            if start.z != end.z {
                distance = distance.min(segment.distance(point));
                continue;
            }
            // A chain can double back along a shoulder. Where both incident
            // axial bands contain material, the horizontal overlap is interior.
            let mut outer = start.r.max(end.r);
            while let Some(next) = segments.next_if(|next| next.end().z == start.z) {
                end = next.end();
                outer = outer.max(end.r);
            }
            let inner = if start.z == self.first().z || start.z == self.last().z {
                0.0
            } else {
                start.r.min(end.r)
            };
            distance = distance.min((r - r.clamp(inner, outer)).hypot(z - start.z));
        }
        let last = self.last();
        if last.r > 0.0 {
            distance = distance.min((r - last.r).max(0.0).hypot(z - last.z));
        }
        if self.contains(r, z) {
            distance = -distance;
        }
        Ok(distance)
    }

    /// Tests membership in the closed radial interval at z, including the boundary.
    ///
    /// Returns false for non-finite coordinates and negative radial inputs.
    pub fn contains(&self, r: f64, z: f64) -> bool {
        r.is_finite() && r >= 0.0 && self.radius_at(z).is_some_and(|radius| r <= radius)
    }

    /// Revolved volume in cubic millimetres, evaluated with `π ∫ r(z)² dz`.
    ///
    /// Lines contribute the exact frustum formula. Circular bands use the
    /// antiderivative of the squared directed circle branch. Radial faces
    /// have zero axial measure.
    pub fn volume(&self) -> f64 {
        PI * self
            .segments
            .iter()
            .map(|segment| {
                let start = segment.start();
                let end = segment.end();
                let dz = end.z - start.z;
                if let Some(arc) = segment.arc() {
                    return arc_volume_integral(&arc);
                }
                dz * (start.r * start.r + start.r * end.r + end.r * end.r) / 3.0
            })
            .sum::<f64>()
    }

    /// Tessellates the meridian to the requested maximum chordal deviation.
    ///
    /// Lines retain their endpoints. Each circle is divided into equal angles
    /// with sagitta `2 R sin²(Δθ / 4)` at most the tolerance. The implicit
    /// top face stays implicit.
    pub fn to_polyline(&self, tolerance: f64) -> Result<Vec<ProfilePoint>, CutterError> {
        self.tessellate(tolerance).map(|(points, _)| points)
    }

    /// Tessellates with the budget's tessellation share and reports the largest sagitta.
    pub fn to_polyline_with_budget(
        &self,
        budget: &ToleranceBudget,
    ) -> Result<(Vec<ProfilePoint>, ToleranceUse), CutterError> {
        let tolerance = budget.share(ToleranceStage::Tessellation);
        let (points, deviation) = self.tessellate(tolerance)?;
        let mut usage = ToleranceUse::default();
        usage
            .record(ToleranceStage::Tessellation, deviation)
            .map_err(|_| CutterError::InvalidTolerance { tolerance })?;
        Ok((points, usage))
    }

    fn tessellate(&self, tolerance: f64) -> Result<(Vec<ProfilePoint>, f64), CutterError> {
        if !tolerance.is_finite() || tolerance < 0.0 {
            return Err(CutterError::InvalidTolerance { tolerance });
        }
        let mut points = vec![self.first()];
        let mut deviation: f64 = 0.0;
        for segment in &self.segments {
            if let Some(arc) = segment.arc() {
                let endpoint_error = arc.radius
                    - segment
                        .start()
                        .distance(arc.center)
                        .min(segment.end().distance(arc.center));
                let arc_tolerance = (tolerance - endpoint_error).max(0.0);
                let max_angle = 4.0 * (0.5 * (arc_tolerance / arc.radius)).sqrt().min(1.0).asin();
                let count = (arc.sweep.abs() / max_angle).ceil().max(1.0);
                // Bound work and memory for impractically small tolerances.
                const MAX_POLYLINE_POINTS: usize = 1_000_000;
                if count > MAX_POLYLINE_POINTS.saturating_sub(points.len()) as f64 {
                    return Err(CutterError::InvalidTolerance { tolerance });
                }
                let steps = count as usize;
                points
                    .try_reserve(steps)
                    .map_err(|_| CutterError::InvalidTolerance { tolerance })?;
                for step in 1..steps {
                    points.push(arc.point_at(step as f64 / count));
                }
                let sagitta = 2.0 * (arc.radius * (arc.sweep / (4.0 * count)).sin().powi(2));
                deviation = deviation.max(sagitta + endpoint_error);
            }
            points.push(segment.end());
        }
        Ok((points, deviation))
    }
}

fn validate_coordinates(segment: ProfileSegment, index: usize) -> Result<(), CutterError> {
    let start = segment.start();
    let end = segment.end();
    let mut coordinates = [
        ("start.r", start.r),
        ("start.z", start.z),
        ("end.r", end.r),
        ("end.z", end.z),
        ("center.r", 0.0),
        ("center.z", 0.0),
    ];
    if let ProfileSegment::Arc { center, .. } = segment {
        coordinates[4].1 = center.r;
        coordinates[5].1 = center.z;
    }
    for (field, value) in coordinates {
        if !value.is_finite() {
            return Err(CutterError::NonFiniteCoordinate {
                segment: index,
                field: field.into(),
            });
        }
    }
    if start.r < 0.0 || end.r < 0.0 {
        return Err(CutterError::NegativeRadius { segment: index });
    }
    Ok(())
}

fn arc_volume_integral(arc: &Arc) -> f64 {
    // Integrate around the arc midpoint to avoid subtracting nearly equal
    // antiderivatives. Use the midpoint radius as the baseline, which can
    // be much smaller than an off-axis circle's radius.
    let half = arc.sweep.abs() / 2.0;
    let (sin_mid, cos_mid) = (arc.start_angle + arc.sweep / 2.0).sin_cos();
    let sin_half = half.sin();
    let mid_radius = arc.radius.mul_add(cos_mid, arc.center.r);
    let height_scale = 2.0 * arc.radius * sin_half;

    // With x the angle from the midpoint, expand r² dz in powers of
    // cos(x) - 1 and sin(x). Odd terms cancel on [-half, half].
    let (cos_drop_squared, sin_squared) = arc_moments(half, sin_half);
    let cos_drop = -sin_half * sin_half / 6.0 - cos_drop_squared / 2.0;
    let radial_x = arc.radius * cos_mid;
    let radial_y = arc.radius * sin_mid;
    let cross = 2.0 * mid_radius * radial_y * sin_mid * sin_squared;
    height_scale
        * (cos_mid.abs()
            * (mid_radius * mid_radius
                + 2.0 * mid_radius * radial_x * cos_drop
                + radial_x * radial_x * cos_drop_squared
                + radial_y * radial_y * (sin_half * sin_half - 2.0 * sin_squared))
            + cos_mid.signum() * cross)
}

fn arc_moments(half: f64, s: f64) -> (f64, f64) {
    // Normalized integrals of (cos(x)-1)^2 cos(x) and sin(x)^2 over the arc.
    if s >= 0.25 {
        let product = s * half.cos();
        return (
            2.0 - s * s / 3.0 - (half + product) / s,
            (half - product) / (2.0 * s),
        );
    }
    // For shallow arcs the elementary differences lose significant digits.
    // Integrate the convergent binomial series in y = sin(x) instead.
    let squared = s * s;
    let mut cos_drop_squared = 0.0;
    let mut sin_squared = squared / 3.0;
    let mut coefficient = 1.0;
    let mut power = squared;
    for n in 1..=14 {
        let odd = f64::from(2 * n - 1);
        coefficient *= odd / f64::from(2 * n);
        power *= squared;
        sin_squared += coefficient * power / (odd + 4.0);
        cos_drop_squared += coefficient * power / (f64::from(n + 1) * (odd + 4.0));
    }
    (cos_drop_squared, sin_squared)
}

#[cfg(test)]
mod tests {
    use crate::{Cutter, CutterShape};

    #[test]
    fn the_axial_envelope_checks_shoulders_and_the_interior_of_arcs() {
        use super::{Profile, ProfilePoint as P, ProfileSegment as S, SegmentRole::Cutting};
        let line = |start, end| S::Line {
            start,
            end,
            role: Cutting,
        };
        let start = P::new(0.8, 0.);
        let arc = |r, ccw| {
            Profile::new(vec![
                line(P::new(0., 0.), start),
                S::Arc {
                    start,
                    end: P::new(0.8, 1.2),
                    center: P::new(r, 0.6),
                    ccw,
                    role: Cutting,
                },
            ])
            .unwrap()
        };
        let outer = arc(0., true);
        assert!(outer.widens_upward_to(0.6));
        assert!(!outer.widens_upward_to(0.60001));
        assert!(!outer.widens_upward_to(1.2));
        assert!(!arc(1.6, false).widens_upward_to(0.01));

        // The radial step at the neck narrows the tool above the shoulder.
        // A top closure at the queried height does not narrow it below.
        let steps = [
            (0., 0.),
            (1., 0.),
            (1., 2.),
            (0.7, 2.),
            (0.7, 2.00001),
            (1., 2.00001),
            (1., 5.),
            (0., 5.),
        ];
        let profile = |end: usize| {
            Profile::new(
                steps[..end]
                    .windows(2)
                    .map(|w| line(P::new(w[0].0, w[0].1), P::new(w[1].0, w[1].1)))
                    .collect(),
            )
            .unwrap()
        };
        let neck = profile(steps.len());
        assert!(neck.widens_upward_to(2.));
        assert!(!neck.widens_upward_to(2.000001));
        assert!(!neck.widens_upward_to(5.));
        let capped = profile(4);
        assert!(capped.widens_upward_to(2.));
        assert!(!capped.widens_upward_to(2.1));
        assert!(!capped.widens_upward_to(f64::NAN));
    }

    #[test]
    fn cached_arc_radii_match_segment_queries_at_and_between_ends() {
        for shape in [
            CutterShape::Ball { diameter: 2.0 },
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.25,
            },
        ] {
            let cutter = Cutter::new(shape, 2.0).unwrap();
            for profile in [cutter.profile().clone(), cutter.profile().inverted()] {
                let uncached = |z| {
                    profile
                        .segments()
                        .iter()
                        .filter(|segment| (segment.start().z..=segment.end().z).contains(&z))
                        .map(|segment| segment.radius_at(z))
                        .reduce(f64::max)
                        .map(f64::to_bits)
                };
                for segment in profile.segments() {
                    let lo = segment.start().z;
                    let hi = segment.end().z;
                    for z in [lo.next_down(), lo, lo.midpoint(hi), hi, hi.next_up()] {
                        assert_eq!(profile.radius_at(z).map(f64::to_bits), uncached(z));
                    }
                }
            }
        }
    }
}
