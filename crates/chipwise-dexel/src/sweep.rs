//! Ray intersection with an axially symmetric solid translated along a line.
//!
//! Let s be the coordinate on the dexel and f the fraction of the translation.
//! Points in the solid satisfy an axial slab and a quadratic radial inequality.
//! For each s the allowed f interval is bounded by the segment ends and the two
//! axial faces. A quadratic takes its minimum at one of those bounds or at its
//! stationary point, so each candidate reduces to a one-dimensional inequality.

use chipwise_geom::array::{Point, Pose, add, dot, scale, sub};

use crate::tool::{Layer, Radius};

mod circular;
mod tilt;
mod turn;

pub(crate) use turn::{Outer, Turn};

const EPSILON: f64 = 1e-10;

/// An interval along a ray, in millimetres.
#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub low: f64,
    pub high: f64,
}

impl Range {
    pub fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        let overlap = Self::new(self.low.max(other.low), self.high.min(other.high));
        (overlap.high > overlap.low + EPSILON).then_some(overlap)
    }

    fn contains(self, value: f64) -> bool {
        value >= self.low - EPSILON && value <= self.high + EPSILON
    }

    fn affine(mut self, origin: f64, direction: f64, limits: Self) -> Option<Self> {
        if direction.abs() <= EPSILON {
            return limits.contains(origin).then_some(self);
        }
        let left = (limits.low - origin) / direction;
        let right = (limits.high - origin) / direction;
        self.low = self.low.max(left.min(right));
        self.high = self.high.min(left.max(right));
        (self.high >= self.low).then_some(self)
    }

    /// Keep values where a*x² + b*x + c <= 0.
    fn quadratic(self, a: f64, b: f64, c: f64) -> [Option<Self>; 2] {
        if a.abs() < EPSILON {
            return [self.affine(c, b, Self::new(f64::NEG_INFINITY, 0.0)), None];
        }
        let discriminant = b.mul_add(b, -4.0 * a * c);
        if discriminant <= 0.0 {
            return [if a < 0.0 { Some(self) } else { None }, None];
        }
        let root = discriminant.sqrt();
        let q = -0.5 * (b + root.copysign(b));
        let p = q / a;
        let r = c / q;
        let (low, high) = (p.min(r), p.max(r));
        if a > 0.0 {
            [self.intersect(Self::new(low, high)), None]
        } else {
            [
                self.intersect(Self::new(f64::NEG_INFINITY, low)),
                self.intersect(Self::new(high, f64::INFINITY)),
            ]
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Path {
    Translation,
    Turn(Turn),
    Tilt(tilt::Tilt),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sweep {
    start: Point,
    delta: Point,
    axis: Point,
    slab: Range,
    radius: Radius,
    path: Path,
    pub min: Point,
    pub max: Point,
}

impl Sweep {
    #[cfg(test)]
    pub(crate) fn is_turn(&self) -> bool {
        matches!(self.path, Path::Turn(_))
    }

    /// Exact ray-solver inputs for a translation, ring turn or tilting layer.
    pub(crate) fn hash_replay_geometry(&self, hash: &mut sha2::Sha256) {
        use sha2::Digest;
        self.replay_geometry(&mut |bytes| hash.update(bytes));
    }

    /// Whether the ray solver reads the same from both sweeps, bit for bit.
    pub(crate) fn same_replay_geometry(&self, other: &Self) -> bool {
        let bits = |sweep: &Self| {
            let mut bytes = Vec::with_capacity(256);
            sweep.replay_geometry(&mut |part| bytes.extend_from_slice(part));
            bytes
        };
        bits(self) == bits(other)
    }

    /// Every ray-solver input, as bytes in a fixed order.
    fn replay_geometry(&self, out: &mut impl FnMut(&[u8])) {
        let Self {
            start,
            delta,
            axis,
            slab,
            radius,
            path,
            min,
            max,
        } = self;
        match path {
            Path::Translation => out(&[0]),
            Path::Turn(turn) => {
                out(&[1]);
                turn.geometry(out);
            }
            Path::Tilt(tilt) => {
                out(&[2]);
                tilt.geometry(out);
            }
        }
        for number in start
            .iter()
            .chain(delta)
            .chain(axis)
            .chain(min)
            .chain(max)
            .chain([&slab.low, &slab.high])
        {
            out(&number.to_bits().to_le_bytes());
        }
        match *radius {
            Radius::Linear { at_low, slope } => {
                out(&[0]);
                for value in [at_low, slope] {
                    out(&value.to_bits().to_le_bytes());
                }
            }
            Radius::Sphere { radius, center } => {
                out(&[1]);
                for value in [radius, center] {
                    out(&value.to_bits().to_le_bytes());
                }
            }
            Radius::Circular(arc) => {
                out(&[2]);
                for value in arc.parameters() {
                    out(&value.to_bits().to_le_bytes());
                }
            }
        }
    }

    pub fn new(from: Pose, to: Pose, axis: Point, layer: Layer) -> Self {
        Self::translated([from.tip, sub(to.tip, from.tip), axis], layer)
    }

    pub(crate) fn matches_layer(&self, layer: Layer) -> bool {
        if self.slab.low.to_bits() != layer.low.to_bits()
            || self.slab.high.to_bits() != layer.high.to_bits()
        {
            return false;
        }
        let same = match (self.radius, layer.radius) {
            (
                Radius::Linear {
                    at_low: a,
                    slope: b,
                },
                Radius::Linear {
                    at_low: c,
                    slope: d,
                },
            )
            | (
                Radius::Sphere {
                    radius: a,
                    center: b,
                },
                Radius::Sphere {
                    radius: c,
                    center: d,
                },
            ) => [a, b].map(f64::to_bits) == [c, d].map(f64::to_bits),
            (Radius::Circular(a), Radius::Circular(b)) => {
                a.parameters().map(f64::to_bits) == b.parameters().map(f64::to_bits)
            }
            _ => false,
        };
        if !same {
            return false;
        }
        let other = Self::translated([self.start, self.delta, self.axis], layer);
        self.min.map(f64::to_bits) == other.min.map(f64::to_bits)
            && self.max.map(f64::to_bits) == other.max.map(f64::to_bits)
    }

    pub(crate) fn shift(&self) -> Option<[Point; 3]> {
        matches!(self.path, Path::Translation).then_some([self.start, self.delta, self.axis])
    }

    pub(crate) fn translated([start, delta, axis]: [Point; 3], layer: Layer) -> Self {
        let bottom = add(start, scale(axis, layer.low));
        let top = add(start, scale(axis, layer.high));
        let envelope = |i: usize| layer.max_radius * (1.0 - axis[i] * axis[i]).max(0.0).sqrt();
        Self {
            start,
            delta,
            axis,
            slab: Range::new(layer.low, layer.high),
            radius: layer.radius,
            path: Path::Translation,
            min: std::array::from_fn(|i| bottom[i].min(top[i]) + delta[i].min(0.0) - envelope(i)),
            max: std::array::from_fn(|i| bottom[i].max(top[i]) + delta[i].max(0.0) + envelope(i)),
        }
    }

    /// One half of the wedge a cylindrical layer sweeps as the tool turns
    /// about a line it points through. See [Turn].
    pub fn turned(turn: Turn, layer: Layer) -> Self {
        let [min, max] = turn.bounds();
        Self {
            start: [0.0; 3],
            delta: [0.0; 3],
            axis: [0.0; 3],
            slab: Range::new(layer.low, layer.high),
            radius: layer.radius,
            path: Path::Turn(turn),
            min,
            max,
        }
    }

    /// A horizontal cylindrical sweep factors into a radial footprint and
    /// an independent axial interval at exactly Cartesian orientation.
    pub fn planar_axis(&self) -> Option<usize> {
        if !matches!(self.path, Path::Translation)
            || !matches!(self.radius, Radius::Linear { slope: 0.0, .. })
        {
            return None;
        }
        let axis = self.axis.iter().position(|&value| value.abs() == 1.0)?;
        if self.delta[axis] != 0.0 || (0..3).any(|i| i != axis && self.axis[i] != 0.0) {
            return None;
        }
        Some(axis)
    }

    /// Caller has a planar cylinder transverse to the ray. At a strictly
    /// positive height within the slab, the axial component subtracts to
    /// +0 in ProfileTerm, and the signs of the zero products on the two
    /// other components are fixed. The only remaining height test in
    /// Polynomial::on_ray is against this same slab (hs = hf = 0).
    pub(crate) fn inside_transverse_band(&self, point: Point, spindle: usize) -> bool {
        let height = (point[spindle] - self.start[spindle]) * self.axis[spindle];
        height > 0.0 && height >= self.slab.low && height <= self.slab.high
    }

    /// Bound a translated cylinder by the box swept by its axis, rounded
    /// by the radius. A spherical band can use its centre alone.
    /// This excludes empty corners of the AABB before point intersections.
    #[inline]
    pub(crate) fn row_bounds(&self, y: f64, z: f64) -> Option<Range> {
        let (low, high, radius) = match (self.path, self.radius) {
            (Path::Translation, Radius::Linear { at_low, slope: 0.0 }) => {
                (self.slab.low, self.slab.high, at_low)
            }
            (Path::Translation, Radius::Sphere { radius, center }) => (center, center, radius),
            _ => return Some(Range::new(self.min[0], self.max[0])),
        };
        let span = |i: usize| {
            let a = self.axis[i] * low;
            let b = self.axis[i] * high;
            (
                a.min(b) + self.delta[i].min(0.),
                a.max(b) + self.delta[i].max(0.),
            )
        };
        let distance = |i: usize, p: f64| {
            let (lo, hi) = span(i);
            let d = p - self.start[i];
            (lo - d).max(d - hi).max(0.)
        };
        let dy = distance(1, y);
        let dz = distance(2, z);
        // Range::quadratic can drop a sub-epsilon quadratic coefficient
        // and Range::affine can then drop the linear term or accept a
        // near-boundary constant. Allow all three squared-distance terms
        // over [0,1]. Only probe_contact can actually remove a sample.
        let bound = radius + (3.0 * EPSILON).sqrt();
        let left = bound * bound - dy * dy - dz * dz;
        if left < 0. {
            return None;
        }
        let dx = left.sqrt();
        let (lo, hi) = span(0);
        Some(Range::new(self.start[0] + lo - dx, self.start[0] + hi + dx))
    }

    pub fn ray(&self, p: Point, direction: usize, limits: Range) -> Option<Range> {
        self.along(direction).at(p, limits)
    }

    pub(crate) fn along(&self, direction: usize) -> RayIntersection<'_> {
        let mut e = [0.0; 3];
        e[direction] = 1.0;
        RayIntersection {
            sweep: self,
            e,
            axis: direction,
            center: self.min[direction].midpoint(self.max[direction]),
            terms: match self.path {
                Path::Translation => DirectionTerms::new(self, e).map(Prepared::Translation),
                Path::Tilt(tilt) => {
                    tilt::endpoint::Bounds::prepare(tilt, self, e).map(Prepared::Tilt)
                }
                Path::Turn(_) => None,
            },
        }
    }

    fn quadratic_ray(&self, p: Point, e: Point, limits: Range) -> Option<Range> {
        self.intersect_ray(DirectionTerms::new(self, e)?.at(self, p), limits)
    }

    fn intersect_ray(&self, polynomial: Polynomial, limits: Range) -> Option<Range> {
        if polynomial.hs.abs() > 1.0 - EPSILON
            && matches!(self.radius, Radius::Linear { slope, .. } if slope.abs() <= EPSILON)
        {
            // An axial ray has one radial footprint. Clip the time range to
            // the cylinder's disk, then project the moving axial caps.
            let hits = Range::new(0.0, 1.0).quadratic(
                polynomial.iff,
                2.0 * polynomial.if0,
                polynomial.i00,
            );
            let mut bounds = Range::new(f64::INFINITY, f64::NEG_INFINITY);
            for hit in hits.into_iter().flatten() {
                for f in [hit.low, hit.high] {
                    for cap in [polynomial.slab.low, polynomial.slab.high] {
                        let coordinate = (cap - polynomial.h0 - polynomial.hf * f) / polynomial.hs;
                        bounds.low = bounds.low.min(coordinate);
                        bounds.high = bounds.high.max(coordinate);
                    }
                }
            }
            return limits.intersect(bounds);
        }
        if polynomial.iff.abs() <= EPSILON
            && polynomial.hf.abs() <= EPSILON
            && polynomial.if0.abs() <= EPSILON
            && polynomial.isf.abs() <= EPSILON
        {
            // Stationary silhouettes, including an axially translated cylinder
            // projected onto a transverse plane.
            return polynomial
                .on_ray(0.0, 0.0, limits)
                .into_iter()
                .flatten()
                .next();
        }
        let mut result: Option<Range> = None;
        let mut consider = |intervals: [Option<Range>; 2]| {
            for interval in intervals.into_iter().flatten() {
                result = Some(match result {
                    Some(bounds) => {
                        Range::new(bounds.low.min(interval.low), bounds.high.max(interval.high))
                    }
                    None => interval,
                });
            }
        };
        consider(polynomial.on_ray(0.0, 0.0, limits));
        consider(polynomial.on_ray(1.0, 0.0, limits));
        if polynomial.hf.abs() > EPSILON {
            for face in [polynomial.slab.low, polynomial.slab.high] {
                consider(polynomial.on_cap(face, limits));
            }
        }
        if polynomial.iff > EPSILON {
            consider(polynomial.on_ray(
                -polynomial.if0 / polynomial.iff,
                -polynomial.isf / polynomial.iff,
                limits,
            ));
        }
        // The linear frustum and clipped sphere layers are convex, as is their
        // Minkowski sum with a segment. Their union on the ray is one interval.
        result.filter(|range| range.high > range.low + EPSILON)
    }

    /// Point intersection with a frozen-axis sweep prefix. A signed pad
    /// expands or erodes both caps and the meridian, for interval bounds
    /// on a changing orientation. Evaluate the quadratic's candidate
    /// minima as local distances to avoid cancellation on long travels.
    pub(crate) fn covers_point(&self, point: Point, until: f64, pad: f64) -> bool {
        debug_assert!(
            matches!(self.path, Path::Translation),
            "a frozen prefix is a translation"
        );
        let p = sub(point, self.start);
        let d = scale(self.delta, -1.0);
        let h = dot(p, self.axis);
        let dh = dot(d, self.axis);
        let cap = Range::new(self.slab.low - pad, self.slab.high + pad);
        if cap.low >= cap.high {
            return false;
        }
        let Some(mut time) = Range::new(0.0, until).affine(h, dh, cap) else {
            return false;
        };
        let (p, d, radius, dr) = match self.radius {
            Radius::Linear { at_low, slope } => (
                sub(p, scale(self.axis, h)),
                sub(d, scale(self.axis, dh)),
                at_low + slope * (h - self.slab.low) + pad * (1.0 + slope.abs()),
                slope * dh,
            ),
            Radius::Sphere { radius, center } => {
                (sub(p, scale(self.axis, center)), d, radius + pad, 0.0)
            }
            Radius::Circular(arc) => {
                return circular::first_contact(arc, p, d, self.axis, cap, time, pad).is_some();
            }
        };
        if radius.min(radius + dr * until) <= 0.0 {
            let Some(positive) = time.affine(radius, dr, Range::new(0.0, f64::INFINITY)) else {
                return false;
            };
            time = positive;
        }
        let inside = |t: f64| {
            let at = add(p, scale(d, t));
            let r = radius + dr * t;
            r > 0.0 && dot(at, at) < r * r
        };
        let a = dot(d, d) - dr * dr;
        if a > 0.0 {
            let t = ((radius * dr - dot(p, d)) / a).clamp(time.low, time.high);
            inside(t)
        } else {
            inside(time.low) || inside(time.high)
        }
    }

    /// Unlike a dexel witness, an arbitrary probe inside the bounding box
    /// need not belong to the turned wedge. Intersect its constant ray first
    /// (the low half owns rays parallel to the turn axis).
    pub(crate) fn probe_contact(&self, point: Point) -> Option<f64> {
        if let Path::Turn(turn) = self.path {
            turn.ray(point, [0.0; 3], Range::new(0.0, 1.0))?;
        }
        self.first_contact(point)
    }

    pub(crate) fn reaches_point(&self, point: Point) -> bool {
        match self.path {
            Path::Tilt(tilt) => tilt.reaches_point(self, point),
            _ => self.probe_contact(point).is_some(),
        }
    }

    pub fn first_contact(&self, point: Point) -> Option<f64> {
        match self.path {
            Path::Turn(turn) => return turn.first_contact(point),
            Path::Tilt(tilt) => return tilt.first_contact(self, point),
            Path::Translation => {}
        }
        if let Radius::Circular(arc) = self.radius {
            return circular::first_contact(
                arc,
                sub(point, self.start),
                scale(self.delta, -1.0),
                self.axis,
                self.slab,
                Range::new(0.0, 1.0),
                0.0,
            );
        }
        let poly = DirectionTerms::new(self, [0.0; 3])?.at(self, point);
        Range::new(0.0, 1.0)
            .affine(poly.h0, poly.hf, self.slab)?
            .quadratic(poly.iff, 2.0 * poly.if0, poly.i00)
            .into_iter()
            .flatten()
            .map(|range| range.low)
            .reduce(f64::min)
    }
}

/// Direction-dependent data shared by all parallel rays through a sweep.
pub(crate) struct RayIntersection<'a> {
    sweep: &'a Sweep,
    e: Point,
    axis: usize,
    center: f64,
    terms: Option<Prepared>,
}

// A shortcut must distinguish a proven miss from an inconclusive bound.
enum RayCut {
    Miss,
    Hit(Range),
    Refine,
}

enum Prepared {
    Translation(DirectionTerms),
    Tilt(tilt::endpoint::Bounds),
}

// Use one origin near the cut for all intersections on the ray. At a
// grazing edge, a quadratic in absolute coordinates can lose a whole
// chord to cancellation far from zero. The stock archive and callbacks
// still use the original coordinates, including exact clipped endpoints.
struct RayFrame {
    origin: f64,
    local: Range,
    original: Range,
}

impl RayFrame {
    fn restore(&self, r: Range) -> Range {
        Range::new(
            if r.low == self.local.low {
                self.original.low
            } else {
                r.low + self.origin
            },
            if r.high == self.local.high {
                self.original.high
            } else {
                r.high + self.origin
            },
        )
    }
}

impl RayIntersection<'_> {
    fn frame(&self, point: &mut Point, limits: Range) -> RayFrame {
        let origin = self.center - point[self.axis];
        point[self.axis] = self.center;
        RayFrame {
            origin,
            local: Range::new(limits.low - origin, limits.high - origin),
            original: limits,
        }
    }

    pub(crate) fn ranges(
        &self,
        point: Point,
        limits: Range,
        runs: &mut Vec<Range>,
        has_stock: impl Fn(Range) -> bool,
    ) {
        runs.clear();
        let Path::Tilt(tilt) = self.sweep.path else {
            runs.extend(self.at(point, limits));
            return;
        };
        let mut point = point;
        let frame = self.frame(&mut point, limits);
        if let Some(Prepared::Tilt(bounds)) = &self.terms {
            match bounds.cut(tilt, self.sweep, point, frame.local) {
                RayCut::Miss => return,
                RayCut::Hit(hit) => {
                    let hit = frame.restore(hit);
                    if has_stock(hit) {
                        runs.push(hit);
                    }
                    return;
                }
                RayCut::Refine => {}
            }
        }
        tilt.ranges(self.sweep, point, self.e, frame.local, runs, |r| {
            has_stock(frame.restore(r))
        });
        for r in runs {
            *r = frame.restore(*r);
        }
    }

    pub(crate) fn at(&self, point: Point, limits: Range) -> Option<Range> {
        debug_assert!(
            !self.sweep.is_tilting(),
            "a tilting layer can have multiple runs"
        );
        let mut point = point;
        let frame = self.frame(&mut point, limits);
        let hit = match (&self.terms, self.sweep.path, self.sweep.radius) {
            (_, Path::Turn(turn), _) => turn.ray(point, self.e, frame.local),
            (Some(Prepared::Translation(terms)), _, _) => self
                .sweep
                .intersect_ray(terms.at(self.sweep, point), frame.local),
            (_, Path::Translation, Radius::Circular(arc)) => {
                circular::ray(self.sweep, arc, point, self.e, frame.local)
            }
            _ => None,
        }?;
        Some(frame.restore(hit))
    }
}

// A point on a quadratic profile satisfies |offset|² - radius² <= 0.
// Both terms vary linearly with distance along the ray and time during a
// translation. A tilted sweep uses the same coordinates at its end poses.
struct ProfileTerm {
    offset: Point,
    radius: f64,
}

impl ProfileTerm {
    fn at(sweep: &Sweep, axis: Point, p: Point, height: f64) -> Self {
        match sweep.radius {
            Radius::Linear { at_low, slope } => Self {
                offset: sub(p, scale(axis, height)),
                radius: at_low + slope * (height - sweep.slab.low),
            },
            Radius::Sphere { radius, center } => Self {
                offset: sub(p, scale(axis, center)),
                radius,
            },
            Radius::Circular(_) => unreachable!("circular sweeps have no polynomial terms"),
        }
    }

    fn product(&self, other: &Self) -> f64 {
        dot(self.offset, other.offset) - self.radius * other.radius
    }
}

struct Projection {
    height: f64,
    term: ProfileTerm,
    squared: f64,
}

impl Projection {
    fn new(axis: Point, vector: Point, radius: Radius) -> Option<Self> {
        let height = dot(vector, axis);
        let term = match radius {
            Radius::Linear { slope, .. } => ProfileTerm {
                offset: sub(vector, scale(axis, height)),
                radius: slope * height,
            },
            Radius::Sphere { .. } => ProfileTerm {
                offset: vector,
                radius: 0.0,
            },
            Radius::Circular(_) => return None,
        };
        Some(Self {
            height,
            squared: term.product(&term),
            term,
        })
    }
}

struct DirectionTerms {
    ray: Projection,
    travel: Projection,
    isf: f64,
}

impl DirectionTerms {
    fn new(sweep: &Sweep, direction: Point) -> Option<Self> {
        let ray = Projection::new(sweep.axis, direction, sweep.radius)?;
        let travel = Projection::new(sweep.axis, scale(sweep.delta, -1.0), sweep.radius)?;
        Some(Self {
            isf: ray.term.product(&travel.term),
            ray,
            travel,
        })
    }

    fn at(&self, sweep: &Sweep, point: Point) -> Polynomial {
        let p = sub(point, sweep.start);
        let h0 = dot(p, sweep.axis);
        let offset = ProfileTerm::at(sweep, sweep.axis, p, h0);
        Polynomial {
            slab: sweep.slab,
            h0,
            hs: self.ray.height,
            hf: self.travel.height,
            i00: offset.product(&offset),
            is0: self.ray.term.product(&offset),
            if0: self.travel.term.product(&offset),
            iss: self.ray.squared,
            isf: self.isf,
            iff: self.travel.squared,
        }
    }
}

struct Polynomial {
    slab: Range,
    h0: f64,
    hs: f64,
    hf: f64,
    i00: f64,
    is0: f64,
    if0: f64,
    iss: f64,
    isf: f64,
    iff: f64,
}

impl Polynomial {
    // A cap satisfies hs*s + hf*f = face - h0. Solve for f only if
    // axial travel exceeds the largest axial contribution of the ray.
    // For nearly transverse travel, dividing by a tiny hf and squaring
    // the resulting slope can turn a radial miss into a spurious interval
    // that extends the entire convex hull to the cap.
    fn on_cap(&self, face: f64, limits: Range) -> [Option<Range>; 2] {
        let offset = face - self.h0;
        if self.hs == 0.0 || self.hs.abs() * limits.high.abs().max(limits.low.abs()) < self.hf.abs()
        {
            return self.on_ray(offset / self.hf, -self.hs / self.hf, limits);
        }
        let first = offset / self.hs;
        let slope = -self.hf / self.hs;
        let last = first + slope;
        if first.min(last) > limits.high || first.max(last) < limits.low {
            return [None, None];
        }
        let a = self.iff + slope * (2.0 * self.isf + slope * self.iss);
        let b = 2.0 * (self.if0 + slope * self.is0 + first * (self.isf + slope * self.iss));
        let c = self.i00 + first * (2.0 * self.is0 + first * self.iss);
        Range::new(0.0, 1.0).quadratic(a, b, c).map(|hit| {
            let span = hit?;
            let start = first + slope * span.low;
            let end = first + slope * span.high;
            limits.intersect(Range::new(start.min(end), start.max(end)))
        })
    }

    fn on_ray(&self, first: f64, slope: f64, limits: Range) -> [Option<Range>; 2] {
        let Some(limits) = limits
            .affine(first, slope, Range::new(0.0, 1.0))
            .and_then(|range| {
                range.affine(
                    self.h0 + self.hf * first,
                    self.hs + self.hf * slope,
                    self.slab,
                )
            })
        else {
            return [None, None];
        };
        let a = self.iss + slope * (2.0 * self.isf + slope * self.iff);
        let b = 2.0 * (self.is0 + slope * self.if0 + first * (self.isf + slope * self.iff));
        let c = self.i00 + first * (2.0 * self.if0 + first * self.iff);
        limits.quadratic(a, b, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::Component;

    fn flat(a: Point, b: Point, axis: Point) -> Sweep {
        Sweep::new(
            Pose { tip: a, axis },
            Pose { tip: b, axis },
            axis,
            Layer {
                low: 0.0,
                high: 2.0,
                radius: Radius::Linear {
                    at_low: 1.0,
                    slope: 0.0,
                },
                max_radius: 1.0,
                component: Component::Cutter,
            },
        )
    }

    #[test]
    fn linear_cutter_reaches_between_the_end_poses() {
        let sweep = flat([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let range = sweep
            .ray([5.0, 0.0, 1.0], 1, Range::new(-10.0, 10.0))
            .unwrap();
        assert!((range.low + 1.0).abs() < 1e-10);
        assert!((range.high - 1.0).abs() < 1e-10);
        assert!((sweep.first_contact([5.0, 0.0, 1.0]).unwrap() - 0.4).abs() < 1e-10);
    }

    #[test]
    fn frozen_prefix_tests_radial_laws_and_axial_caps() {
        let axis = [0.0, 0.0, 1.0];
        let from = Pose {
            tip: [0.0; 3],
            axis,
        };
        let to = Pose {
            tip: [10.0, 0.0, 0.0],
            axis,
        };
        for radius in [
            Radius::Linear {
                at_low: 1.0,
                slope: -0.25,
            },
            Radius::Sphere {
                radius: 1.0,
                center: 1.0,
            },
        ] {
            let sweep = Sweep::new(
                from,
                to,
                axis,
                Layer {
                    low: 0.0,
                    high: 2.0,
                    radius,
                    max_radius: 1.0,
                    component: Component::Cutter,
                },
            );
            let inset = -1e-7;
            assert!(sweep.covers_point([5.0, 0.5, 1.0], 0.5, inset));
            assert!(!sweep.covers_point([5.0, 0.5, 1.0], 0.39, inset));
            assert!(!sweep.covers_point([5.0, 0.5, 0.0], 0.5, inset));
            assert!(!sweep.covers_point([5.0, 1.0, 1.0], 0.5, inset));
        }
    }

    #[test]
    fn drilling_at_an_oblique_angle_has_continuous_axial_sweep() {
        let axis = [0.0, 0.6, 0.8];
        let sweep = flat([0.0; 3], scale(axis, 4.0), axis);
        let range = sweep
            .ray([0.0, 1.8, 0.0], 2, Range::new(-10.0, 10.0))
            .unwrap();
        assert!((range.low - (2.4 - 1.0 / 0.6)).abs() < 1e-10);
        assert!((range.high - (2.4 + 1.0 / 0.6)).abs() < 1e-10);
    }

    #[test]
    fn nearly_transverse_cap_motion_cannot_bridge_a_radial_miss() {
        // In this section the radial coordinate is .8*x - .6*y - .1*t.
        // Neither cap clips the true chord. Solving the cap for time by
        // dividing by tiny axial travel used to extend the cut to x=2.32.
        let layer = Layer {
            low: 0.0,
            high: 3.0,
            radius: Radius::Linear {
                at_low: 1.0,
                slope: 0.0,
            },
            max_radius: 1.0,
            component: Component::Cutter,
        };
        for dz in [-2e-10, 3e-10, -2e-8, 0.0] {
            let delta = [0.08 + dz * 0.6, -0.06 + dz * 0.8, 0.0];
            for (y, z) in [(2.01, 0.95_f64), (2.12, 0.95)] {
                let chord = (1.0 - z * z).sqrt();
                let low = (0.6 * y - chord) / 0.8;
                let high = (0.6 * y + 0.1 + chord) / 0.8;
                let axis = [0.6, 0.8, 0.0];
                for index in 0..3 {
                    let rotate = |mut p: Point| {
                        p.rotate_right(index);
                        p
                    };
                    let sweep = Sweep::translated([[0.0; 3], rotate(delta), rotate(axis)], layer);
                    let limits = Range::new(sweep.min[index], sweep.max[index]);
                    let actual = sweep.ray(rotate([0.0, y, z]), index, limits).unwrap();
                    assert!((actual.low - low).abs() < 1e-10, "{actual:?} vs {low}");
                    assert!((actual.high - high).abs() < 1e-10, "{actual:?} vs {high}");
                }
            }
        }
    }

    #[test]
    fn moving_cap_can_set_the_extreme_between_poses() {
        // At y=z=0 the upper cap is x<=1+.5*t and the wall is x<=1.25-.5*t.
        // They meet at t=1/4, beyond either end pose.
        let layer = Layer {
            low: 0.0,
            high: 0.6,
            radius: Radius::Linear {
                at_low: 1.0,
                slope: 0.0,
            },
            max_radius: 1.0,
            component: Component::Cutter,
        };
        let sweep = Sweep::translated([[0.0; 3], [-0.14, 0.48, 0.0], [0.6, 0.8, 0.0]], layer);
        let cut = sweep.ray([0.0; 3], 0, Range::new(-2.0, 2.0)).unwrap();
        assert!(cut.low.abs() < 1e-10);
        assert!((cut.high - 1.125).abs() < 1e-10, "{cut:?}");
    }
}
