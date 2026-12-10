//! Filled translating bands using the directional locator's feature equations.

use super::*;
use crate::level::fibres::{covers, insert};

pub(crate) struct PushNarrow {
    profile: Profile,
    bands: Vec<Band>,
    tolerance: f64,
    nose_ball: Option<(f64, f64)>,
}

impl PushNarrow {
    pub(crate) fn new(profile: Profile, tolerance: f64) -> Self {
        let bands = bands(&profile);
        let nose_ball = enclosed_ball(&bands);
        Self {
            bands,
            profile,
            tolerance,
            nose_ball,
        }
    }

    pub(crate) fn profile(&self) -> &Profile {
        &self.profile
    }

    pub(crate) fn nose_ball(&self) -> Option<(f64, f64)> {
        // An allowance can make the stored bottom differ by an ulp from
        // center − radius. The rotary solver uses guarded inner and outer
        // radii. The exact translating shortcut keeps its stricter check.
        let [first, second, ..] = &self.bands[..] else {
            return None;
        };
        let Meridian::Circle {
            a,
            b,
            cr: 0.0,
            cz,
            r,
            outer: true,
            ..
        } = first.meridian
        else {
            return None;
        };
        let Meridian::Line { a: start, b: end } = second.meridian else {
            return None;
        };
        let eps = 8.0 * roundoff(r.max(cz.abs()));
        (a.z == self.profile.z_range().0
            && (a.z - (cz - r)).abs() <= eps
            && b.z == cz
            && start.z == cz
            && end.z >= cz + r - eps
            && start.r.min(end.r) >= r - eps)
            .then_some((cz, r))
    }

    pub(crate) fn intervals(
        &self,
        points: [Point3; 3],
        eps: f64,
        mut visit: impl FnMut([f64; 2]),
        mut uncertain: impl FnMut([f64; 2]),
    ) {
        let z_low = points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let z_high = points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        let y_low = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let y_high = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        let side = y_low.max(-y_high).max(0.0);
        let mut pair = None;
        let nose_ball = self.nose_ball.filter(|&(_, radius)| radius > 2.0 * eps);
        if let Some((center, radius)) = nose_ball
            && z_low <= center + radius
            && z_high >= center - radius
            && side <= radius
        {
            let relative = points.map(|p| p - center * Vec3::Z);
            if let Some([low, high]) = ball_interval(relative, Vec3::X, radius)
                && ball_interval(relative, Vec3::X, radius - 2.0 * eps).is_some()
            {
                visit([low - eps, high + eps]);
            }
        }

        for &band in &self.bands {
            let m = band.meridian;
            let [a, b] = m.rims();
            if z_low > b.z + eps || z_high < a.z - eps || side > m.radius_max() + eps {
                continue;
            }
            if nose_ball.is_some_and(|(center, radius)| {
                matches!(m, Meridian::Circle { cr: 0.0, cz, r, .. }
                    if center == cz && radius == r && a.z >= center - radius && b.z <= center + radius)
            }) {
                continue;
            }

            // A shoulder disc has no volume of its own. Its inner circle
            // continues through the adjacent axial slabs, whose closed caps
            // already include the circle and can certify strict penetration.
            if a.z == b.z {
                continue;
            }
            let pair = pair.get_or_insert_with(|| {
                CastPair::new(points, self.profile.max_radius(), self.tolerance, eps)
            });
            let outer_range = [pair.low, pair.high];
            if let Some(z) = [a.z, b.z]
                .into_iter()
                .find(|&z| z_low >= z - eps && z_high <= z + eps)
            {
                // A triangle confined to a shoulder plane can penetrate
                // only in the radial overlap of the two incident slabs.
                // Above or below that circle it only grazes the shoulder.
                if let Some(radius) = self.seam_radius(z) {
                    let disc = cap(ProfilePoint::new(radius, z));
                    let planar = points.map(|p| p.with_z(z));
                    if projection_gap(planar, disc, [z, z]) > eps {
                        let cast = CastPair::new(planar, radius, self.tolerance, eps);
                        match cast.closed(Band {
                            meridian: disc,
                            ..band
                        }) {
                            Ok(Some(hits)) => visit(hits.range(eps)),
                            _ => uncertain(outer_range),
                        }
                    }
                }
                continue;
            }
            if matches!(m, Meridian::Circle { outer: false, .. }) {
                self.inner_arc(pair, band, [a, b], &mut visit, &mut uncertain);
                continue;
            }

            if !slab_penetrates(points, m, eps) {
                continue;
            }
            match pair.closed(band) {
                Ok(Some(hits)) => visit(hits.range(eps)),
                _ if matches!(m, Meridian::Circle { .. }) => {
                    // The closed-form outer-arc edge solver may reject an
                    // ill-conditioned stationary bracket. Use inner and outer
                    // frusta, as for an inner arc.
                    self.inner_arc(pair, band, [a, b], &mut visit, &mut uncertain);
                }
                _ => uncertain(outer_range),
            }
        }
    }

    fn seam_radius(&self, z: f64) -> Option<f64> {
        let (bottom, top) = self.profile.z_range();
        if z <= bottom || z >= top {
            return None;
        }
        self.bands
            .iter()
            .map(|band| band.meridian)
            .filter_map(|meridian| {
                let [a, b] = meridian.rims();
                (a.z < b.z && a.z <= z && z <= b.z).then(|| meridian.radius(z))
            })
            .reduce(f64::min)
    }

    fn strict_slice(&self, points: [Point3; 3], m: Meridian, eps: f64) -> bool {
        let [a, b] = m.rims();
        if a.z < b.z {
            return slab_penetrates(points, m, eps);
        }
        let (bottom, top) = self.profile.z_range();
        if a.z <= bottom + eps || a.z >= top - eps {
            return false;
        }
        let radius = self.seam_radius(a.z).unwrap_or(0.0).min(b.r);
        projection_gap(points, cap(ProfilePoint::new(radius, a.z)), [a.z, a.z]) > eps
    }

    fn inner_arc(
        &self,
        pair: &CastPair,
        band: Band,
        [a, b]: [ProfilePoint; 2],
        visit: &mut impl FnMut([f64; 2]),
        uncertain: &mut impl FnMut([f64; 2]),
    ) {
        let Meridian::Circle {
            cr, cz, r, outer, ..
        } = band.meridian
        else {
            return;
        };
        let (bottom, top) = self.profile.z_range();
        let z_range = pair
            .forward
            .p
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                [lo.min(p.z), hi.max(p.z)]
            });
        let low = a.z.max(z_range[0]);
        let high = b.z.min(z_range[1]);
        if low > high || high <= bottom + pair.eps || low >= top - pair.eps {
            return;
        }
        let at = |z| ProfilePoint::new(band.meridian.radius(z), z);
        let requested = self.tolerance * 0.25;
        let inset = pair.solve_tolerance() + pair.eps * 4.0;
        let mut feasible = Vec::new();
        let mut certified = Vec::new();

        // Seed both extremes and the midpoint. The sampled discs buy
        // feasible occupancy over long ranges, so overlapping frusta
        // need refinement only where they extend that interval union.
        for z in [
            low.max(bottom + 2.0 * pair.eps),
            high.min(top - 2.0 * pair.eps),
            low.midpoint(high),
        ] {
            let disc = Band {
                meridian: cap(at(z)),
                ..band
            };
            if let Ok(Some(hits)) = pair.closed(disc)
                && self.strict_slice(pair.forward.p, disc.meridian, pair.eps)
            {
                add_feasible(&mut feasible, hits, inset);
            }
        }
        if low == high {
            for span in feasible {
                visit([span[0] - inset - pair.eps, span[1] + inset + pair.eps]);
            }
            return;
        }
        let mut stack = vec![[at(low), at(high)]];
        let mut potential = Vec::new();
        let mut work = 0;
        while let Some([a, b]) = stack.pop() {
            work += 1;
            let z = a.z.midpoint(b.z);
            let leg = circle_half_chord(r, (z - cz).abs());
            if leg == 0.0 || work > 4096 {
                uncertain([pair.low, pair.high]);
                break;
            }
            let sign = if outer { 1.0 } else { -1.0 };
            let mid = ProfilePoint::new(cr + sign * leg, z);
            let slope = sign * (cz - z) / leg;
            let tangent = [a, b].map(|p| ProfilePoint::new(slope.mul_add(p.z - z, mid.r), p.z));
            let (outside, inside) = if outer {
                (tangent, [a, b])
            } else {
                ([a, b], tangent)
            };
            let outside = outside.map(|p| ProfilePoint::new(p.r.max(0.0) + pair.eps, p.z));
            let piece = |[a, b]: [ProfilePoint; 2]| Band {
                meridian: Meridian::Line { a, b },
                ..band
            };
            let outside = match pair.closed(piece(outside)) {
                Ok(Some(hits)) => hits.range(pair.eps),
                Ok(None) => continue,
                Err(()) => {
                    uncertain([pair.low, pair.high]);
                    continue;
                }
            };
            if inside.iter().all(|p| p.r >= 0.0) {
                let segment = piece(inside);
                if let Ok(Some(hits)) = pair.closed(segment)
                    && self.strict_slice(pair.forward.p, segment.meridian, pair.eps)
                {
                    add_feasible(&mut feasible, hits, inset);
                }
            }
            if within(&feasible, outside, requested) {
                insert(&mut certified, outside);
            } else if b.z - a.z <= 32.0 * pair.eps || z <= a.z || z >= b.z {
                insert(&mut potential, outside);
            } else {
                stack.push([mid, b]);
                stack.push([a, mid]);
            }
        }
        for span in potential {
            if within(&feasible, span, requested) {
                insert(&mut certified, span);
            } else {
                uncertain(span);
            }
        }
        for span in feasible.into_iter().chain(certified) {
            visit(span);
        }
    }
}

// A positive radial overlap anywhere in the open axial slab proves an
// intersection of the triangle and the tool interior at some translation.
// Convexity then makes all parameters strictly between the two supports
// penetrating. Approaching a slab endpoint from inside preserves a strictly
// positive radial overlap there. Exclude triangles that only graze a cap.
fn slab_penetrates(points: [Point3; 3], m: Meridian, eps: f64) -> bool {
    let [a, b] = m.rims();
    projection_gap(points, m, [a.z + eps, b.z - eps]) > eps
}

fn projection_gap(points: [Point3; 3], m: Meridian, [low, high]: [f64; 2]) -> f64 {
    if low > high {
        return f64::NEG_INFINITY;
    }
    // At a fixed height, minimum |y| in the projected triangle is either
    // zero on the interior axis segment or the value on a boundary edge.
    let mut gap = f64::NEG_INFINITY;
    let mut axis_low = f64::INFINITY;
    let mut axis_high = f64::NEG_INFINITY;
    let mut record = |y: f64, z| gap = gap.max(m.radius(z) - y.abs());
    for (i, p) in points.into_iter().enumerate() {
        let q = points[(i + 1) % 3];
        let include_axis = |z: f64, low: &mut f64, high: &mut f64| {
            *low = low.min(z);
            *high = high.max(z);
        };
        if p.y == 0.0 {
            include_axis(p.z, &mut axis_low, &mut axis_high);
        }
        if (p.y < 0.0 && q.y > 0.0) || (p.y > 0.0 && q.y < 0.0) {
            let f = p.y / (p.y - q.y);
            include_axis((q.z - p.z).mul_add(f, p.z), &mut axis_low, &mut axis_high);
        }
        let lo = low.max(p.z.min(q.z));
        let hi = high.min(p.z.max(q.z));
        if lo > hi {
            continue;
        }
        if p.z == q.z {
            record(p.y, p.z);
            record(q.y, q.z);
            continue;
        }
        let dy = q.y - p.y;
        let dz = q.z - p.z;
        let at = |z: f64| ((z - p.z) / dz).mul_add(dy, p.y);
        record(at(lo), lo);
        record(at(hi), hi);
        // Line radii have no interior maximum on an edge of fixed Y sign.
        // For an outer circular arc, dr/dz equals ± the edge slope.
        if let Meridian::Circle {
            cz, r, outer: true, ..
        } = m
        {
            let offset = r * (dy / chipwise_trig::hypot(dy, dz));
            for z in [cz - offset, cz + offset] {
                if lo < z && z < hi {
                    record(at(z), z);
                }
            }
        }
    }
    let lo = low.max(axis_low);
    let hi = high.min(axis_high);
    if lo <= hi {
        record(0.0, lo);
        record(0.0, hi);
        if let Meridian::Circle {
            cz, outer: true, ..
        } = m
            && lo < cz
            && cz < hi
        {
            record(0.0, cz);
        }
    }
    gap
}

struct CastPair {
    forward: Triangle,
    backward: Triangle,
    low: f64,
    high: f64,
    eps: f64,
    tolerance: f64,
}

#[derive(Clone, Copy)]
struct Ends {
    low: Event,
    high: Event,
}

impl Ends {
    fn range(self, pad: f64) -> [f64; 2] {
        [self.low.t - pad, self.high.t + pad]
    }
}

impl CastPair {
    fn new(points: [Point3; 3], radius: f64, tolerance: f64, eps: f64) -> Self {
        let min = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        Self {
            forward: Triangle::new(points, [0, 1, 2], 0, Vec3::X),
            backward: Triangle::new(points, [0, 1, 2], 0, -Vec3::X),
            low: min - radius - 4.0 * eps,
            high: max + radius + 4.0 * eps,
            eps,
            tolerance,
        }
    }

    fn solve_tolerance(&self) -> f64 {
        (self.tolerance * 0.125).min(1e-9)
    }

    fn closed(&self, band: Band) -> Result<Option<Ends>, ()> {
        let [a, b] = band.meridian.rims();
        let cast = |shape: &Triangle, direction, low, high| {
            let mut search = Search {
                d: direction,
                low,
                high,
                eps: self.eps,
                tolerance: self.solve_tolerance(),
                unresolved: f64::NEG_INFINITY,
                best: None,
            };
            for m in [band.meridian, cap(a), cap(b)] {
                shape.test(
                    Band {
                        meridian: m,
                        ..band
                    },
                    &mut search,
                );
            }
            if search.certified() {
                Ok(search.best)
            } else {
                Err(())
            }
        };
        let Some(high) = cast(&self.forward, Vec3::X, self.low, self.high)? else {
            return Ok(None);
        };
        let Some(mut low) = cast(&self.backward, -Vec3::X, -self.high, -self.low)? else {
            return Err(());
        };
        low.t = -low.t;
        if low.t > high.t {
            return Err(());
        }
        Ok(Some(Ends { low, high }))
    }
}

fn add_feasible(feasible: &mut Vec<[f64; 2]>, hits: Ends, inset: f64) {
    let [low, high] = hits.range(-inset);
    if low <= high {
        insert(feasible, [low, high]);
    }
}

fn within(feasible: &[[f64; 2]], [low, high]: [f64; 2], pad: f64) -> bool {
    if high - low <= 2.0 * pad {
        let mid = low.midpoint(high);
        return feasible
            .iter()
            .any(|&[a, b]| low >= a - pad && high <= b + pad && mid >= a && mid <= b);
    }
    covers(feasible, [low + pad, high - pad])
}

fn cap(p: ProfilePoint) -> Meridian {
    Meridian::Disc {
        z: p.z,
        inner: 0.0,
        outer: p.r,
    }
}
