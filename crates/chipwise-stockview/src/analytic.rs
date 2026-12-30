//! Closed-form primitives shared by the blank and the dexel initializer.
use crate::{
    CommitOptions, Occupancy, Result, SharedStock, StockCache, StockContact, StockError,
    StockModel, StockSnapshot, ToolTable, positive,
};
use chipwise_geom::{Aabb3, Point3, TriMesh, Unit3, Vec2, Vec3};
use chipwise_toolpath::Toolpath;
use serde::Serialize;
use std::{
    any::Any,
    f64::consts::{FRAC_PI_2, PI, TAU},
    sync::Arc,
};

/// An axis-aligned part-frame box, or a finite cylinder along any part-frame axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum StockBlank {
    Box(Aabb3),
    Cylinder {
        start: Point3,
        end: Point3,
        radius: f64,
    },
}

impl StockBlank {
    /// The greatest `axis · p` over the blank.
    pub fn support_height(self, axis: Unit3) -> f64 {
        self.support_from(Point3::ZERO, axis)
    }

    /// The greatest `axis · (p - origin)` over the blank, taken from the
    /// blank's extreme point less `origin`. A box's is its farthest corner,
    /// so any other list of that corner measured the same way agrees to the
    /// bit, wherever `origin` and the blank stand.
    pub fn support_from(self, origin: Point3, axis: Unit3) -> f64 {
        let axis = axis.get();
        match self {
            Self::Box(bounds) => {
                let support = Point3::from_array(std::array::from_fn(|i| {
                    if axis[i].is_sign_negative() {
                        bounds.min[i]
                    } else {
                        bounds.max[i]
                    }
                }));
                (support - origin).dot(axis)
            }
            Self::Cylinder { start, end, radius } => {
                let normal = (end - start).normalize();
                (start - origin).dot(axis).max((end - origin).dot(axis))
                    + radius * axis.cross(normal).length()
            }
        }
    }

    pub(crate) fn contains(self, point: Point3) -> bool {
        match self {
            Self::Box(bounds) => bounds.contains_point(point),
            Self::Cylinder { .. } => self.signed_distance(point) <= 0.0,
        }
    }

    /// This blank grown by `distance` mm. It encloses every point within
    /// `distance` of the blank: a cylinder gains it on its radius and at
    /// both ends.
    pub fn expanded(self, distance: f64) -> Self {
        match self {
            Self::Box(bounds) => Self::Box(bounds.expanded(distance)),
            Self::Cylinder { start, end, radius } => {
                let reach = (end - start).normalize() * distance;
                Self::Cylinder {
                    start: start - reach,
                    end: end + reach,
                    radius: radius + distance,
                }
            }
        }
    }

    /// The distances along the segment from `from` to `to`, in mm from
    /// `from`, between which it lies in this closed blank, or `None` when it
    /// misses. A tangent segment meets it. A degenerate segment is its point.
    pub fn segment_span(self, from: Point3, to: Point3) -> Option<[f64; 2]> {
        let length = (to - from).length();
        let Some(direction) = Unit3::new(to - from).filter(|_| length > 0.0) else {
            return self.contains(from).then_some([0.0, 0.0]);
        };
        let [near, far] = self.line(from, direction)?;
        let span = [near.max(0.0), far.min(length)];
        (span[0] <= span[1]).then_some(span)
    }

    /// The distances along the line through `p` in direction `d` between
    /// which it lies in this closed blank.
    fn line(self, p: Point3, d: Unit3) -> Option<[f64; 2]> {
        let d = d.get();
        let mut hits = [f64::NEG_INFINITY, f64::INFINITY];
        match self {
            StockBlank::Box(bounds) => {
                for i in 0..3 {
                    slab(&mut hits, p[i], d[i], bounds.min[i], bounds.max[i])?;
                }
            }
            StockBlank::Cylinder { start, end, radius } => {
                let length = (end - start).length();
                let axis = (end - start) / length;
                let v = p - start;
                let z = v.dot(axis);
                let dz = d.dot(axis);
                slab(&mut hits, z, dz, 0.0, length)?;
                let r = v - axis * z;
                let dr = d - axis * dz;
                let a = dr.length_squared();
                if a <= 1e-30 {
                    if r.length() > radius {
                        return None;
                    }
                } else {
                    let center = -r.dot(dr) / a;
                    let distance = (r + dr * center).length();
                    if distance > radius {
                        return None;
                    }
                    let half = ((radius - distance) * (radius + distance) / a).sqrt();
                    hits[0] = hits[0].max(center - half);
                    hits[1] = hits[1].min(center + half);
                }
            }
        }
        (hits[0] <= hits[1] && hits.into_iter().all(f64::is_finite)).then_some(hits)
    }

    pub(crate) fn signed_distance(self, point: Point3) -> f64 {
        let (q, epsilon) = match self {
            StockBlank::Box(bounds) => {
                let q = (bounds.min - point).max(point - bounds.max);
                return q.max(Vec3::ZERO).length() + q.max_element().min(0.0);
            }
            StockBlank::Cylinder { start, end, radius } => {
                let delta = end - start;
                let length = delta.length();
                let axis = delta / length;
                let v = point - start;
                let axial = v.dot(axis);
                (
                    chipwise_geom::Vec2::new(
                        (v - axis * axial).length() - radius,
                        (-axial).max(axial - length),
                    ),
                    16.0 * f64::EPSILON * (v.abs().max_element() + radius + length),
                )
            }
        };
        let distance = q.max(chipwise_geom::Vec2::ZERO).length() + q.max_element().min(0.0);
        if distance.is_finite() && distance.abs() <= epsilon {
            0.0
        } else {
            distance
        }
    }
}

/// The clearance boundary of an exact cylinder, and the occupancy that goes
/// with it: a prism on a regular polygon circumscribing the circle. It holds
/// all of the cylinder, so no distance to it exceeds the distance to the
/// cylinder, and it reaches at most the tessellation tolerance beyond it.
/// Its faces stand off the cylinder by the rounding of its vertices.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Prism {
    start: Point3,
    axis: Vec3,
    length: f64,
    u: Vec3,
    v: Vec3,
    count: u32,
    /// Maximum displacement from the blank including the end caps.
    excess: f64,
    /// From the axis to each side edge. Each side face stands off the axis
    /// by the radius and the rounding of the corners.
    corner: f64,
}

impl Prism {
    pub(crate) fn new(start: Point3, end: Point3, radius: f64, tolerance: f64) -> Result<Self> {
        let axis = Unit3::new(end - start).ok_or(StockError::InvalidInput("Invalid cylinder"))?;
        let (u, v) = axis.any_orthonormal_pair();
        let length = (end - start).length();
        let pad =
            64.0 * f64::EPSILON * (start.abs().max(end.abs()).max_element() + radius + length);
        let axis = axis.get();
        // Reserve room for rounding the side and both caps before
        // allocating the rest of the distance budget to tessellation.
        let remaining = tolerance - 4.0 * pad;
        if remaining <= 0.0 {
            return Err(StockError::LimitExceeded(
                "Cylinder coordinates are too large for the clearance tolerance",
            ));
        }
        let count = crate::section::circle_segments(radius + pad, remaining, true)? as u32;
        let corner = (radius + pad) / chipwise_trig::cos(PI / f64::from(count));
        // The rim can move both axially and radially. Include rounding of
        // the stored mesh vertices as well as the mathematical prism.
        let excess = chipwise_trig::hypot(corner - radius, pad) + pad;
        if !excess.is_finite() || excess > tolerance {
            return Err(StockError::LimitExceeded(
                "Cylinder clearance tolerance exhausted",
            ));
        }
        Ok(Self {
            start: start - axis * pad,
            axis,
            length: length + 2.0 * pad,
            u: u.get(),
            v: v.get(),
            count,
            excess,
            corner,
        })
    }

    fn end(&self) -> Point3 {
        self.start + self.axis * self.length
    }

    /// The corner `index` across the axis.
    fn corner_at(&self, index: u32) -> Vec2 {
        let angle = TAU * f64::from(index % self.count) / f64::from(self.count);
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        self.corner * Vec2::new(cos, sin)
    }

    /// The farthest the prism reaches beyond the cylinder.
    pub(crate) fn excess(&self) -> f64 {
        self.excess
    }

    /// Covers the rounding of a vertex placed `from` the origin.
    fn rounding(&self, from: Point3) -> f64 {
        let reach = self.start.abs().max(self.end().abs()).max_element();
        64.0 * f64::EPSILON * (reach + from.abs().max_element() + self.corner + self.length)
    }

    /// The ends of the axis and a radius within which the prism lies.
    pub(crate) fn enclosure(&self) -> (Point3, Point3, f64) {
        let radius = self.corner + self.rounding(Point3::ZERO);
        (self.start, self.end(), radius)
    }

    /// The greatest `direction · (p - origin)` over the prism, or more.
    pub(crate) fn support(&self, origin: Point3, direction: Unit3) -> Option<f64> {
        let direction = direction.get();
        let [start, end] = [self.start - origin, self.end() - origin];
        let axial = start.dot(direction).max(end.dot(direction));
        let radial = self.corner * self.axis.cross(direction).length();
        let support = axial + radial + self.rounding(origin);
        support.is_finite().then_some(support)
    }

    pub(crate) fn mesh(&self) -> Result<TriMesh> {
        let end = self.end();
        let mut vertices = vec![self.start, end];
        for i in 0..self.count {
            let corner = self.corner_at(i);
            let radial = self.u * corner.x + self.v * corner.y;
            vertices.extend([self.start + radial, end + radial]);
        }
        let mut faces = Vec::new();
        for i in 0..self.count {
            let a = 2 + 2 * i;
            let b = 2 + 2 * ((i + 1) % self.count);
            faces.extend([
                [0, b, a],
                [1, a + 1, b + 1],
                [a, b, a + 1],
                [b, b + 1, a + 1],
            ]);
        }
        crate::clearance::mesh(vertices, faces)
    }

    /// Exact distance to the prism, negative inside. Non-finite points are
    /// outside.
    pub(crate) fn signed_distance(&self, point: Point3) -> f64 {
        if !point.is_finite() {
            return f64::INFINITY;
        }
        let p = point - self.start;
        let z = p.dot(self.axis);
        let q = Vec2::new(p.dot(self.u), p.dot(self.v));
        // The side between the corners either side of the point's angle is
        // the nearest, and its plane the one it is farthest beyond.
        let angle = chipwise_trig::atan2(q.y, q.x).rem_euclid(TAU);
        let side = (angle / TAU * f64::from(self.count)) as u32;
        let [a, b] = [self.corner_at(side), self.corner_at(side + 1)];
        let normal = (q - a).dot((a + b).normalize());
        let radial = if normal <= 0.0 {
            normal
        } else {
            let t = ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
            (q - a - (b - a) * t).length()
        };
        let q = Vec2::new(radial, (-z).max(z - self.length));
        q.max(Vec2::ZERO).length() + q.max_element().min(0.0)
    }
}

#[derive(Clone)]
pub struct AnalyticStock {
    blank: StockBlank,
    bounds: Aabb3,
    tolerance: f64,
    cache: Arc<StockCache>,
}

impl AnalyticStock {
    /// `tolerance` controls curved contour tessellation and generic rest voxel size.
    /// Point, line, and per-band angular predicates use the exact blank.
    pub fn new(blank: StockBlank, tolerance: f64) -> Result<Self> {
        positive(tolerance, "Analytic tolerance must be positive and finite")?;
        let bounds = match blank {
            StockBlank::Box(bounds) => bounds,
            StockBlank::Cylinder { start, end, radius } => {
                positive(radius, "Stock cylinder radius must be positive and finite")?;
                let axis = Unit3::new(end - start)
                    .ok_or(StockError::InvalidInput("Invalid stock cylinder axis"))?
                    .get();
                let spread = (Vec3::ONE - axis * axis).max(Vec3::ZERO).sqrt() * radius;
                Aabb3 {
                    min: start.min(end) - spread,
                    max: start.max(end) + spread,
                }
            }
        };
        let extent = bounds.extent();
        if !bounds.min.is_finite()
            || !bounds.max.is_finite()
            || !extent.is_finite()
            || extent.min_element() <= 0.0
        {
            return Err(StockError::InvalidInput("Invalid blank bounds"));
        }
        Ok(Self {
            blank,
            bounds,
            tolerance,
            cache: Arc::new(StockCache::default()),
        })
    }

    /// Self-contained source for the exact original enclosure used by a
    /// machine-body checker independently of the sampled material surface.
    pub fn owned_distance(&self) -> Result<crate::StockDistance<'static>> {
        crate::clearance::owned_source(self, SharedStock::new(self.clone()))
    }

    pub fn blank(&self) -> StockBlank {
        self.blank
    }

    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    pub(crate) fn line(&self, p: Point3, d: Unit3) -> Option<[f64; 2]> {
        self.blank.line(p, d)
    }

    /// All angles at which the sample circle crosses one of the blank's
    /// bounding surfaces. Occupancy is constant between consecutive roots.
    pub(crate) fn boundary_angles(&self, center: Point3, u: Vec3, v: Vec3, angles: &mut Vec<f64>) {
        match self.blank {
            StockBlank::Box(bounds) => {
                for i in 0..3 {
                    for limit in [bounds.min[i], bounds.max[i]] {
                        linear_angles(center[i] - limit, u[i], v[i], angles);
                    }
                }
            }
            StockBlank::Cylinder { start, end, radius } => {
                let length = (end - start).length();
                let axis = (end - start) / length;
                let p = center - start;
                let [z, du, dv] = [p, u, v].map(|p| p.dot(axis));
                linear_angles(z, du, dv, angles);
                linear_angles(z - length, du, dv, angles);
                let p = p - axis * z;
                let u = u - axis * du;
                let v = v - axis * dv;
                radial_angles(p, u, v, radius, angles);
            }
        }
    }

    /// The clearance boundary of a cylinder blank.
    pub(crate) fn prism(&self) -> Option<Result<Prism>> {
        match self.blank {
            StockBlank::Box(_) => None,
            StockBlank::Cylinder { start, end, radius } => {
                Some(Prism::new(start, end, radius, self.tolerance))
            }
        }
    }

    pub(crate) fn rest_pitch(&self) -> f64 {
        self.tolerance
            .max(self.bounds.extent().max_element() / 256.0)
    }
}

impl StockModel for AnalyticStock {
    fn continuous_stock_native(&self) -> Option<crate::proof::Prefix> {
        chipwise_dexel::stock::seed::shape(crate::commit::shape(self.blank))
    }

    fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    fn pitch(&self) -> f64 {
        self.rest_pitch()
    }

    fn sampling_error(&self) -> f64 {
        0.0
    }

    fn cell_support_native(
        &self,
        frame: &crate::PlaneFrame,
        local: [[f64; 2]; 3],
    ) -> Result<Option<(crate::measure::Basis, crate::measure::Support)>> {
        match self.blank {
            StockBlank::Box(bounds) => crate::measure::analytic_box_support(*frame, local, bounds),
            StockBlank::Cylinder { .. } => Ok(None),
        }
    }

    fn occupancy(&self, point: Point3) -> Occupancy {
        let distance = self.blank.signed_distance(point);
        Occupancy {
            inside: distance <= 0.0,
            distance_lower_bound_mm: distance.is_finite().then_some(distance.abs()),
        }
    }

    fn contains(&self, point: Point3) -> bool {
        self.blank.contains(point)
    }

    fn height(&self, point: Point3, direction: Unit3) -> Result<Option<f64>> {
        Ok(self.line(point, direction).map(|hit| hit[1]))
    }

    fn exterior_radius(&self, point: Point3, _distance: f64) -> f64 {
        self.blank.signed_distance(point).max(0.0)
    }

    fn cache(&self) -> Option<&StockCache> {
        Some(&self.cache)
    }

    fn shared(&self) -> Option<SharedStock> {
        // The cached scene keeps its source alive without retaining its cache.
        Some(SharedStock::new(Self {
            cache: Arc::default(),
            ..self.clone()
        }))
    }

    fn analytic(&self) -> Option<&AnalyticStock> {
        Some(self)
    }

    fn mesh(&self) -> Result<Option<TriMesh>> {
        match self.blank {
            StockBlank::Box(bounds) => crate::clearance::box_mesh(bounds),
            StockBlank::Cylinder { start, end, radius } => {
                Prism::new(start, end, radius, self.tolerance)?.mesh()
            }
        }
        .map(Some)
    }

    /// The blank's own support. The mesh circumscribes a cylinder, phased
    /// from the part-frame axis, so its vertices reach beyond the material by
    /// up to the tessellation tolerance and by an amount that turns with the
    /// frame.
    fn extent_along(&self, direction: Unit3) -> Option<[f64; 2]> {
        Some([
            -self.blank.support_height(-direction),
            self.blank.support_height(direction),
        ])
    }
}

/// The exact blank as a snapshot: it measures itself and shares nothing,
/// and it cannot be cut.
impl StockSnapshot for AnalyticStock {
    fn estimated_bytes(&self) -> usize {
        size_of::<Self>()
    }

    fn extents(&self, clip: Option<Aabb3>) -> Option<Aabb3> {
        let Some(clip) = clip else {
            return Some(self.bounds);
        };
        // A clipped cylinder's box is not the clip of its box.
        let StockBlank::Box(bounds) = self.blank else {
            return None;
        };
        let inside = Aabb3 {
            min: bounds.min.max(clip.min),
            max: bounds.max.min(clip.max),
        };
        (!inside.is_empty()).then_some(inside)
    }

    fn center_of_volume(&self) -> Option<Point3> {
        Some(match self.blank {
            StockBlank::Box(bounds) => bounds.center(),
            StockBlank::Cylinder { start, end, .. } => start.midpoint(end),
        })
    }

    fn commit_with_contacts(
        &self,
        _path: &Toolpath,
        _tools: &ToolTable,
        _options: CommitOptions,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        Err(StockError::AnalyticCommit)
    }

    fn fresh_view(&self) -> Arc<dyn StockSnapshot> {
        Arc::new(Self {
            cache: Arc::default(),
            ..self.clone()
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn slab(hits: &mut [f64; 2], p: f64, d: f64, low: f64, high: f64) -> Option<()> {
    if d == 0.0 {
        return (p >= low && p <= high).then_some(());
    }
    let a = (low - p) / d;
    let b = (high - p) / d;
    hits[0] = hits[0].max(a.min(b));
    hits[1] = hits[1].min(a.max(b));
    (hits[0] <= hits[1]).then_some(())
}

pub(crate) fn wrap(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
}

pub(crate) fn linear_angles(c: f64, a: f64, b: f64, angles: &mut Vec<f64>) {
    let r = a.hypot(b);
    if r > 0.0 && c.abs() <= r {
        let phase = b.atan2(a);
        let d = (-c / r).acos();
        angles.extend([wrap(phase - d), wrap(phase + d)]);
    }
}

pub(crate) fn radial_angles(p: Vec3, u: Vec3, v: Vec3, radius: f64, angles: &mut Vec<f64>) {
    for (sign, phase) in [(1.0, 0.0), (-1.0, PI)] {
        // tan(theta/2) in [-1,1] covers each half-circle without
        // poles. Numerator of the squared radial inequality.
        let [a, b, c] = [p + sign * u, 2.0 * sign * v, p - sign * u];
        let rr = radius * radius;
        let coefficients = [
            a.length_squared() - rr,
            2.0 * a.dot(b),
            b.length_squared() + 2.0 * a.dot(c) - 2.0 * rr,
            2.0 * b.dot(c),
            c.length_squared() - rr,
        ];
        let mut roots = Vec::new();
        polynomial_roots(&coefficients, &mut roots);
        angles.extend(roots.into_iter().map(|t| wrap(2.0 * t.atan() + phase)));
    }
    angles.extend([-FRAC_PI_2, FRAC_PI_2]);
}

fn polynomial_roots(coeffs: &[f64], roots: &mut Vec<f64>) {
    let Some(degree) = coeffs.iter().rposition(|&x| x != 0.0) else {
        return;
    };
    if degree == 0 {
        return;
    }
    if degree == 1 {
        let t = -coeffs[0] / coeffs[1];
        if (-1.0..=1.0).contains(&t) {
            roots.push(t);
        }
        return;
    }
    let mut cuts = vec![-1.0];
    let derivative = (1..=degree)
        .map(|i| i as f64 * coeffs[i])
        .collect::<Vec<_>>();
    polynomial_roots(&derivative, &mut cuts);
    cuts.push(1.0);
    cuts.sort_unstable_by(f64::total_cmp);
    let evaluate = |t: f64| coeffs.iter().rev().fold(0.0_f64, |y, &c| y.mul_add(t, c));
    for pair in cuts.windows(2) {
        let [mut lo, mut hi] = [pair[0], pair[1]];
        let (a, b) = (evaluate(lo), evaluate(hi));
        if a == 0.0 {
            roots.push(lo);
        }
        if b == 0.0 {
            roots.push(hi);
        }
        if a == 0.0 || b == 0.0 || a.is_sign_positive() == b.is_sign_positive() {
            continue;
        }
        for _ in 0..52 {
            let mid = lo.midpoint(hi);
            if evaluate(mid).is_sign_positive() == a.is_sign_positive() {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        roots.push(lo.midpoint(hi));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rims of a cylinder, densely sampled, with a box's corners: the
    /// points whose greatest projection a blank's support is.
    fn outline(blank: StockBlank) -> Vec<Point3> {
        match blank {
            StockBlank::Box(bounds) => (0..8)
                .map(|i| {
                    Point3::from_array(std::array::from_fn(|axis| {
                        if (i >> axis) & 1 == 0 {
                            bounds.min[axis]
                        } else {
                            bounds.max[axis]
                        }
                    }))
                })
                .collect(),
            StockBlank::Cylinder { start, end, radius } => {
                let (u, v) = Unit3::new(end - start).unwrap().any_orthonormal_pair();
                (0..4096)
                    .flat_map(|i| {
                        let (sin, cos) = chipwise_trig::sin_cos(TAU * f64::from(i) / 4096.0);
                        let rim = (u.get() * cos + v.get() * sin) * radius;
                        [start + rim, end + rim]
                    })
                    .collect()
            }
        }
    }

    #[test]
    fn a_blanks_support_from_any_origin_is_its_farthest_point_and_moves_with_it() {
        let shift = Vec3::new(-731.25, 402.5, 88.125);
        let blanks = [
            StockBlank::Box(Aabb3 {
                min: Point3::new(1.0, -3.0, -1.5),
                max: Point3::new(5.0, 4.5, 0.0),
            }),
            StockBlank::Cylinder {
                start: Point3::new(4.0, -1.0, -1.5),
                end: Point3::new(2.5, 3.0, 0.6),
                radius: 3.1,
            },
        ];
        let axes = [
            Vec3::Z,
            -Vec3::X,
            Vec3::new(0.3, -0.4, 0.86),
            Vec3::new(-0.7, 0.1, -0.2),
            Vec3::new(1.0, 1.0, 1e-9),
        ]
        .map(|axis| Unit3::new(axis).unwrap());
        let origins = [
            Point3::ZERO,
            Point3::new(2.0, 1.5, -0.25),
            Point3::splat(-1.0e4),
        ];
        for blank in blanks {
            let points = outline(blank);
            let moved = match blank {
                StockBlank::Box(bounds) => StockBlank::Box(Aabb3 {
                    min: bounds.min + shift,
                    max: bounds.max + shift,
                }),
                StockBlank::Cylinder { start, end, radius } => StockBlank::Cylinder {
                    start: start + shift,
                    end: end + shift,
                    radius,
                },
            };
            for axis in axes {
                assert_eq!(
                    blank.support_height(axis).to_bits(),
                    blank.support_from(Point3::ZERO, axis).to_bits()
                );
                for origin in origins {
                    let support = blank.support_from(origin, axis);
                    let farthest = points
                        .iter()
                        .map(|point| (*point - origin).dot(axis.get()))
                        .fold(f64::NEG_INFINITY, f64::max);
                    let scale = 1.0 + origin.abs().max_element();
                    match blank {
                        // A box's support is its farthest corner's, exactly.
                        StockBlank::Box(_) => assert_eq!(support, farthest),
                        // No rim point stands above it, and the sampled
                        // rim falls short by at most its sagitta.
                        StockBlank::Cylinder { radius, .. } => {
                            assert!(farthest <= support + 1e-12 * scale);
                            assert!(support - farthest <= radius * 1e-6 + 1e-12 * scale);
                        }
                    }
                    let carried = moved.support_from(origin + shift, axis);
                    assert!((carried - support).abs() <= 1e-12 * (scale + shift.length()));
                }
            }
        }
    }
}
