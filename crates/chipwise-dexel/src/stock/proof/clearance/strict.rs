//! Mixed orientations and heights. A single prior cylinder often cannot
//! enclose the whole height of a traverse. Search the history once, then
//! partition the query among locally relevant cutting interiors.

use super::*;
use crate::stock::proof::seam::Candidate;

struct Layer {
    cut: Candidate,
    bounds: Bounds,
    axis: usize,
}

/// A subset of incoming cutting layers. Dropping a layer can only lose
/// a certificate. The caller owns scratch accounting until the cover drops.
pub(super) struct Cover<'a>(Vec<Layer>, &'a Prefix);

impl<'a> Cover<'a> {
    pub(super) fn gather(
        stock: &'a Prefix,
        region: Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<Self, Stop> {
        let mut layers = Vec::new();
        // Retain representatives across the whole history on overflow.
        // In particular an older transverse cut may meet a later floor.
        let capacity = (budget.remaining().1 / size_of::<Layer>()).min(2048);
        if capacity < 2 {
            return Ok(Self(layers, stock));
        }
        let mut stride = 1usize;
        let mut index = 0usize;
        stock.search(region, budget, true, &mut |prior, budget| {
            if !prior.cutting {
                return Ok(false);
            }
            let chord = prior.chord()?;
            for &band in prior.profile.bands.iter() {
                budget.charge(1)?;
                if band.component != Component::Cutter {
                    continue;
                }
                let bounds = chord.bounds(band, 0.);
                if !bounds.intersects(region) || chord.excludes(band, region, 0.) {
                    continue;
                }
                if layers.len() == capacity {
                    budget.charge(capacity)?;
                    for i in 1..capacity.div_ceil(2) {
                        layers.swap(i, 2 * i);
                    }
                    layers.truncate(capacity.div_ceil(2));
                    stride = stride.saturating_mul(2);
                }
                let keep = index.is_multiple_of(stride);
                index += 1;
                if !keep {
                    continue;
                }
                if layers.is_empty() {
                    budget.reserve(capacity * size_of::<Layer>())?;
                    layers
                        .try_reserve_exact(capacity)
                        .map_err(|_| Stop::Unknown(Reason::Memory))?;
                }
                let axis = (0..3)
                    .max_by(|&i, &j| {
                        prior.from.axis[i]
                            .abs()
                            .total_cmp(&prior.from.axis[j].abs())
                    })
                    .unwrap();
                layers.push(Layer {
                    cut: Candidate { chord, band },
                    bounds,
                    axis,
                });
            }
            Ok(false)
        })?;
        Ok(Self(layers, stock))
    }

    /// Prove the whole intersection with the given closed region, including
    /// the requested gap. A miss requires the ordinary clearance check.
    pub(super) fn covers(
        &mut self,
        chord: Chord,
        band: Band,
        gap: f64,
        region: Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.column(chord, band, gap, region, budget, &mut |_, _| Ok(false))
    }

    /// Cover any part that is not independently accounted for by the
    /// caller's exact floor. Both checks concern the same closed cells.
    pub(super) fn column(
        &mut self,
        chord: Chord,
        band: Band,
        gap: f64,
        region: Bounds,
        budget: &mut Budget<'_>,
        authorized: &mut impl FnMut(Bounds, &mut Budget<'_>) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        let stock = self.1;
        let mut last: Option<Candidate> = None;
        partition(
            &mut self.0,
            Candidate { chord, band },
            gap,
            region,
            0,
            budget,
            &mut |cell, terminal, q| {
                if terminal {
                    // A thinned layer can still cover many adjacent
                    // leaves. Locate one in the full history and try it
                    // on the next cell, checking all corners again.
                    return stock.search(cell, q, true, &mut |prior, q| {
                        if !prior.cutting {
                            return Ok(false);
                        }
                        let chord = prior.chord()?;
                        for &band in prior.profile.bands.iter() {
                            q.charge(1)?;
                            if band.component == Component::Cutter && chord.contains(band, cell) {
                                last = Some(Candidate { chord, band });
                                return Ok(true);
                            }
                        }
                        Ok(false)
                    });
                }
                if let Some(c) = last {
                    q.charge(1)?;
                    if c.chord.contains(c.band, cell) {
                        return Ok(true);
                    }
                }
                Ok(authorized(cell, q)? || stock.classify_seed(cell, q)? == Class::Air)
            },
        )
    }
}

fn partition(
    layers: &mut [Layer],
    query: Candidate,
    gap: f64,
    region: Bounds,
    depth: u8,
    budget: &mut Budget<'_>,
    authorized: &mut impl FnMut(Bounds, bool, &mut Budget<'_>) -> Result<bool, Stop>,
) -> Result<bool, Stop> {
    budget.charge(1)?;
    if query.chord.excludes(query.band, region, gap) || authorized(region, false, budget)? {
        return Ok(true);
    }
    let width = sub(region.max, region.min);
    let k = (0..3)
        .max_by(|&a, &b| width[a].total_cmp(&width[b]))
        .unwrap();
    let mid = region.min[k].midpoint(region.max[k]);
    let mut split = mid;
    let mut distance = width[k] * 0.25;
    let mut remaining = layers.len();
    let mut i = 0;
    while i < remaining {
        budget.charge(1)?;
        let layer = &layers[i];
        let b = layer.bounds;
        if !b.intersects(region) {
            remaining -= 1;
            layers.swap(i, remaining);
            continue;
        }
        let cut = layer.cut;
        if (0..3).all(|j| b.min[j] <= region.min[j] && b.max[j] >= region.max[j])
            && cut.chord.contains(cut.band, region)
        {
            layers.swap(0, i);
            return Ok(true);
        }
        // Prefer a split just inside an earlier cap. This is only a
        // search heuristic. Recheck both closed children independently.
        if layer.axis == k {
            let pad = cut.chord.margin(cut.band) * 4.;
            for x in [b.min[k] + pad, b.max[k] - pad] {
                let d = (x - mid).abs();
                if d < distance {
                    distance = d;
                    split = x;
                }
            }
        }
        i += 1;
    }
    if remaining == 0 || depth >= 36 || split <= region.min[k] || split >= region.max[k] {
        return authorized(region, true, budget);
    }
    let mut a = region;
    let mut b = region;
    a.max[k] = split;
    b.min[k] = split;
    let same = &mut layers[..remaining];
    Ok(
        partition(same, query, gap, a, depth + 1, budget, authorized)?
            && partition(same, query, gap, b, depth + 1, budget, authorized)?,
    )
}

impl Travel<'_> {
    pub(super) fn mixed_cover(
        &self,
        region: Bounds,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        if self.stroke.cutting
            || self.band.component != Component::Cutter
            || !self.band.flat_cylinder()
        {
            return Ok(false);
        }
        let (work, bytes) = budget.remaining();
        let mut scratch = Budget::new(work / 2, bytes, budget.canceled);
        let result = Cover::gather(self.stock, region, &mut scratch)
            .and_then(|mut c| c.covers(self.chord, self.band, self.gap, region, &mut scratch));
        let stats = scratch.stats();
        budget.charge(stats.work)?;
        budget.reserve(stats.peak_bytes)?;
        budget.release(stats.peak_bytes);
        match result {
            Err(Stop::Unknown(_)) => Ok(false),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests;
