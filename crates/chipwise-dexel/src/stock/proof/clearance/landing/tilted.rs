//! Strict axial intervals for a tilted travel. Work with the original
//! direction in the comparisons. The transverse proof projects every
//! closed box in the actual part frame, including the requested gap.

use super::*;
use crate::stock::seed::interval::{I, domain, dot, squared};

impl Floor<'_> {
    pub(super) fn enclose_tilted(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let mut swaths = Vec::new();
        let axis = self.stroke.from.axis;
        let n = axis.map(I::exact);
        let n2 = squared(n);
        let length = I(n2.0.sqrt().next_down(), n2.1.sqrt().next_up());
        let tip = |p: Point| dot(p.map(I::exact), n);
        let low = tip(self.stroke.from.tip).0.min(tip(self.stroke.end).0);
        let margin = I::exact(self.bottom.margin(self.band)) + I::exact(self.gap);
        let bottom = I::exact(low) - margin * length;
        let high = self
            .stock
            .height_bound([I::exact(0.); 3], n, domain(region));
        self.stock
            .search(region, budget, true, &mut |prior, budget| {
                if !prior.cutting || prior.from.axis != axis {
                    return Ok(false);
                }
                let (a, b) = (prior.from.tip, prior.end);
                let lo = tip(a);
                let hi = tip(b);
                let chord = prior.chord()?;
                for &band in prior.profile.bands.iter() {
                    budget.charge(1)?;
                    if band.component != Component::Cutter || !band.flat_cylinder() {
                        continue;
                    }
                    let pad = I::exact(chord.margin(band));
                    // The whole possible axial range lies strictly in this
                    // eroded cylinder at every previous motion parameter.
                    if (I::exact(lo.1.max(hi.1)) + pad * length).1 < bottom.0
                        && (I::exact(lo.0.min(hi.0)) + (I::exact(band.high) - pad) * length).0
                            > high
                    {
                        let radius = (I::exact(band.radius) - pad - I::exact(self.bottom.pad)).0;
                        self.push(&mut swaths, a, b, radius, budget)?;
                    }
                }
                Ok(false)
            })?;
        Ok(!swaths.is_empty() && self.cover(region, 0, &mut swaths, None, budget)?)
    }
}

impl Travel<'_> {
    /// A strict landing needs *every* point of the lower closed disc
    /// inside air. A point inside the seed and on the unproved cap of
    /// every nearby cut cannot be covered by subdivision. A union of
    /// eroded cylinders also misses it. Report unresolved, never infer a
    /// collision or motion permission from that fact.
    ///
    /// Only use this after the caller's separate floor and retrace
    /// permissions. All other orientations or ambiguous prior strokes
    /// leave the ordinary proof intact.
    pub(in crate::stock::proof::clearance) fn unresolved_cap(
        &self,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let s = self.stroke;
        if s.cutting
            || self.gap != 0.
            || self.band.component != Component::Cutter
            || !self.band.flat_cylinder()
            || !exact(s)
            || !matches!(Plane::new(s.from.axis), Plane::Oblique(_))
        {
            return Ok(false);
        }
        let axis = s.from.axis;
        let delta = sub(s.end, s.from.tip);
        if chipwise_geom::array::dot(delta, axis) >= 0.
            || chipwise_geom::array::norm(cross(delta, axis)) > self.chord.pad
        {
            return Ok(false);
        }
        let point = Bounds::point(s.end);
        if self.stock.seed.classify(point, budget)? != Class::Solid {
            return Ok(false);
        }
        let mut cap = false;
        let possible = self
            .stock
            .search(point, budget, true, &mut |prior, budget| {
                if !prior.cutting {
                    return Ok(false);
                }
                let chord = prior.chord()?;
                for &b in prior.profile.bands.iter() {
                    budget.charge(1)?;
                    if b.component != Component::Cutter || chord.excludes(b, point, 0.) {
                        continue;
                    }
                    if !b.flat_cylinder() || prior.from.axis != axis {
                        return Ok(true);
                    }
                    // The axial offset from a linear stroke is affine in its
                    // parameter. Its upper bound must exceed the inner
                    // arithmetic reserve at some parameter to certify air.
                    // Use only a quarter of that reserve for this exclusion.
                    let h = |p: Point| chipwise_geom::array::dot(sub(s.end, p), axis);
                    if h(prior.from.tip).max(h(prior.end)) >= 0.25 * chord.pad {
                        return Ok(true);
                    }
                    cap = true;
                }
                Ok(false)
            })?;
        Ok(cap && !possible)
    }
}
