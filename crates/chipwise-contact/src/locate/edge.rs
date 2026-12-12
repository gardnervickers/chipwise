use chipwise_geom::Point3;

use super::ContactFeature;
use super::surface::{Curve, Patch, Peak, circle_half_chord, length, radial};
use super::triangle::circle_limits;

// X measures signed distance on the projected line from its closest
// point to the tool axis. The radius along the edge is hypot(X, offset).
pub(super) struct Edge {
    a: Point3,
    delta: Point3,
    x0: f64,
    span: f64,
    offset: f64,
    ids: [u32; 2],
    // The triangle's tie scale, see `surface::keep`.
    scale: f64,
}

impl Edge {
    pub(super) fn new(a: Point3, b: Point3, mut ids: [u32; 2], scale: f64) -> Self {
        ids.sort_unstable();
        // Solve from the lesser end, so the triangles sharing this edge,
        // which hold it in opposite directions, find bitwise the same
        // contact on it, also where the solve refines to a tolerance.
        let (a, b) = if b.to_array() < a.to_array() {
            (b, a)
        } else {
            (a, b)
        };
        let delta = b - a;
        let xy = radial(delta);
        let span = length(xy);
        let (x0, offset) = if span == 0.0 {
            (0.0, length(radial(a)))
        } else {
            let unit = xy / span;
            (radial(a).dot(unit), radial(a).perp_dot(unit).abs())
        };
        Self {
            a,
            delta,
            x0,
            span,
            offset,
            ids,
            scale,
        }
    }

    pub(super) fn min_radius(&self) -> f64 {
        self.radius(0.0_f64.max(self.x0).min(self.x0 + self.span))
    }

    fn radius(&self, x: f64) -> f64 {
        chipwise_trig::hypot(x, self.offset)
    }

    fn point(&self, x: f64) -> Point3 {
        self.a + self.delta * ((x - self.x0) / self.span).clamp(0.0, 1.0)
    }

    fn radius_in(&self, x: f64, patch: Patch) -> f64 {
        self.radius(x).clamp(patch.start.r, patch.end.r)
    }

    fn submit(&self, x: f64, patch: Patch, radius: f64, best: &mut Peak) {
        if x > self.x0 && x < self.x0 + self.span {
            patch.hit(
                self.point(x),
                radius,
                ContactFeature::Edge(self.ids),
                self.scale,
                best,
            );
        }
    }

    // Stationary point against a line in (r,z). The closest point on the
    // projected edge already divides the domain when that line has a cusp.
    fn cone_stationary(&self, dr: f64, dz: f64) -> Option<f64> {
        let ratio = (self.delta.z / dz) * (dr / self.span);
        (ratio.abs() < 1.0)
            .then(|| self.offset * ratio / ((1.0 - ratio.abs()) * (1.0 + ratio.abs())).sqrt())
    }

    pub(super) fn test(&self, patch: Patch, tolerance: f64, best: &mut Peak) -> Result<(), ()> {
        if self.span == 0.0 {
            // Radius is constant, including on the cylinder rim. The
            // higher vertex is sufficient.
            return Ok(());
        }
        let Some(outer) = circle_limits(patch.end.r, self.offset) else {
            return Ok(());
        };
        let low = self.x0.max(-outer);
        let high = (self.x0 + self.span).min(outer);
        if low > high {
            return Ok(());
        }
        // Splitting at zero makes projected radius monotone on both
        // intervals, including a line through the tool axis.
        let inner = circle_limits(patch.start.r, self.offset).unwrap_or(0.0);
        for (lo, hi) in [(low, high.min(-inner)), (low.max(inner), high)] {
            if lo > hi {
                continue;
            }
            for x in [lo, hi] {
                let r = if x.abs() == outer {
                    patch.end.r
                } else if inner > 0.0 && x.abs() == inner {
                    patch.start.r
                } else {
                    self.radius_in(x, patch)
                };
                self.submit(x, patch, r, best);
            }
            if lo == hi || patch.flat() {
                continue;
            }
            match patch.curve {
                Curve::Line => {
                    let dr = patch.end.r - patch.start.r;
                    let dz = patch.end.z - patch.start.z;
                    if let Some(x) = self.cone_stationary(dr, dz)
                        && x > lo
                        && x < hi
                    {
                        self.submit(x, patch, self.radius_in(x, patch), best);
                    }
                }
                Curve::Circle {
                    cr: 0.0,
                    radius,
                    axial_sign: -1.0,
                    ..
                } => {
                    // The plane of the edge cuts the sphere in a circle.
                    // The stationary point follows from the slope of
                    // the edge in that plane.
                    if let Some(chord) = circle_limits(radius, self.offset) {
                        let x =
                            chord * (self.delta.z / chipwise_trig::hypot(self.span, self.delta.z));
                        if x > lo && x < hi {
                            self.submit(x, patch, self.radius_in(x, patch), best);
                        }
                    }
                }
                Curve::Circle {
                    axial_sign: -1.0,
                    cr,
                    radius,
                    ..
                } => {
                    self.convex_arc(lo, hi, patch, (cr, radius), tolerance, best)?;
                }
                Curve::Circle { .. } => {
                    self.sample_arc(lo, hi, patch, tolerance, best)?;
                }
            }
        }
        Ok(())
    }

    fn upper_bound(&self, lo: f64, hi: f64, patch: Patch) -> f64 {
        let mesh_z = self.point(lo).z.max(self.point(hi).z);
        let profile_z = patch.height(self.radius_in(lo, patch).min(self.radius_in(hi, patch)));
        mesh_z - profile_z
    }

    fn convex_arc(
        &self,
        mut lo: f64,
        mut hi: f64,
        patch: Patch,
        (center, radius): (f64, f64),
        tolerance: f64,
        best: &mut Peak,
    ) -> Result<(), ()> {
        // An increasing convex radial height composed with hypot is
        // convex, so the edge-to-tool height difference is concave.
        // Compare its derivative to zero without dividing by a vanishing
        // chord at the torus rim.
        let side_sign = if lo < 0.0 { -1.0 } else { 1.0 };
        let rising = |x: f64| {
            let r = self.radius_in(x, patch);
            let dr = (r - center).max(0.0);
            let chord = circle_half_chord(radius, dr);
            let radial_slope = if r == 0.0 { side_sign } else { x / r };
            let scale = self.span.max(self.delta.z.abs());
            self.delta.z / scale * chord > self.span / scale * dr * radial_slope
        };
        if !rising(lo) || rising(hi) {
            return Ok(());
        }
        while best
            .top()
            .is_none_or(|hit| self.upper_bound(lo, hi, patch) > hit.t + tolerance.min(1e-10))
        {
            let mid = lo.midpoint(hi);
            if mid == lo || mid == hi {
                return certify(best, self.upper_bound(lo, hi, patch), tolerance);
            }
            self.submit(mid, patch, self.radius_in(mid, patch), best);
            if rising(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(())
    }

    fn sample_arc(
        &self,
        lo: f64,
        hi: f64,
        patch: Patch,
        tolerance: f64,
        best: &mut Peak,
    ) -> Result<(), ()> {
        // The concave radial height of an inner circle branch lies above
        // its secant. Maximizing against that secant (a cone) gives a tight
        // upper bound when mesh and profile slopes nearly cancel.
        let r0 = self.radius_in(lo, patch);
        let r1 = self.radius_in(hi, patch);
        let z0 = patch.height(r0);
        let z1 = patch.height(r1);
        let a = self.point(lo).z;
        let b = self.point(hi).z;
        let mut upper = (a - z0).max(b - z1);
        if let Some(x) = self.cone_stationary(r1 - r0, z1 - z0)
            && x > lo
            && x < hi
            && z0 != z1
            && r0 != r1
        {
            let fraction = (self.radius_in(x, patch) - r0) / (r1 - r0);
            upper = upper.max(self.point(x).z - (z0 + (z1 - z0) * fraction));
        }
        if certify(best, upper, tolerance.min(1e-10)).is_ok() {
            return Ok(());
        }
        let mid = lo.midpoint(hi);
        if mid == lo || mid == hi {
            return certify(best, upper, tolerance);
        }
        self.submit(mid, patch, self.radius_in(mid, patch), best);
        self.sample_arc(lo, mid, patch, tolerance, best)?;
        self.sample_arc(mid, hi, patch, tolerance, best)
    }
}

fn certify(best: &Peak, upper: f64, tolerance: f64) -> Result<(), ()> {
    if best.top().is_some_and(|hit| upper <= hit.t + tolerance) {
        Ok(())
    } else {
        Err(())
    }
}
