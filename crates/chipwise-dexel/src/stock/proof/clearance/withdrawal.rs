//! Direct containment of a rising, possibly non-axial fed withdrawal.
//! A part-frame chord made by adding a multiple of the spindle direction
//! to a cutting point need not be parallel to that direction. Use the
//! actual chord throughout. No rounding or near-axis permission.

use super::retrace::{between, exact, height_cmp};
use super::*;
use crate::stock::seed::interval::{I, V, cross, domain, dot, minus, squared};

impl Prefix {
    /// Test the actual rising segment of an explicitly authorized straight
    /// fed withdrawal. Like [Self::landing], no fresh cutter interior, not
    /// positive separation. Not for rapids, positive cutter margins, or
    /// independently rounded future moves. Always recheck decoded motion.
    pub fn withdrawal(
        &self,
        stroke: &Stroke,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(stroke.profile.bands.len() + 1)?;
        let chord = stroke.chord()?;
        if ![policy.cutter_gap, policy.body_gap]
            .into_iter()
            .all(|x| (0.0..=1e12).contains(&x))
        {
            return Err(Stop::Invalid);
        }
        if stroke.cutting
            || policy.cutter_gap != 0.
            || !exact(stroke)
            || stroke.axial_withdrawal(false)
        {
            return Ok(false);
        }
        let mut cutting = stroke
            .profile
            .bands
            .iter()
            .filter(|b| b.component == Component::Cutter);
        let Some(&band) = cutting.next() else {
            return Ok(false);
        };
        if cutting.next().is_some() || !band.flat_cylinder() {
            return Ok(false);
        }
        let q = stroke.from.tip;
        let origin = q.map(I::exact);
        let axis = stroke.from.axis.map(I::exact);
        let u = minus(stroke.end.map(I::exact), origin);
        let rise = dot(u, axis);
        if rise.0 <= 0. {
            return Ok(false);
        }
        let Some(region) = chord.bounds(band, 0.).intersection(self.bounds()) else {
            return Ok(false);
        };
        let zone = domain(region);
        let height = self.height_bound(origin, axis, zone);
        let top = I::exact(band.high) * I::exact(squared(axis).0.sqrt().next_down());
        let mut anchored = false;
        let matched = self.search(Bounds::point(q), budget, true, &mut |prior, budget| {
            if !prior.cutting
                || !exact(prior)
                || prior.from.axis != stroke.from.axis
                || prior.profile.digest != stroke.profile.digest
                || !between(q, prior.from.tip, prior.end)
            {
                return Ok(false);
            }
            budget.charge(prior.profile.bands.len())?;
            if prior.profile.bands != stroke.profile.bands {
                return Ok(false);
            }
            anchored = true;
            if height < top.0 && self.departing(stroke, axis, origin, zone, budget)? {
                return Ok(true);
            }
            for p in [prior.from.tip, prior.end] {
                if p == q {
                    continue;
                }
                let d = minus(p.map(I::exact), origin);
                // This step only proposes a fraction of the real prior
                // segment. All inequalities below use outward bounds.
                let step = (band.radius / squared(d).1.sqrt()).clamp(0., 1.) / 8.;
                let v = d.map(|x| x * I::exact(step));
                let advance = dot(v, axis);
                if rise.0 <= advance.1 || height >= (top + I::exact(advance.0.min(0.))).0 {
                    continue;
                }
                // At t in [0,1] compare the query pose q+t*u with prior
                // cutting pose q+t*v. The axial bounds above put every
                // possible seed intersection inside the prior open height.
                // With P(x)=x cross axis, the difference of squared radii
                // at material point x (prior minus query) is
                // t * (2 * (x-q)·[axis cross P(u-v)]
                //      + t * (|P(v)|² - |P(u)|²)).
                // Bound the coefficient of t, never divide by t. At t=0
                // the poses coincide exactly, even at an oblique index.
                let w = cross(axis, cross(minus(u, v), axis));
                let penalty = (squared(cross(v, axis)) - squared(cross(u, axis)))
                    .1
                    .max(0.);
                // Add a nonnegative multiple of (x-q)·axis, since every
                // possible point under consideration is above the floor.
                let length = squared(w).1.sqrt();
                for multiplier in [0., 0.5, 1., 2., 4.] {
                    budget.charge(1)?;
                    let dir =
                        std::array::from_fn(|i| w[i] + axis[i] * I::exact(length * multiplier));
                    let support = I::exact(self.height_bound(origin, dir, zone));
                    if (support + support + I::exact(penalty)).1 < 0. {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })?;
        if !matched {
            if !anchored {
                return Ok(false);
            }
            let lift = Travel {
                stock: self,
                stroke,
                chord,
                band,
                gap: 0.,
            };
            if !lift.swaths(region, 0, budget)? {
                return Ok(false);
            }
        }
        self.body_clear(stroke, chord, policy.body_gap, budget)
    }

    /// In a planar tilt, the sign of the tiny displacement normal to
    /// the spindle may be lost in ordinary subtraction. Recover the
    /// side exactly. When the seed above the floor is entirely on the
    /// opposite side, its distance to the moving axis can only grow.
    fn departing(
        &self,
        stroke: &Stroke,
        axis: V,
        origin: V,
        zone: V,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let n = stroke.from.axis;
        let q = stroke.from.tip;
        let Some(i) = (0..3).find(|&i| n[i] == 0. && q[i] == stroke.end[i]) else {
            return Ok(false);
        };
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let mut normal = [0.; 3];
        normal[j] = n[k];
        normal[k] = -n[j];
        match height_cmp(stroke.end, q, normal) {
            std::cmp::Ordering::Equal => return Ok(false),
            std::cmp::Ordering::Less => normal = normal.map(|x| -x),
            std::cmp::Ordering::Greater => (),
        }
        for multiplier in [0., 0.5, 1., 2., 4.] {
            budget.charge(1)?;
            let dir = std::array::from_fn(|k| I::exact(normal[k]) + axis[k] * I::exact(multiplier));
            if self.height_bound(origin, dir, zone) < 0. {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Bound (x-origin)·dir over the seed inside the closed travel box.
    /// The seed supplies an independent bound at a *single* direction,
    /// so charge the interval's entire residual against the box.
    pub(super) fn height_bound(&self, origin: V, dir: V, zone: V) -> f64 {
        let local = minus(zone, origin);
        let bound = dot(local, dir).1;
        let mid = dir.map(|x| x.0.midpoint(x.1));
        let Some(h) = self.seed.support(mid).filter(|x| x.is_finite()) else {
            return bound;
        };
        let v = mid.map(I::exact);
        bound.min((I::exact(h) - dot(origin, v) + dot(local, minus(dir, v))).1)
    }
}

impl Travel<'_> {
    /// A terminal projection can be surrounded by earlier, deeper
    /// swaths. For each part of the swept region prove either strict air
    /// or complete coverage inside an earlier cutting cylinder whose
    /// floor is no higher than the start. At positive parameters the tip
    /// is strictly above that floor. The start pose was matched separately.
    fn swaths(&self, region: Bounds, depth: u8, budget: &mut Budget<'_>) -> Result<bool, Stop> {
        budget.charge(1)?;
        if self.chord.excludes(self.band, region, 0.)
            || self.stock.classify(region, budget)? == Class::Air
        {
            return Ok(true);
        }
        let axis = self.stroke.from.axis;
        let n = axis.map(I::exact);
        let zone = domain(region);
        let top = (I::exact(self.band.high) * I::exact(squared(n).0.sqrt().next_down())).0;
        let limit = (I::exact(self.band.radius) * I::exact(self.band.radius) * squared(n)).0;
        let q = self.stroke.from.tip;
        // Away from a tangential exit only one side of the moving
        // cylinder can escape the matched terminal pose. Combine that
        // half-space with the other swaths on each closed subregion.
        if depth > 0
            && self.stock.height_bound(q.map(I::exact), n, zone) < top
            && self
                .stock
                .departing(self.stroke, n, q.map(I::exact), zone, budget)?
        {
            return Ok(true);
        }
        let covered = self
            .stock
            .search(region, budget, true, &mut |prior, budget| {
                if !prior.cutting
                    || !exact(prior)
                    || prior.from.axis != axis
                    || prior.profile.digest != self.stroke.profile.digest
                {
                    return Ok(false);
                }
                budget.charge(prior.profile.bands.len())?;
                if prior.profile.bands != self.stroke.profile.bands {
                    return Ok(false);
                }
                for p in [prior.from.tip, prior.end] {
                    budget.charge(1)?;
                    if height_cmp(p, q, axis).is_gt() {
                        continue;
                    }
                    let origin = p.map(I::exact);
                    let v = minus(zone, origin);
                    if squared(cross(v, n)).1 < limit
                        && self.stock.height_bound(origin, n, zone) < top
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            })?;
        if covered {
            return Ok(true);
        }
        let Some((a, b)) = bisect(region).filter(|_| depth < 24) else {
            return Ok(false);
        };
        Ok(self.swaths(a, depth + 1, budget)? && self.swaths(b, depth + 1, budget)?)
    }
}
