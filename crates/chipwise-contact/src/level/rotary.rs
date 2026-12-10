//! Span-local rotary certificates against the part boundary.
//!
//! At the middle of a span the arguments of the profile are the axial tool
//! coordinate Z and the distance to the tool axis. The rotary axial
//! coordinate X is invariant. An inverse rotation bounds the change of Y
//! and Z separately by sine and sag terms.

use chipwise_cutter::{BandSurface, Profile};
use chipwise_geom::{Bvh, Point3, Vec3, glam::DVec2};

#[derive(Clone, Copy)]
struct Meridian {
    limits: [f64; 2],
    form: Form,
    endpoint_pad: f64,
    max_radius: f64,
}

#[derive(Clone, Copy)]
enum Form {
    Line([f64; 2]),
    Arc { cr: f64, cz: f64, r: f64, sign: f64 },
}

impl Meridian {
    fn radius(self, z: f64) -> f64 {
        match self.form {
            Form::Line([r0, r1]) => {
                let [a, b] = self.limits;
                ((z - a) / (b - a)).mul_add(r1 - r0, r0)
            }
            Form::Arc { cr, cz, r, sign } => {
                let x = (z - cz).abs().min(r);
                let gap = if z < cz { z - (cz - r) } else { cz + r - z };
                let radial = (gap.clamp(0.0, r).sqrt() * r.sqrt() * (1.0 + x / r).sqrt()).min(r);
                cr + sign * radial
            }
        }
    }

    fn extrema(self, a: f64, b: f64) -> [f64; 2] {
        let ra = self.radius(a);
        let rb = self.radius(b);
        let [mut low, mut high] = [ra.min(rb), ra.max(rb)];
        if let Form::Arc { cz, .. } = self.form
            && (a..=b).contains(&cz)
        {
            let mid = self.radius(cz);
            low = low.min(mid);
            high = high.max(mid);
        }
        [low - self.endpoint_pad, high + self.endpoint_pad]
    }

    fn with_radius(self, [mut a, mut b]: [f64; 2], wanted: f64, guard: f64) -> Option<[f64; 2]> {
        let wanted = wanted - guard - self.endpoint_pad;
        match self.form {
            Form::Line(_) => {
                let [ra, rb] = [self.radius(a), self.radius(b)];
                if wanted > ra.max(rb) {
                    return None;
                }
                if wanted > ra.min(rb) {
                    let z = (b - a).mul_add((wanted - ra) / (rb - ra), a);
                    if ra < rb {
                        a = a.max(z - guard);
                    } else {
                        b = b.min(z + guard);
                    }
                }
            }
            Form::Arc { cr, cz, r, sign } if sign > 0.0 && wanted > cr => {
                let d = wanted - cr;
                if d > r {
                    return None;
                }
                let dz = ((r - d) * (r + d)).sqrt() + guard;
                a = a.max(cz - dz);
                b = b.min(cz + dz);
            }
            _ => {}
        }
        (a <= b).then_some([a, b])
    }

    fn support(self, normal: Vec3, [a, b]: [f64; 2]) -> f64 {
        let radial = chipwise_trig::hypot(normal.x, normal.y);
        let value = |z| normal.z * z + radial * self.radius(z);
        let mut upper = value(a).max(value(b));
        if let Form::Arc { cr, cz, r, sign } = self.form
            && sign > 0.0
        {
            let length = chipwise_trig::hypot(radial, normal.z);
            let stationary = r.mul_add(normal.z / length, cz);
            if (a..=b).contains(&stationary) {
                upper = upper.max(normal.z * cz + radial * cr + r * length);
            }
        }
        upper + radial * self.endpoint_pad
    }

    fn upper(self, a: f64, b: f64) -> (Frustum, f64) {
        let [ra, rb] = [self.radius(a), self.radius(b)];
        match self.form {
            Form::Line(_) => (Frustum::new(a, b, ra, rb), 0.0),
            Form::Arc { cr, cz, r, sign } => {
                // For an inner arc, the secant lies outside its convex radial
                // graph. For an outer arc, the tangent lies above its concave
                // radial graph.
                let mid = a.midpoint(b);
                let rm = self.radius(mid);
                if sign < 0.0 {
                    (Frustum::new(a, b, ra, rb), (ra.midpoint(rb) - rm).abs())
                } else {
                    let x = (mid - cz).abs().min(r);
                    let leg = ((r - x) * (r + x)).sqrt();
                    let length = chipwise_trig::hypot(mid - cz, leg);
                    let nr = leg / length;
                    let nz = (mid - cz) / length;
                    if nr > 32.0 * f64::EPSILON {
                        let support = |z: f64| {
                            let guard = 16.0 * f64::EPSILON * (r + (nz * (z - cz)).abs());
                            cr + ((-nz).mul_add(z - cz, r) + guard) / nr
                        };
                        let ra_upper = support(a).max(ra);
                        let rb_upper = support(b).max(rb);
                        (
                            Frustum::new(a, b, ra_upper, rb_upper),
                            (ra_upper - ra).max(rb_upper - rb),
                        )
                    } else {
                        let max = self.extrema(a, b)[1];
                        (Frustum::new(a, b, max, max), max - ra.min(rb))
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Frustum {
    z: [f64; 2],
    r0: f64,
    slope: f64,
}

impl Frustum {
    fn new(a: f64, b: f64, ra: f64, rb: f64) -> Self {
        Self {
            z: [a, b],
            r0: ra,
            slope: if a == b { 0.0 } else { (rb - ra) / (b - a) },
        }
    }

    fn radius(self, z: f64) -> f64 {
        (z - self.z[0]).mul_add(self.slope, self.r0)
    }
}

struct Triangle {
    points: [Point3; 3],
    axial: [f64; 2],
}

pub(super) struct RotarySweep {
    bands: Vec<Meridian>,
    triangles: Vec<Triangle>,
    radius: f64,
    cutter_radius: f64,
    max_orbit: f64,
    closed: bool,
    z: [f64; 2],
    pad: f64,
}

impl RotarySweep {
    pub(super) fn new(
        bvh: &Bvh<'_>,
        profile: &Profile,
        origin: Point3,
        rotary: Vec3,
        seam: Vec3,
        tangent: Vec3,
        radius: f64,
    ) -> Option<Self> {
        let closed = bvh.mesh().is_closed();
        let (bottom, top) = profile.z_range();
        let cutter_radius = profile.max_radius();
        let bounds = bvh.mesh().bounds();
        let scale = bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max(origin.abs())
            .max_element()
            .max(radius)
            .max(cutter_radius)
            .max(bottom.abs())
            .max(top.abs());
        let pad = 128.0 * f64::EPSILON * scale.max(1.0);
        let mut bands = Vec::new();
        for (band, segment) in profile.bands().into_iter().zip(profile.segments()) {
            let mut m = match band.surface {
                BandSurface::Disc { .. } => continue,
                BandSurface::Cylinder { z_low, z_high, r } => Meridian {
                    limits: [z_low, z_high],
                    form: Form::Line([r; 2]),
                    endpoint_pad: 0.0,
                    max_radius: 0.0,
                },
                BandSurface::Cone {
                    z_low,
                    z_high,
                    r_low,
                    r_high,
                } => Meridian {
                    limits: [z_low, z_high],
                    form: Form::Line([r_low, r_high]),
                    endpoint_pad: 0.0,
                    max_radius: 0.0,
                },
                BandSurface::Sphere {
                    z_low,
                    z_high,
                    center_z,
                    radius,
                } => Meridian {
                    limits: [z_low, z_high],
                    form: Form::Arc {
                        cr: 0.0,
                        cz: center_z,
                        r: radius,
                        sign: 1.0,
                    },
                    endpoint_pad: 0.0,
                    max_radius: 0.0,
                },
                BandSurface::Torus {
                    z_low,
                    z_high,
                    center_r,
                    center_z,
                    radius,
                    outer,
                } => Meridian {
                    limits: [z_low, z_high],
                    form: Form::Arc {
                        cr: center_r,
                        cz: center_z,
                        r: radius,
                        sign: if outer { 1.0 } else { -1.0 },
                    },
                    endpoint_pad: 0.0,
                    max_radius: 0.0,
                },
            };
            m.endpoint_pad = [segment.start(), segment.end()]
                .into_iter()
                .map(|p| (p.r - m.radius(p.z)).abs())
                .fold(0.0, f64::max);
            m.max_radius = m.extrema(m.limits[0], m.limits[1])[1].max(0.0);
            // One interior probe suffices only for a connected solid.
            if m.limits
                .into_iter()
                .any(|z| z > bottom && z < top && m.radius(z) <= pad + m.endpoint_pad)
                || matches!(m.form, Form::Arc { cz, sign, .. } if sign < 0.0
                    && cz > m.limits[0] && cz < m.limits[1] && m.radius(cz) <= pad + m.endpoint_pad)
            {
                return None;
            }
            bands.push(m);
        }
        let cutter_radius = bands
            .iter()
            .fold(cutter_radius, |max, m| max.max(m.max_radius));
        let points: Vec<_> = bvh
            .mesh()
            .vertices()
            .iter()
            .map(|&p| {
                let p = p - origin;
                Vec3::new(p.dot(rotary), p.dot(tangent), p.dot(seam))
            })
            .collect();
        if points
            .iter()
            .any(|p| !p.is_finite() || p.abs().max_element() > 1e100)
        {
            return None;
        }
        // In either transverse direction, the triangle's convex combination
        // cannot exceed its furthest corner from the rotary axis.
        let minimum_orbit = (radius + bottom).max(0.0) - pad;
        if bands.is_empty() {
            return None;
        }
        let max_orbit = points
            .iter()
            .map(|q| chipwise_trig::hypot(q.y, q.z))
            .fold(0.0, f64::max);
        let mut triangles: Vec<_> = bvh
            .mesh()
            .triangles()
            .iter()
            .filter_map(|ids| {
                let p = ids.map(|id| points[id as usize]);
                (p.iter()
                    .any(|q| chipwise_trig::hypot(q.y, q.z) >= minimum_orbit))
                .then(|| Triangle {
                    axial: [
                        p[0].x.min(p[1].x).min(p[2].x),
                        p[0].x.max(p[1].x).max(p[2].x),
                    ],
                    points: p,
                })
            })
            .collect();
        triangles.sort_by(|a, b| a.axial[0].total_cmp(&b.axial[0]));
        Some(Self {
            bands,
            triangles,
            radius,
            cutter_radius,
            max_orbit,
            closed,
            z: [bottom, top],
            pad,
        })
    }

    pub(super) fn fibre(&self, x: f64) -> RotaryFibre<'_> {
        let bound = self.cutter_radius + self.pad;
        let n = self.triangles.partition_point(|t| t.axial[0] < x + bound);
        let triangles = self.triangles[..n]
            .iter()
            .filter(|t| t.axial[1] > x - bound)
            .collect();
        RotaryFibre {
            sweep: self,
            triangles,
            x,
        }
    }
}

pub(super) struct RotaryFibre<'a> {
    sweep: &'a RotarySweep,
    triangles: Vec<&'a Triangle>,
    x: f64,
}

impl RotaryFibre<'_> {
    pub(super) fn is_closed(&self) -> bool {
        self.sweep.closed
    }

    pub(super) fn probe_reaches_part(&self) -> bool {
        let [bottom, top] = self.sweep.z;
        (self.sweep.radius + bottom.midpoint(top)).abs() <= self.sweep.max_orbit + self.sweep.pad
    }

    pub(super) fn surface(&self, center: f64, half: f64) -> Option<bool> {
        let sweep = self.sweep;
        if self.triangles.is_empty() {
            return Some(false);
        }
        if half > std::f64::consts::FRAC_PI_2 {
            return None;
        }
        let (sin, cos) = chipwise_trig::sin_cos(center);
        let mut span = Span {
            radius: sweep.radius,
            sin: chipwise_trig::sin(half),
            sag: 2.0 * chipwise_trig::sin(half * 0.5).powi(2),
            pad: sweep.pad,
        };
        // Guard trigonometric and affine transforms, including large axial
        // offsets when the proposed fibre lies well outside the shaft.
        span.pad += 32.0 * f64::EPSILON * self.x.abs();
        let mut free = true;
        for triangle in &self.triangles {
            let axial_distance = (triangle.axial[0] - self.x).max(self.x - triangle.axial[1]);
            let p = triangle.points.map(|p| {
                Vec3::new(
                    p.x - self.x,
                    cos.mul_add(p.y, -sin * p.z),
                    sin.mul_add(p.y, cos * p.z) - sweep.radius,
                )
            });
            let lo = p[0].min(p[1]).min(p[2]);
            let normal = (p[1] - p[0]).cross(p[2] - p[0]).try_normalize();
            let hi = p[0].max(p[1]).max(p[2]);
            if p.into_iter()
                .chain([(p[0] + p[1] + p[2]) / 3.0])
                .any(|point| sweep.whole_witness(point, span))
            {
                return Some(true);
            }
            for &band in &sweep.bands {
                let [a, b] = band.limits;
                let r = band.max_radius;
                if axial_distance > r + span.pad {
                    continue;
                }
                let [dy, dz] = span.motion(a, b, r, axial_distance);
                let a = a.max(lo.z - dz);
                let b = b.min(hi.z + dz);
                if a > b {
                    continue;
                }
                let lateral = (lo.y.max(-hi.y) - dy).max(0.0);
                let required = chipwise_trig::hypot(axial_distance.max(0.0), lateral);
                let Some([a, b]) = band.with_radius([a, b], required, span.pad) else {
                    continue;
                };
                if normal.is_some_and(|n| {
                    [n, -n].into_iter().any(|n| {
                        let plane = p.iter().map(|p| p.dot(n)).fold(f64::INFINITY, f64::min);
                        plane > span.support(band, [a, b], r, n) + span.pad
                    })
                }) {
                    continue;
                }
                let mut remaining = 128;
                match sweep.band(p, band, [a, b], span, axial_distance, &mut remaining) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => free = false,
                }
            }
        }
        free.then_some(false)
    }
}

#[derive(Clone, Copy)]
struct Span {
    radius: f64,
    sin: f64,
    sag: f64,
    pad: f64,
}

impl Span {
    fn motion(self, low: f64, high: f64, r: f64, axial_distance: f64) -> [f64; 2] {
        let orbit = (self.radius + low).abs().max((self.radius + high).abs());
        // A candidate cutter point shares the triangle's invariant X.
        // The remaining tangential reach follows from X² + Y² ≤ r².
        let axial = (axial_distance - self.pad).max(0.0);
        let r = r + self.pad;
        let lateral = ((r - axial).max(0.0) * (r + axial)).sqrt();
        [
            orbit * self.sin + lateral * self.sag + self.pad,
            lateral * self.sin + orbit * self.sag + self.pad,
        ]
    }

    fn support(self, m: Meridian, limits: [f64; 2], cutter_radius: f64, normal: Vec3) -> f64 {
        // A fixed material point arcs around X. Its segment between the
        // two endpoint poses misses the arc by at most orbit times sag.
        // Maximize the complete band at each endpoint, then add that sag
        // projected on the transverse component of this separating plane.
        let cos = 1.0 - self.sag;
        let support = [-self.sin, self.sin]
            .into_iter()
            .map(|sin| {
                let n = Vec3::new(
                    normal.x,
                    cos.mul_add(normal.y, -sin * normal.z),
                    sin.mul_add(normal.y, cos * normal.z),
                );
                m.support(n, limits) + self.radius * (n.z - normal.z)
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let radial = limits
            .into_iter()
            .map(|z| (self.radius + z).abs())
            .fold(0.0, f64::max);
        support
            + chipwise_trig::hypot(radial, cutter_radius)
                * chipwise_trig::hypot(normal.y, normal.z)
                * self.sag
    }
}

impl RotarySweep {
    fn whole_witness(&self, point: Point3, span: Span) -> bool {
        // X does not move. The sine term bounds the largest tangential
        // displacement; using |Y cos| <= |Y| drops an unnecessary sag term.
        let orbit = (point.z + span.radius).abs();
        let dz = point.y.abs() * span.sin + orbit * span.sag + span.pad;
        let radial = chipwise_trig::hypot(point.x, point.y.abs() + orbit * span.sin) + span.pad;
        let [low, high] = [point.z - dz, point.z + dz];
        if low <= self.z[0] + span.pad || high >= self.z[1] - span.pad {
            return false;
        }
        self.bands
            .iter()
            .filter_map(|m| {
                let [a, b] = m.limits;
                let [a, b] = [a.max(low), b.min(high)];
                (a <= b).then(|| m.extrema(a, b)[0])
            })
            .all(|r| radial < r)
    }

    fn convex_witness(&self, point: Point3, band: Meridian, span: Span) -> bool {
        if matches!(band.form, Form::Arc { sign, .. } if sign < 0.0) {
            return false;
        }
        let axial = point.z + span.radius;
        let sag = chipwise_trig::hypot(axial, point.y) * span.sag + span.pad;
        let cos = 1.0 - span.sag;
        // The endpoint balls of radius sag are inside the same convex
        // filled band. Their convex hull contains the complete witness arc.
        [-span.sin, span.sin].into_iter().all(|sin| {
            let y = cos.mul_add(point.y, -sin * axial);
            let z = sin.mul_add(point.y, cos * axial) - span.radius;
            let [low, high] = [z - sag, z + sag];
            low > band.limits[0] + span.pad
                && high < band.limits[1] - span.pad
                && chipwise_trig::hypot(point.x, y.abs() + sag)
                    < band.extrema(low, high)[0] - span.pad
        })
    }

    fn band(
        &self,
        points: [Point3; 3],
        m: Meridian,
        [a, b]: [f64; 2],
        span: Span,
        axial_distance: f64,
        remaining: &mut usize,
    ) -> Option<bool> {
        if *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        let r = m.extrema(a, b)[1].max(0.0);
        let [dy, dz] = span.motion(a, b, r, axial_distance);
        let poly = Polygon::triangle(points)
            .clip(2, a - dz, true)
            .clip(2, b + dz, false);
        if poly.len == 0 {
            return Some(false);
        }
        let (frustum, error) = m.upper(a, b);
        let radial_pad = frustum.slope.abs() * dz + span.pad + m.endpoint_pad;
        if !radial_pad.is_finite() {
            return None;
        }
        let mut free = true;
        // In the center strip the closest possible Y is zero. In each
        // exterior strip it has the appropriate signed affine offset.
        for (patch, shift, center) in [
            (poly.clip(1, -dy, false), -dy, false),
            (poly.clip(1, -dy, true).clip(1, dy, false), 0.0, true),
            (poly.clip(1, dy, true), dy, false),
        ] {
            let patch = patch.points();
            if patch.is_empty() {
                continue;
            }
            let xy = |p: Point3| DVec2::new(p.x, if center { 0.0 } else { p.y - shift });
            let point = gap_minimum(patch, xy, frustum);
            let q = xy(point);
            if let Some(normal) = q.try_normalize() {
                // Verification is an affine support test at every corner.
                // Roundoff in the candidate minimizer can affect work
                // but cannot turn a possible contact into clear evidence.
                if patch.iter().all(|&p| {
                    let radial = normal.dot(xy(p));
                    radial > frustum.radius(p.z) + radial_pad + span.pad && radial > span.pad
                }) {
                    continue;
                }
            }
            if self.whole_witness(point, span)
                || self.convex_witness(point, m, span)
                || patch.iter().copied().any(|p| self.whole_witness(p, span))
            {
                return Some(true);
            }
            free = false;
        }
        if free {
            return Some(false);
        }
        // The outer-envelope minimizer includes independent displacement
        // margins. If that witness fails, minimize the unexpanded band to
        // find a part point that is farther from the actual cutter boundary.
        // A radial minimizer can lie exactly on an exposed end cap even
        // when its triangle penetrates far into the solid. Clip off the
        // cap and the witness's axial motion before choosing that point.
        let witness_low = a.max(self.z[0] + dz + 4.0 * span.pad);
        let witness_high = b.min(self.z[1] - dz - 4.0 * span.pad);
        let middle = poly.clip(2, witness_low, true).clip(2, witness_high, false);
        if !middle.points().is_empty() {
            let inner = Frustum::new(a, b, m.radius(a), m.radius(b));
            let point = gap_minimum(middle.points(), |p| DVec2::new(p.x, p.y), inner);
            if self.whole_witness(point, span) || self.convex_witness(point, m, span) {
                return Some(true);
            }
        }
        let mid = a.midpoint(b);
        if mid == a || mid == b || error < (dy + dz).mul_add(0.03, span.pad) {
            return None;
        }
        let left = self.band(points, m, [a, mid], span, axial_distance, remaining);
        if left == Some(true) {
            return left;
        }
        let right = self.band(points, m, [mid, b], span, axial_distance, remaining);
        if right == Some(true) || left == Some(false) && right == Some(false) {
            right
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct Polygon {
    points: [Point3; 8],
    len: usize,
}

impl Polygon {
    fn triangle(points: [Point3; 3]) -> Self {
        let mut poly = Self {
            points: [Point3::ZERO; 8],
            len: 3,
        };
        poly.points[..3].copy_from_slice(&points);
        poly
    }

    fn points(&self) -> &[Point3] {
        &self.points[..self.len]
    }

    fn clip(self, dim: usize, bound: f64, keep_high: bool) -> Self {
        let mut poly = Self { len: 0, ..self };
        let Some(&last) = self.points().last() else {
            return poly;
        };
        let inside = |p: Point3| {
            if keep_high {
                p[dim] >= bound
            } else {
                p[dim] <= bound
            }
        };
        let mut a = last;
        for &b in self.points() {
            let a_in = inside(a);
            let b_in = inside(b);
            if a_in != b_in {
                // Distinct classifications imply a nonzero divisor.
                let t = ((bound - a[dim]) / (b[dim] - a[dim])).clamp(0.0, 1.0);
                poly.points[poly.len] = a.lerp(b, t);
                poly.len += 1;
            }
            if b_in {
                poly.points[poly.len] = b;
                poly.len += 1;
            }
            a = b;
        }
        poly
    }
}

// On a clipped polygon the radial gap is the norm of a 2D affine map
// minus a linear radius. A projected edge gives a one-dimensional convex
// norm with a closed-form stationary point. The only interior candidate
// that can beat the edges is the axis: away from zero, an interior
// stationary ray has constant objective until it reaches an edge.
fn gap_minimum(polygon: &[Point3], xy: impl Fn(Point3) -> DVec2, side: Frustum) -> Point3 {
    let value = |p: Point3| xy(p).length() - side.radius(p.z);
    let mut best = polygon[0];
    let mut score = value(best);
    let mut record = |p| {
        let v = value(p);
        if v < score {
            score = v;
            best = p;
        }
    };
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        record(a);
        let start = xy(a);
        let delta = xy(b) - start;
        let length = delta.length();
        if length == 0.0 {
            continue;
        }
        let slope = side.slope * (b.z - a.z) / length;
        if slope.abs() < 1.0 {
            let direction = delta / length;
            let cross = start.perp_dot(direction).abs();
            let station = cross * slope / ((1.0 - slope) * (1.0 + slope)).sqrt();
            let t = (station - start.dot(direction)) / length;
            if t > 0.0 && t < 1.0 {
                record(a.lerp(b, t));
            }
        }
    }

    let a = polygon[0];
    let pa = xy(a);
    for edge in polygon[1..].windows(2) {
        let [b, c] = [edge[0], edge[1]];
        let ab = xy(b) - pa;
        let ac = xy(c) - pa;
        let area = ab.perp_dot(ac);
        if area != 0.0 {
            let s = (-pa).perp_dot(ac) / area;
            let t = ab.perp_dot(-pa) / area;
            if s > 0.0 && t > 0.0 && s + t < 1.0 {
                record(a + s * (b - a) + t * (c - a));
            }
        }
    }
    best
}
