use chipwise_cutter::{
    Assembly, BoundingCylinder, ComponentKind, Profile, ProfilePoint, ProfileSegment, SegmentRole,
};
use chipwise_geom::{Aabb3, Part, Point3, Rigid, Tool, Vec3, VecIn, glam::DVec2};
use std::f64::consts::TAU;

mod packet;

use super::support::{ContactError, ToolPose, invalid};

// Keep the products used by triangle projections well inside the f64 range.
pub(super) const MAX_COORDINATE: f64 = 1e100;

pub(super) struct PlacedTool {
    pose: ToolPose,
    frame: Rigid<Part, Tool>,
}

impl PlacedTool {
    pub fn new(pose: ToolPose) -> Self {
        let frame = ToolPose {
            tip: Point3::ZERO,
            ..pose
        }
        .to_tool_frame()
        // A unit axis with the tip at the origin always has a finite frame.
        .expect("finite tool frame at the origin");
        Self { pose, frame }
    }

    pub fn local(&self, point: Point3) -> Point3 {
        self.local_vector(point - self.pose.tip)
    }

    pub fn local_vector(&self, vector: Vec3) -> Vec3 {
        self.frame.apply_vec(VecIn::new(vector)).into_inner()
    }

    pub fn part(&self, point: Point3) -> Point3 {
        self.frame
            .inverse()
            .apply_vec(VecIn::new(point))
            .into_inner()
            + self.pose.tip
    }

    pub fn bounds(&self, solid: &Solid) -> Aabb3 {
        solid.bounds_at(self.pose.tip, self.axis())
    }

    pub(super) fn tip(&self) -> Point3 {
        self.pose.tip
    }

    pub(super) fn axis(&self) -> Vec3 {
        self.pose.axis.get().normalize()
    }

    pub(super) fn cartesian_axis(&self) -> Option<usize> {
        let direction = self.axis().abs();
        let axis = direction.max_position();
        (direction == Vec3::AXES[axis]).then_some(axis)
    }
}

pub(super) fn radial_scale(axis: Vec3) -> Vec3 {
    // Project each world coordinate axis into the radial plane. Cross
    // products avoid cancellation near a world-aligned tool axis.
    Vec3::new(
        chipwise_trig::hypot(axis.y, axis.z),
        chipwise_trig::hypot(axis.x, axis.z),
        chipwise_trig::hypot(axis.x, axis.y),
    )
}

#[derive(Clone, Copy)]
pub(super) struct Exclusion {
    pub center: Point3,
    pub radius: f64,
}

impl Exclusion {
    pub fn retains(self, point: Point3) -> bool {
        (point - self.center).length() >= self.radius
    }
}

pub(super) type Feature = (ComponentKind, SegmentRole);

#[derive(Clone, Copy)]
struct Tagged {
    segment: ProfileSegment,
    kind: ComponentKind,
}

impl Tagged {
    fn feature(self) -> Feature {
        (self.kind, self.segment.role())
    }
}

pub(super) struct Solid {
    profile: Option<Profile>,
    edges: Vec<Edge>,
    pub cylinders: Vec<BoundingCylinder>,
    meridian_scale: f64,
    arc_mismatch: f64,
    pub z_low: f64,
    pub z_high: f64,
    pub r_max: f64,
    pub probe: Point3,
    pub fast: Option<Fast>,
}

#[derive(Clone, Copy)]
pub(super) enum Fast {
    Cylinder,
    Disc { inner: f64 },
}

#[derive(Clone, Copy)]
struct Edge {
    feature: Feature,
    start: DVec2,
    end: DVec2,
    shape: EdgeShape,
}

#[derive(Clone, Copy)]
enum EdgeShape {
    Line { unit: DVec2, length: f64 },
    Arc(Arc),
}

#[derive(Clone, Copy)]
struct Arc {
    center: DVec2,
    radius: f64,
    start_angle: f64,
    sweep: f64,
    /// Unit directions from the centre to the arc's ends.
    start_dir: DVec2,
    end_dir: DVec2,
}

impl Edge {
    fn radial(z: f64, inner: f64, outer: f64, feature: Feature) -> Self {
        Self::line(DVec2::new(inner, z), DVec2::new(outer, z), feature)
    }

    fn axial(segment: ProfileSegment, feature: Feature) -> Self {
        let start = meridian(segment.start());
        let end = meridian(segment.end());
        match segment {
            ProfileSegment::Arc { center, ccw, .. } => Self {
                feature,
                start,
                end,
                shape: EdgeShape::Arc({
                    let center = meridian(center);
                    let offset = start - center;
                    let start_angle = chipwise_trig::atan2(offset.y, offset.x);
                    let direction = if ccw { 1.0 } else { -1.0 };
                    let unit = |v: DVec2| {
                        let length = norm2(v);
                        if length == 0.0 {
                            DVec2::ZERO
                        } else {
                            v / length
                        }
                    };
                    Arc {
                        center,
                        radius: norm2(offset).max(norm2(end - center)),
                        start_angle,
                        sweep: direction * delta(start_angle, end - center, direction),
                        start_dir: unit(offset),
                        end_dir: unit(end - center),
                    }
                }),
            },
            ProfileSegment::Line { .. } => Self::line(start, end, feature),
        }
    }

    fn line(start: DVec2, end: DVec2, feature: Feature) -> Self {
        let edge = end - start;
        let length = norm2(edge);
        let unit = if length == 0.0 {
            DVec2::ZERO
        } else {
            edge / length
        };
        Self {
            feature,
            start,
            end,
            shape: EdgeShape::Line { unit, length },
        }
    }

    fn arc(self) -> Option<Arc> {
        match self.shape {
            EdgeShape::Arc(arc) => Some(arc),
            EdgeShape::Line { .. } => None,
        }
    }

    fn arc_extreme(self, direction: DVec2) -> Option<DVec2> {
        self.arc()?.extreme(direction)
    }

    fn closest(self, point: DVec2) -> DVec2 {
        match self.shape {
            EdgeShape::Arc(arc) => {
                let direction = point - arc.center;
                self.closest_arc(point, arc, direction, norm2(direction))
            }
            EdgeShape::Line { length: 0.0, .. } => self.start,
            EdgeShape::Line { unit, length } => {
                self.start + unit * (point - self.start).dot(unit).clamp(0.0, length)
            }
        }
    }

    fn closest_arc(self, point: DVec2, arc: Arc, direction: DVec2, length: f64) -> DVec2 {
        arc.extreme_at_length(direction, length).unwrap_or_else(|| {
            if norm2(self.start - point) <= norm2(self.end - point) {
                self.start
            } else {
                self.end
            }
        })
    }
}

impl Arc {
    fn extreme(self, direction: DVec2) -> Option<DVec2> {
        self.extreme_at_length(direction, norm2(direction))
    }

    fn extreme_at_length(self, direction: DVec2, length: f64) -> Option<DVec2> {
        if length == 0.0 {
            return None;
        }
        let direction = direction / length;
        self.spans(direction)
            .then_some(self.center + direction * self.radius)
    }

    /// Whether the unit `direction` lies on the arc. Directions clearly
    /// inside or outside are told by their side of each end, without an
    /// angle; one within [SIDE_MARGIN] of an end, or an arc whose ends are
    /// degenerate, takes the angle comparison, so the answer is always
    /// that of [Self::spans_by_angle].
    fn spans(self, direction: DVec2) -> bool {
        const SIDE_MARGIN: f64 = 1e-9;
        let turn = self.sweep.signum();
        let size = self.sweep.abs();
        if self.start_dir == DVec2::ZERO || self.end_dir == DVec2::ZERO || size == 0.0 {
            return self.spans_by_angle(direction);
        }
        // Sides relative to the ends, measured in the arc's turning sense.
        let after_start = turn * self.start_dir.perp_dot(direction);
        let before_end = turn * direction.perp_dot(self.end_dir);
        let clear = |side: f64| side.abs() > SIDE_MARGIN;
        if !clear(after_start) || !clear(before_end) {
            return self.spans_by_angle(direction);
        }
        let (after_start, before_end) = (after_start > 0.0, before_end > 0.0);
        let half_turn = std::f64::consts::PI;
        if (size - half_turn).abs() <= SIDE_MARGIN {
            return self.spans_by_angle(direction);
        }
        if size < half_turn {
            // Within a short arc: past its start and short of its end.
            after_start && before_end
        } else {
            // A long arc misses only the short gap past its end and
            // before its start.
            after_start || before_end
        }
    }

    fn spans_by_angle(self, direction: DVec2) -> bool {
        let from_start = delta(self.start_angle, direction, self.sweep.signum());
        from_start <= self.sweep.abs()
    }
}

fn meridian(point: ProfilePoint) -> DVec2 {
    DVec2::new(point.r, point.z)
}

fn norm2(point: DVec2) -> f64 {
    let squared = point.length_squared();
    if squared.is_normal() {
        squared.sqrt()
    } else {
        chipwise_trig::hypot(point.x, point.y)
    }
}

// For a zero leg, hypot is exactly the magnitude of the other leg,
// including positive zero when both are zero.
#[inline]
pub(super) fn axis_hypot(x: f64, y: f64) -> f64 {
    if x == 0.0 && !y.is_nan() {
        y.abs()
    } else if y == 0.0 && !x.is_nan() {
        x.abs()
    } else {
        chipwise_trig::hypot(x, y)
    }
}

fn delta(start_angle: f64, to: DVec2, direction: f64) -> f64 {
    ((chipwise_trig::atan2(to.y, to.x) - start_angle) * direction).rem_euclid(TAU)
}

impl Solid {
    pub(super) fn bounds_at(&self, tip: Point3, axis: Vec3) -> Aabb3 {
        let radial = radial_scale(axis);
        let mut min = Vec3::splat(f64::INFINITY);
        let mut max = Vec3::splat(f64::NEG_INFINITY);
        for band in &self.cylinders {
            let a = tip + axis * band.z_low;
            let b = tip + axis * band.z_high;
            let radial = radial * band.r_max;
            min = min.min(a.min(b) - radial);
            max = max.max(a.max(b) + radial);
        }
        let pad = Vec3::splat(self.roundoff(min.abs().max(max.abs()).max_element()));
        Aabb3 {
            min: min - pad,
            max: max + pad,
        }
    }

    #[cfg(test)]
    pub(super) fn new(
        segments: &[ProfileSegment],
        kind: ComponentKind,
    ) -> Result<Self, ContactError> {
        let tagged: Vec<_> = segments
            .iter()
            .map(|&segment| Tagged { segment, kind })
            .collect();
        Self::from_chain(&tagged)
    }

    fn from_chain(chain: &[Tagged]) -> Result<Self, ContactError> {
        let first_tag = chain[0];
        let last_tag = chain[chain.len() - 1];
        let first = first_tag.segment.start();
        let last = last_tag.segment.end();
        let z_low = first.z;
        let z_high = last.z;
        if z_low.abs().max(z_high.abs()) > MAX_COORDINATE {
            return Err(invalid(
                Point3::ZERO,
                "Clearance profile exceeds the supported axial range",
            ));
        }
        if z_low == z_high {
            let edges: Vec<_> = chain
                .iter()
                .map(|tag| {
                    let a = tag.segment.start().r;
                    let b = tag.segment.end().r;
                    Edge::radial(z_low, a.min(b), a.max(b), tag.feature())
                })
                .collect();
            let inner = edges
                .iter()
                .map(|edge| edge.start.x)
                .fold(f64::INFINITY, f64::min);
            let outer = edges.iter().map(|edge| edge.end.x).fold(0.0, f64::max);
            if outer > MAX_COORDINATE {
                return Err(invalid(
                    Point3::ZERO,
                    "Clearance disc exceeds the supported radial range",
                ));
            }
            return Ok(Self {
                profile: None,
                edges,
                cylinders: vec![BoundingCylinder {
                    z_low,
                    z_high,
                    r_max: outer,
                    role: first_tag.segment.role(),
                }],
                meridian_scale: z_low.abs().max(outer),
                arc_mismatch: 0.0,
                z_low,
                z_high,
                r_max: outer,
                probe: Point3::new(inner.midpoint(outer), 0.0, z_low),
                fast: Some(Fast::Disc { inner }),
            });
        }

        // A run starts at an exposed shoulder or a cut through the solid.
        // Close it on the axis; Profile supplies the corresponding upper cap.
        let mut closed = Vec::with_capacity(chain.len() + 1);
        let mut features = Vec::with_capacity(chain.len() + 1);
        if first.r > 0.0 {
            closed.push(ProfileSegment::Line {
                start: ProfilePoint::new(0.0, z_low),
                end: first,
                role: first_tag.segment.role(),
            });
            features.push(first_tag.feature());
        }
        closed.extend(chain.iter().map(|tag| tag.segment));
        features.extend(chain.iter().map(|tag| tag.feature()));
        let profile = Profile::new(closed).map_err(|error| {
            invalid(
                Point3::ZERO,
                format!("Cannot close the clearance profile: {error}"),
            )
        })?;
        let mut edges = Vec::new();
        let segments = profile.segments();
        let mut i = 0;
        while i < segments.len() {
            let segment = segments[i];
            let start = segment.start();
            let mut end = segment.end();
            if start.z != end.z {
                edges.push(Edge::axial(segment, features[i]));
                i += 1;
                continue;
            }

            // Keep only the exposed radial interval at a shoulder. Several
            // original surfaces can meet there, so keep their attribution.
            let first = i;
            i += 1;
            while i < segments.len() && segments[i].end().z == start.z {
                end = segments[i].end();
                i += 1;
            }
            let inner = if start.z == z_low || start.z == z_high {
                0.0
            } else {
                start.r.min(end.r)
            };
            for j in first..i {
                let a = segments[j].start().r;
                let b = segments[j].end().r;
                let low = a.min(b).max(inner);
                let high = a.max(b);
                if high > low {
                    edges.push(Edge::radial(start.z, low, high, features[j]));
                }
            }
        }
        if last.r > 0.0 {
            edges.push(Edge::radial(z_high, 0.0, last.r, last_tag.feature()));
        }
        let r_max = profile.max_radius();
        if !r_max.is_finite() || r_max > MAX_COORDINATE {
            return Err(invalid(
                Point3::ZERO,
                "Clearance profile exceeds the supported radial range",
            ));
        }
        let (meridian_scale, arc_mismatch) = edges
            .iter()
            .filter_map(|edge| {
                edge.arc().map(|arc| {
                    let scale = arc.radius.max(arc.center.abs().max_element());
                    let mismatch =
                        (norm2(edge.start - arc.center) - norm2(edge.end - arc.center)).abs();
                    (scale, mismatch)
                })
            })
            .fold(
                (r_max.max(z_low.abs()).max(z_high.abs()), 0.0_f64),
                |(scale, mismatch), (a, b)| (scale.max(a), mismatch.max(b)),
            );
        if meridian_scale > MAX_COORDINATE {
            return Err(invalid(
                Point3::ZERO,
                "Clearance profile exceeds the supported arc range",
            ));
        }
        let cylinder = segments
            .iter()
            .filter(|segment| segment.start().z != segment.end().z)
            .all(|segment| {
                matches!(segment, ProfileSegment::Line { start, end, .. }
                if start.r == r_max && end.r == r_max)
            });
        let fast = cylinder.then_some(Fast::Cylinder);
        Ok(Self {
            cylinders: profile.bounding_cylinders(),
            profile: Some(profile),
            edges,
            meridian_scale,
            arc_mismatch,
            z_low,
            z_high,
            r_max,
            probe: Point3::Z * z_low.midpoint(z_high),
            fast,
        })
    }

    /// The widest the solid is between two local heights, when it keeps
    /// its profile.
    pub fn max_radius_between(&self, low: f64, high: f64) -> Option<f64> {
        Some(self.profile.as_ref()?.bounding_cylinder(low, high)?.r_max)
    }

    pub fn feature_at(&self, point: Point3) -> Feature {
        let query = DVec2::new(chipwise_trig::hypot(point.x, point.y), point.z);
        let mut result = self.edges[0].feature;
        let mut nearest = f64::INFINITY;
        for edge in &self.edges {
            let distance = norm2(edge.closest(query) - query);
            if distance < nearest {
                result = edge.feature;
                nearest = distance;
            }
        }
        result
    }

    #[cfg(test)]
    pub(super) fn profile_label(&self, point: Option<Point3>) -> String {
        let edge = point
            .and_then(|point| {
                let query = DVec2::new(chipwise_trig::hypot(point.x, point.y), point.z);
                self.edges.iter().min_by(|a, b| {
                    norm2(a.closest(query) - query).total_cmp(&norm2(b.closest(query) - query))
                })
            })
            .unwrap_or(&self.edges[0]);
        let surface = match edge.arc() {
            Some(arc) if arc.center.x == 0.0 => "sphere",
            Some(_) => "off-axis arc",
            None if edge.start.y == edge.end.y => "cap/shoulder",
            None if edge.start.x == edge.end.x => "cylinder",
            None => "generic line",
        };
        format!("{:?} {surface}", edge.feature)
    }

    pub fn roundoff(&self, point_scale: f64) -> f64 {
        // The profile validator allows roundoff between the two computed radii
        // of an arc. Include that and the scale of off-axis arc centers.
        128.0 * f64::EPSILON * (1.0 + point_scale + self.meridian_scale) + 2.0 * self.arc_mismatch
    }

    pub(super) fn nose_center(&self) -> Option<Point3> {
        let arc = self.edges.first()?.arc()?;
        (arc.center.x == 0.0).then_some(Point3::Z * arc.center.y)
    }

    /// A first band that runs from the axis to the equator is contained
    /// in the ball. At the equator it covers the full adjacent shoulder
    /// whenever that shoulder can be omitted by the cylinder scan.
    pub(super) fn ball_nose(&self) -> Option<(Point3, f64)> {
        let edge = self.edges.first()?;
        let arc = edge.arc()?;
        let first = self.cylinders.first()?;
        (arc.center.x == 0.0
            && edge.start.x == 0.0
            && edge.end.y == arc.center.y
            && first.z_low == edge.start.y
            && first.z_high == edge.end.y)
            .then_some((Point3::Z * arc.center.y, arc.radius))
    }

    /// Conservative radius of the tool material in an axial slab.
    pub(super) fn slab_radius(&self, lo: f64, hi: f64) -> f64 {
        self.edges.iter().fold(0.0_f64, |radius, edge| {
            if edge.arc().is_some() {
                return self.r_max;
            }
            let [a, b] = if edge.start.y <= edge.end.y {
                [edge.start, edge.end]
            } else {
                [edge.end, edge.start]
            };
            if b.y < lo || a.y > hi {
                radius
            } else if a.y == b.y {
                radius.max(a.x).max(b.x)
            } else {
                let at = |z: f64| a.x + (b.x - a.x) * ((z - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
                radius.max(at(lo)).max(at(hi))
            }
        })
    }

    pub fn support(&self, direction: Vec3) -> (f64, Point3) {
        let radial = norm2(direction.truncate());
        let meridian_direction = DVec2::new(radial, direction.z);
        let mut score = f64::NEG_INFINITY;
        let mut point = DVec2::ZERO;
        for edge in &self.edges {
            for p in [
                Some(edge.start),
                Some(edge.end),
                edge.arc_extreme(meridian_direction),
            ]
            .into_iter()
            .flatten()
            {
                let projection = meridian_direction.dot(p);
                if projection > score {
                    score = projection;
                    point = p;
                }
            }
        }
        (score, lift(direction, radial, point.x, point.y))
    }

    pub(super) fn radius_from_tip(&self) -> f64 {
        self.cylinders
            .iter()
            .map(|band| chipwise_trig::hypot(band.r_max, band.z_low.abs().max(band.z_high.abs())))
            .fold(0.0, f64::max)
    }

    // For an axisymmetric solid, support in a world direction depends only
    // on its angle to the tool axis. Over a tilt interval the maximum is
    // attained at an endpoint angle or at a meridian point aligned with an
    // interior angle. The latter contributes its radius from the tip.
    pub(super) fn support_over_angles(&self, lo: f64, hi: f64) -> f64 {
        let support = |angle: f64| {
            let (sin, cos) = chipwise_trig::sin_cos(angle);
            self.support(Vec3::new(sin, 0.0, cos)).0
        };
        self.edges
            .iter()
            .fold(support(lo).max(support(hi)), |max, edge| {
                [
                    Some(edge.start),
                    Some(edge.end),
                    edge.arc().and_then(|arc| arc.extreme(arc.center)),
                ]
                .into_iter()
                .flatten()
                .filter(|point| (lo..=hi).contains(&chipwise_trig::atan2(point.x.abs(), point.y)))
                .map(norm2)
                .fold(max, f64::max)
            })
    }

    pub fn distance(&self, point: Point3, fast: bool) -> (f64, Point3) {
        let r = norm2(point.truncate());
        let z = point.z;
        if fast {
            match self.fast {
                Some(Fast::Disc { inner }) => {
                    let radial = r.clamp(inner, self.r_max);
                    return (
                        axis_hypot(r - radial, z - self.z_low),
                        lift(point, r, radial, self.z_low),
                    );
                }
                Some(Fast::Cylinder) => {
                    let (distance, witness) = self.cylinder_distance(r, z);
                    return (distance, lift(point, r, witness.x, witness.y));
                }
                None => {}
            }
        }
        let query = DVec2::new(r, z);
        let mut witness = DVec2::ZERO;
        let mut nearest = f64::INFINITY;
        for edge in &self.edges {
            let candidate = edge.closest(query);
            let distance = norm2(candidate - query);
            if distance < nearest {
                nearest = distance;
                witness = candidate;
            }
        }
        self.finish_distance(point, r, nearest, witness)
    }

    pub(super) fn distance_samples<const N: usize>(
        &self,
        points: [Point3; N],
        fast: bool,
        arch: pulp::Arch,
    ) -> [(f64, Point3); N] {
        if matches!(arch, pulp::Arch::Scalar) || (fast && self.fast.is_some()) {
            points.map(|point| self.distance(point, fast))
        } else {
            arch.dispatch(packet::Project {
                solid: self,
                points,
            })
        }
    }

    fn finish_distance(
        &self,
        point: Point3,
        r: f64,
        mut nearest: f64,
        witness: DVec2,
    ) -> (f64, Point3) {
        if self
            .profile
            .as_ref()
            .is_some_and(|profile| profile.contains(r, point.z))
        {
            nearest = -nearest;
        }
        (nearest, lift(point, r, witness.x, witness.y))
    }

    fn cylinder_distance(&self, r: f64, z: f64) -> (f64, DVec2) {
        let radius = self.r_max;
        let radial = r - radius;
        let below = self.z_low - z;
        let above = z - self.z_high;
        let axial = below.max(above);
        if radial > 0.0 || axial > 0.0 {
            let witness = DVec2::new(r.min(radius), z.clamp(self.z_low, self.z_high));
            (norm2(DVec2::new(radial.max(0.0), axial.max(0.0))), witness)
        } else if radial >= axial {
            (radial, DVec2::new(radius, z))
        } else {
            (
                axial,
                DVec2::new(
                    r,
                    if below >= above {
                        self.z_low
                    } else {
                        self.z_high
                    },
                ),
            )
        }
    }

    pub fn probes(&self, exclusion: Option<Exclusion>) -> Vec<Point3> {
        let Some(exclusion) = exclusion else {
            return vec![self.probe];
        };
        let center = exclusion.center;
        let radial = chipwise_trig::hypot(center.x, center.y);
        // At every height the retained part of a filled disc is connected.
        // Its farthest meridian is opposite the exclusion center. Every
        // retained axial interval contains a maximum of distance on that
        // meridian, including endpoints and arc extrema.
        let origin = DVec2::new(-radial, center.z);
        let direction = if radial > 0.0 {
            Vec3::new(-center.x / radial, -center.y / radial, 0.0)
        } else {
            Vec3::X
        };
        let mut probes = Vec::new();
        if exclusion.retains(self.probe) {
            probes.push(self.probe);
        }
        for edge in &self.edges {
            let extremum = edge
                .arc()
                .and_then(|arc| edge.arc_extreme(arc.center - origin));
            for meridian in [Some(edge.start), Some(edge.end), extremum]
                .into_iter()
                .flatten()
            {
                let point = direction * meridian.x + Vec3::Z * meridian.y;
                if exclusion.retains(point) && !probes.contains(&point) {
                    probes.push(point);
                }
            }
        }
        probes
    }
}

fn lift(point: Point3, old_radial: f64, radial: f64, z: f64) -> Point3 {
    if old_radial == 0.0 {
        Point3::new(radial, 0.0, z)
    } else {
        Point3::new(
            point.x / old_radial * radial,
            point.y / old_radial * radial,
            z,
        )
    }
}

#[derive(Default)]
pub(super) struct Prepared {
    pub cutting: Vec<Solid>,
    pub non_cutting: Vec<Solid>,
    pub full: Vec<Solid>,
}

pub(super) fn prepare_cutting(profile: &Profile) -> Result<Prepared, ContactError> {
    let chain: Vec<_> = profile
        .segments()
        .iter()
        .map(|&segment| Tagged {
            segment,
            kind: ComponentKind::Cutter,
        })
        .collect();
    let mut result = Prepared::default();
    push_roles(&mut result, &chain, true)?;
    Ok(result)
}

pub(super) fn prepare_assembly(assembly: &Assembly) -> Result<Prepared, ContactError> {
    let chain: Vec<_> = assembly
        .components()
        .iter()
        .flat_map(|component| {
            component.segments.iter().map(|&segment| Tagged {
                segment,
                kind: component.kind,
            })
        })
        .collect();
    let mut result = Prepared::default();
    push_roles(&mut result, &chain, false)?;
    push_run(&mut result.full, &chain)?;
    Ok(result)
}

fn push_roles(
    result: &mut Prepared,
    mut rest: &[Tagged],
    cutting_only: bool,
) -> Result<(), ContactError> {
    while let Some(first) = rest.first() {
        let role = first.segment.role();
        let end = rest
            .iter()
            .take_while(|tag| tag.segment.role() == role)
            .count();
        if role == SegmentRole::Cutting {
            push_run(&mut result.cutting, &rest[..end])?;
        } else if !cutting_only {
            push_run(&mut result.non_cutting, &rest[..end])?;
        }
        rest = &rest[end..];
    }
    Ok(())
}

fn push_run(solids: &mut Vec<Solid>, chain: &[Tagged]) -> Result<(), ContactError> {
    let mut start = 0;
    for (i, tag) in chain.iter().enumerate() {
        let segment = tag.segment;
        let a = segment.start();
        let b = segment.end();
        // A gap along the axis has no material. It must not connect two
        // independently buried solids or add a fictitious collision surface.
        if matches!(segment, ProfileSegment::Line { .. }) && a.r == 0.0 && b.r == 0.0 {
            if start < i {
                solids.push(Solid::from_chain(&chain[start..i])?);
            }
            start = i + 1;
        } else if b.r == 0.0
            && i + 1 < chain.len()
            && (a.z < b.z || chain[i + 1].segment.end().z > b.z)
        {
            solids.push(Solid::from_chain(&chain[start..=i])?);
            start = i + 1;
        }
    }
    if start < chain.len() {
        solids.push(Solid::from_chain(&chain[start..])?);
    }
    Ok(())
}

impl Solid {
    pub(super) fn full_profile(profile: &Profile) -> Result<Self, ContactError> {
        let tagged: Vec<_> = profile
            .segments()
            .iter()
            .map(|&segment| Tagged {
                segment,
                kind: ComponentKind::Cutter,
            })
            .collect();
        Self::from_chain(&tagged)
    }
}

#[cfg(test)]
mod arc_tests {
    use super::*;

    /// The side test agrees with the angle comparison on every direction,
    /// for short, long and half-turn arcs either way round, including
    /// directions a hair either side of each end.
    #[test]
    fn arc_side_test_matches_the_angle_comparison() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut compared = 0;
        for _ in 0..4000 {
            let start = (next() - 0.5) * 2.0 * TAU;
            let sweep = match (next() * 4.0) as u32 {
                0 => std::f64::consts::PI,
                1 => -std::f64::consts::PI,
                _ => (next() - 0.5) * 2.0 * (TAU - 1e-3),
            };
            let center = DVec2::new(next() * 20.0 - 10.0, next() * 20.0 - 10.0);
            let radius = 0.1 + next() * 5.0;
            let segment = ProfileSegment::Arc {
                start: ProfilePoint::new(
                    center.x + radius * chipwise_trig::cos(start),
                    center.y + radius * chipwise_trig::sin(start),
                ),
                end: ProfilePoint::new(
                    center.x + radius * chipwise_trig::cos(start + sweep),
                    center.y + radius * chipwise_trig::sin(start + sweep),
                ),
                center: ProfilePoint::new(center.x, center.y),
                ccw: sweep > 0.0,
                role: SegmentRole::Cutting,
            };
            let feature = (ComponentKind::Cutter, SegmentRole::Cutting);
            let Some(arc) = Edge::axial(segment, feature).arc() else {
                continue;
            };
            let end = arc.start_angle + arc.sweep;
            let near = [arc.start_angle, end, end + std::f64::consts::PI];
            for k in 0..64 {
                let angle = if k < 48 {
                    next() * TAU
                } else {
                    near[k % 3] + (next() - 0.5) * 1e-8 * f64::from(k as u32 - 47)
                };
                let direction = DVec2::new(chipwise_trig::cos(angle), chipwise_trig::sin(angle));
                assert_eq!(
                    arc.spans(direction),
                    arc.spans_by_angle(direction),
                    "start {start} sweep {sweep} angle {angle}"
                );
                compared += 1;
            }
        }
        assert!(compared > 200_000);
    }
}
