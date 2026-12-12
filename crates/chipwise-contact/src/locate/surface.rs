use chipwise_cutter::{Band, BandSurface, Profile, ProfilePoint, ProfileSegment, SegmentRole};
use chipwise_geom::{Point3, Vec2};

use super::ContactFeature;
use super::triangle::Triangle;

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub(super) t: f64,
    pub(super) point: Point3,
    pub(super) feature: ContactFeature,
}

/// Keep the true maximum for pruning and the candidates that can still
/// witness it. Roundoff ties are not transitive. When A ties B and B
/// ties C, A may be too low to witness C even though B still qualifies.
/// The common case (one peak or exact ties) allocates nothing.
pub(super) struct Peak<T = ()> {
    highest: Option<(Hit, T)>,
    close: Vec<(Hit, T)>,
}

impl<T: Copy> Peak<T> {
    pub(super) fn new() -> Self {
        Self {
            highest: None,
            close: Vec::new(),
        }
    }

    pub(super) fn top(&self) -> Option<Hit> {
        self.highest.map(|(h, _)| h)
    }

    pub(super) fn consider(
        &mut self,
        hit: Hit,
        data: T,
        scale: f64,
        key: impl Fn(T, Hit) -> (u32, ContactFeature, usize),
    ) {
        let Some((old, previous)) = self.highest else {
            self.highest = Some((hit, data));
            return;
        };
        let pad = roundoff(scale.max(hit.t.max(old.t).abs()));
        if old.t < hit.t - pad {
            self.highest = Some((hit, data));
            self.close.clear();
            return;
        }
        let earlier = key(data, hit) < key(previous, old);
        if hit.t > old.t {
            if key(previous, old) < key(data, hit) {
                self.close.push((old, previous));
            }
            self.highest = Some((hit, data));
        } else if earlier && hit.t == old.t {
            self.highest = Some((hit, data));
        } else if earlier && hit.t >= old.t - pad {
            self.close.push((hit, data));
        }
    }

    pub(super) fn finish(
        self,
        scale: f64,
        key: impl Fn(T, Hit) -> (u32, ContactFeature, usize),
    ) -> Option<(Hit, T, f64)> {
        let (peak, data) = self.highest?;
        let pad = roundoff(scale.max(peak.t.abs()));
        let (hit, data) = std::iter::once((peak, data))
            .chain(self.close)
            .filter(|(h, _)| h.t >= peak.t - pad)
            .min_by(|(a, x), (b, y)| {
                key(*x, *a)
                    .cmp(&key(*y, *b))
                    .then_with(|| b.t.total_cmp(&a.t))
            })?;
        Some((hit, data, peak.t))
    }
}

impl Peak {
    fn keep(&mut self, hit: Hit, scale: f64) {
        self.consider(hit, (), scale, |_, h| (0, h.feature, 0));
    }

    fn result(self, scale: f64) -> Option<Hit> {
        self.finish(scale, |_, h| (0, h.feature, 0))
            .map(|(hit, _, t)| Hit { t, ..hit })
    }
}

// One filled axial slab with a monotone radius, in chain order. Its
// projection along either sign of Z is a disc. At a projected point the
// slab occupies one continuous axial interval.
pub(super) struct Piece {
    pub(super) low: Floor,
    pub(super) high: Floor,
    pub(super) band_index: usize,
    pub(super) role: SegmentRole,
    pub(super) visible_from_above: bool,
}

impl Piece {
    pub(super) fn append(
        pieces: &mut Vec<Self>,
        band_index: usize,
        band: Band,
        segment: ProfileSegment,
        previous_radius: &mut f64,
    ) {
        let start = segment.start();
        let end = segment.end();
        let circle = match band.surface {
            BandSurface::Sphere {
                center_z, radius, ..
            } => Some((0.0, center_z, radius, true)),
            BandSurface::Torus {
                center_r,
                center_z,
                radius,
                outer,
                ..
            } => Some((center_r, center_z, radius, outer)),
            BandSurface::Disc { .. } | BandSurface::Cylinder { .. } | BandSurface::Cone { .. } => {
                None
            }
        };
        let mut add = |a: ProfilePoint, b: ProfilePoint| {
            let curve = circle.map_or(Curve::Line, |(cr, cz, radius, outer)| Curve::Circle {
                cr,
                cz,
                radius,
                axial_sign: if b.z <= cz { -1.0 } else { 1.0 },
                radial_sign: if outer { 1.0 } else { -1.0 },
            });
            let radius = a.r.max(b.r);
            let visible_from_above = pieces.is_empty() || radius > *previous_radius;
            *previous_radius = previous_radius.max(radius);
            pieces.push(Self {
                low: Floor::new(a, b, curve),
                high: Floor::new(
                    ProfilePoint::new(b.r, -b.z),
                    ProfilePoint::new(a.r, -a.z),
                    curve.reflected(),
                ),
                band_index,
                role: band.role,
                visible_from_above,
            });
        };
        if let Some((cr, cz, radius, outer)) = circle
            && start.z < cz
            && cz < end.z
        {
            let middle = ProfilePoint::new(cr + if outer { radius } else { -radius }, cz);
            add(start, middle);
            add(middle, end);
        } else {
            add(start, end);
        }
    }
}

// Lowest tool Z as a function of projected radius for one slab. The
// constant part is a filled cap; only increasing sides extend beyond it.
pub(super) struct Floor {
    cap: Patch,
    side: Option<Patch>,
}

impl Floor {
    fn new(start: ProfilePoint, end: ProfilePoint, curve: Curve) -> Self {
        let has_side = end.r > start.r && end.z > start.z;
        let cap_radius = if has_side {
            start.r
        } else {
            start.r.max(end.r)
        };
        Self {
            cap: Patch::disc(start.z, cap_radius),
            side: has_side.then_some(Patch { start, end, curve }),
        }
    }

    pub(super) fn lowest_z(&self) -> f64 {
        self.cap.start.z
    }

    pub(super) fn spherical_nose(&self) -> Option<(f64, f64)> {
        let side = self.side?;
        let Curve::Circle {
            cr: 0.0,
            cz,
            radius,
            axial_sign: -1.0,
            radial_sign: 1.0,
        } = side.curve
        else {
            return None;
        };
        (side.start.r == 0.0 && side.end.z == cz)
            .then_some((cz, radius.max(side.end.r).max(cz - side.start.z)))
    }

    pub(super) fn radius(&self) -> f64 {
        self.side.map_or(self.cap.end.r, |p| p.end.r)
    }

    pub(super) fn cap_radius(&self) -> f64 {
        self.cap.end.r
    }

    pub(super) fn solve(
        &self,
        triangle: &Triangle,
        profile: &Profile,
        reflected: bool,
        tolerance: f64,
    ) -> Result<Option<Hit>, ()> {
        if !triangle.may_reach(self.radius()) {
            return Ok(None);
        }
        let mut best = Peak::new();
        // The side includes the axis when the cap is a point.
        if self.cap.end.r > 0.0 || self.side.is_none() {
            triangle.maximize(self.cap, tolerance, &mut best)?;
        }
        if let Some(side) = self.side
            && triangle.maximize(side, tolerance, &mut best).is_err()
        {
            return self.sample(triangle, profile, reflected, tolerance);
        }
        Ok(best.result(triangle.scale))
    }

    // Profile-driven fallback when a band optimizer cannot certify an
    // answer. Each swept cross-section is a disc. Its maximum mesh Z
    // increases monotonically with its radius, so the high slice bounds
    // every section in the interval regardless of local curvature.
    fn sample(
        &self,
        triangle: &Triangle,
        profile: &Profile,
        reflected: bool,
        tolerance: f64,
    ) -> Result<Option<Hit>, ()> {
        let mut best = Peak::new();
        triangle.maximize(self.cap, tolerance, &mut best)?;
        if let Some(side) = self.side {
            let mut top = Peak::new();
            triangle.maximize(Patch::disc(side.end.z, side.end.r), tolerance, &mut top)?;
            if let Some(hit) = top.result(triangle.scale) {
                best.keep(hit, triangle.scale);
                let mut samples = SliceSearch {
                    triangle,
                    profile,
                    reflected,
                    tolerance,
                    best,
                };
                samples.refine(side.start.z, side.end.z, hit)?;
                best = samples.best;
            }
        }
        Ok(best.result(triangle.scale))
    }
}

struct SliceSearch<'a> {
    triangle: &'a Triangle,
    profile: &'a Profile,
    reflected: bool,
    tolerance: f64,
    best: Peak,
}

impl SliceSearch<'_> {
    fn refine(&mut self, lo: f64, hi: f64, top: Hit) -> Result<(), ()> {
        let upper = top.point.z - lo;
        if self
            .best
            .top()
            .is_some_and(|hit| upper <= hit.t + self.tolerance)
        {
            return Ok(());
        }
        let mid = lo.midpoint(hi);
        if mid == lo || mid == hi {
            return Err(());
        }
        let radius = self
            .profile
            .radius_at(if self.reflected { -mid } else { mid })
            .ok_or(())?;
        let mut sample = Peak::new();
        self.triangle
            .maximize(Patch::disc(mid, radius), self.tolerance, &mut sample)?;
        if let Some(hit) = sample.result(self.triangle.scale) {
            self.best.keep(hit, self.triangle.scale);
            self.refine(lo, mid, hit)?;
        }
        self.refine(mid, hi, top)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Curve {
    Line,
    Circle {
        cr: f64,
        cz: f64,
        radius: f64,
        axial_sign: f64,
        radial_sign: f64,
    },
}

impl Curve {
    fn reflected(self) -> Self {
        match self {
            Self::Line => Self::Line,
            Self::Circle {
                cr,
                cz,
                radius,
                axial_sign,
                radial_sign,
            } => Self::Circle {
                cr,
                cz: -cz,
                radius,
                axial_sign: -axial_sign,
                radial_sign,
            },
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Patch {
    pub(super) start: ProfilePoint,
    pub(super) end: ProfilePoint,
    pub(super) curve: Curve,
}

impl Patch {
    pub(super) fn disc(z: f64, r: f64) -> Self {
        Self {
            start: ProfilePoint::new(0.0, z),
            end: ProfilePoint::new(r, z),
            curve: Curve::Line,
        }
    }

    pub(super) fn height(self, r: f64) -> f64 {
        if r <= self.start.r || self.start.z == self.end.z {
            return self.start.z;
        }
        if r >= self.end.r {
            return self.end.z;
        }
        match self.curve {
            Curve::Line => {
                let fraction = (r - self.start.r) / (self.end.r - self.start.r);
                self.start.z + (self.end.z - self.start.z) * fraction
            }
            Curve::Circle {
                cr,
                cz,
                radius,
                axial_sign,
                ..
            } => (cz + axial_sign * circle_half_chord(radius, (r - cr).abs()))
                .clamp(self.start.z, self.end.z),
        }
    }

    pub(super) fn flat(self) -> bool {
        self.start.z == self.end.z
    }

    // The ring direction gives the maximum mesh Z at a projected radius.
    // A conical stationary ray is constant in t, so its ring or edge ends
    // already attain the same maximum.
    pub(super) fn facet_stationary_radius(self, radial_normal: f64) -> Option<f64> {
        match self.curve {
            Curve::Line => None,
            Curve::Circle {
                cr,
                radius,
                radial_sign,
                ..
            } => Some(cr + radial_sign * radius * radial_normal),
        }
    }

    pub(super) fn hit(
        self,
        point: Point3,
        r: f64,
        feature: ContactFeature,
        scale: f64,
        best: &mut Peak,
    ) {
        let hit = Hit {
            t: point.z - self.height(r),
            point,
            feature,
        };
        if hit.t.is_finite() {
            best.keep(hit, scale);
        }
    }
}

pub(super) fn radial(point: Point3) -> Vec2 {
    point.truncate()
}

pub(super) fn length(v: Vec2) -> f64 {
    chipwise_trig::hypot(v.x, v.y)
}

// More accurate than sqrt(radius² - distance²) near tangency. Factoring the
// square roots also avoids squaring a large, otherwise representable radius.
pub(super) fn circle_half_chord(radius: f64, distance: f64) -> f64 {
    let gap = (radius - distance).max(0.0);
    let sum = radius + distance;
    if sum.is_finite() {
        gap.sqrt() * sum.sqrt()
    } else {
        gap.sqrt() * radius.sqrt() * (1.0 + distance / radius).sqrt()
    }
}

pub(super) fn roundoff(scale: f64) -> f64 {
    16.0 * f64::EPSILON * scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{Cutter, CutterShape};

    #[test]
    fn sampled_profile_agrees_for_increasing_faces_and_reflected_upper_bands() {
        for shape in [
            CutterShape::Bull {
                diameter: 6.0,
                corner_radius: 1.0,
            },
            CutterShape::Lollipop {
                diameter: 6.0,
                neck_diameter: 2.0,
            },
        ] {
            let cutter = Cutter::new(shape, 10.0).unwrap();
            let profile = cutter.profile().offset(0.2).unwrap();
            let mut pieces = Vec::new();
            let mut previous_radius = 0.0;
            for (i, (band, segment)) in profile
                .bands()
                .into_iter()
                .zip(profile.segments())
                .enumerate()
            {
                Piece::append(&mut pieces, i, band, *segment, &mut previous_radius);
            }
            let triangle = Triangle::new(
                [
                    Point3::new(-4.0, -1.0, 2.0),
                    Point3::new(3.0, -2.0, 3.0),
                    Point3::new(1.0, 5.0, 1.0),
                ],
                [0, 1, 2],
            );
            let tolerance = 1e-6;
            for piece in pieces {
                for (floor, reflected) in [(&piece.low, false), (&piece.high, true)] {
                    let reflected_triangle;
                    let triangle = if reflected {
                        reflected_triangle = triangle.reflected();
                        &reflected_triangle
                    } else {
                        &triangle
                    };
                    let exact = floor
                        .solve(triangle, &profile, reflected, tolerance)
                        .unwrap();
                    let sampled = floor
                        .sample(triangle, &profile, reflected, tolerance)
                        .unwrap();
                    assert_eq!(exact.is_some(), sampled.is_some());
                    if let (Some(exact), Some(sampled)) = (exact, sampled) {
                        assert!((exact.t - sampled.t).abs() <= tolerance);
                    }
                }
            }
        }
    }
}
