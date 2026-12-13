//! Cover the permitted stock with one or more flank sweeps.
//! All distances below are horizontal. Work in top displacement H*q so
//! that both the slope spacing and the allowance are measured in mm.
use super::{Cut, Limits, MAX_CUTS, Mode, Refusal, Vertex, count, schedule};
use chipwise_cutter::{Cutter, CutterShape};

/// One straight foot with piecewise linear inward draft along chart X.
/// The wall at station x and height z lies at foot.y - q(x)*(z-foot.z).
/// Supply the full span of the blank, including both end stations.
#[derive(Debug, Clone, Copy)]
pub struct RuledWall<'a> {
    /// Chart (Z,Y) of the straight foot, in mm.
    pub foot: (f64, f64),
    /// Upper chart Z of the wall.
    pub top: f64,
    /// Increasing (X, inward draft q) stations. Draft is nonnegative.
    pub stations: &'a [(f64, f64)],
}

/// How to clear extra width before the last flank sweep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthSplit {
    /// Repeat the final path with constant outward offsets.
    Parallel,
    /// Use progressively steeper fixed inclinations before the final sweep.
    Fixed,
}

/// Tool inclinations for a ruled strip. Chord limits in mm apply to
/// the proposed tip interpolation only. Budget separately for motion
/// resolution, rotary interpolation, surface approximation and posting.
#[derive(Clone, Copy, Debug)]
pub enum RuledMode {
    /// Hold the chart normal and step up the remaining wall.
    Levels,
    /// Take full upright steps until the minimum tilt clearance is met, then use
    /// fixed inclinations on the remaining draft.
    StepThenFixed,
    /// Take full upright steps until the minimum tilt clearance is met, then follow
    /// the remaining draft with a moving inclination.
    StepThenFollow {
        /// Maximum tip chord deviation in mm.
        chord: f64,
        /// Traversals preceding the final sweep.
        split: WidthSplit,
    },
    /// Share coverage between passes at constant inclination.
    Fixed,
    /// Follow the local draft with an adjacent-section reserve.
    Follow {
        /// Maximum tip chord deviation in mm.
        chord: f64,
        /// Traversals preceding the final sweep.
        split: WidthSplit,
    },
    /// Use the stock band to reduce the range of inclinations.
    Fit {
        /// Maximum tip chord deviation in mm.
        chord: f64,
        /// Traversals preceding the final sweep.
        split: WidthSplit,
    },
}

#[derive(Clone, Copy)]
enum Tilt {
    Hold(f64),
    Follow,
    Fit { base: f64, band: f64 },
}

pub(super) struct Stroke {
    pub start: Cut,
    // (station, contact) vertices on the foot plane. Extend the endpoint
    // settings unchanged out to the off-stock turns.
    pub path: Vec<(f64, Cut)>,
}

impl From<Cut> for Stroke {
    fn from(start: Cut) -> Self {
        Self {
            start,
            path: Vec::new(),
        }
    }
}

// At distance x the draft displacement can grow by at most g*x
// plus the integrated variation above rate g. Subtract the circular
// setback and maximize over x to get the last term below. Minimize
// the resulting convex bound in g. Between facet rates its derivative
// is R*g/hypot(1,g) minus the span of the faster facets.
fn interference(k: &[Vertex], h: f64, radius: f64) -> f64 {
    let mut facets: Vec<_> = k
        .windows(2)
        .map(|p| {
            let dx = p[1].0 - p[0].0;
            let dy = h * (p[1].1 - p[0].1).abs();
            (dy / dx, dx, dy)
        })
        .collect();
    facets.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut span = 0.;
    let mut g = 0.;
    for &(rate, dx, _) in &facets {
        if rate <= g {
            break;
        }
        span += dx;
        if span >= radius {
            g = rate;
            break;
        }
        let f = span / radius;
        g = f / ((1. - f) * (1. + f)).sqrt();
        if g >= rate {
            g = rate;
            break;
        }
    }
    let extra = facets
        .iter()
        .map(|&(_, dx, dy)| (dy - g * dx).max(0.))
        .sum::<f64>();
    extra + radius * g * (g / (chipwise_trig::hypot(g, 1.) + 1.))
}

impl RuledWall<'_> {
    /// Conservative vertical lift for tilted strokes with this flute length.
    /// Reserve `margin` at the floor and at the top of the inclined cutting
    /// edge. Upright strokes still touch the floor and need full wall reach.
    /// Pass the result as the tilt clearance when planning and indexing.
    /// The planner can refuse if the lift would leave too much stock.
    /// This estimate treats the flute as a cylinder and cannot clear a holder.
    pub fn clearance_for_reach(&self, flute_length: f64, margin: f64) -> Result<f64, Refusal> {
        if !flute_length.is_finite() || flute_length <= 0. || !margin.is_finite() || margin < 0. {
            return Err(Refusal::Limits);
        }
        let h = self.top - self.foot.0;
        if !h.is_finite()
            || h <= 0.
            || self.stations.len() < 2
            || self
                .stations
                .iter()
                .any(|&(x, q)| !x.is_finite() || !q.is_finite() || q < 0.)
            || self.stations.windows(2).any(|w| w[0].0 >= w[1].0)
        {
            return Err(Refusal::Profile);
        }
        if flute_length < h {
            return Err(Refusal::Flute);
        }
        // All tilted proposals stay within the largest station draft.
        let draft = self.stations.iter().map(|p| p.1).fold(0., f64::max);
        let lift = (h - flute_length / chipwise_trig::hypot(draft, 1.)).max(0.) + margin;
        if lift >= h {
            return Err(Refusal::Residual);
        }
        Ok(lift)
    }

    /// Slopes for one operation per inclination, in outside-in order.
    /// Reject strokes whose actual inclination varies, including a requested
    /// sweep only if it really turns. Use the same limits, mode and clearance
    /// as the pattern and recheck each group against resolved stock and tool.
    pub fn index_slopes(
        &self,
        outer: f64,
        cutter: &Cutter,
        limits: Limits,
        mode: RuledMode,
        tilt_clearance: f64,
    ) -> Result<Vec<f64>, Refusal> {
        // Contact tolerance can subdivide an affine segment but cannot
        // make its slope constant. Keep all station and kink endpoints.
        let strokes =
            self.plan_above_floor(outer, cutter, limits, mode, f64::MAX, tilt_clearance)?;
        let mut slopes = Vec::with_capacity(strokes.len());
        for stroke in strokes {
            let slope = stroke.start.slope;
            if stroke.path.iter().any(|(_, cut)| cut.slope != slope) {
                return Err(Refusal::ChangingAxis);
            }
            slopes.push(slope);
        }
        slopes.dedup();
        Ok(slopes)
    }

    #[cfg(test)]
    fn strokes(&self, outer: f64, cutter: &Cutter, limits: Limits) -> Result<Vec<Stroke>, Refusal> {
        self.plan(outer, cutter, limits, RuledMode::Fixed, f64::INFINITY)
    }

    #[cfg(test)]
    fn plan(
        &self,
        outer: f64,
        cutter: &Cutter,
        limits: Limits,
        mode: RuledMode,
        contact: f64,
    ) -> Result<Vec<Stroke>, Refusal> {
        self.plan_above_floor(outer, cutter, limits, mode, contact, 0.)
    }

    pub(super) fn plan_above_floor(
        &self,
        outer: f64,
        cutter: &Cutter,
        limits: Limits,
        mode: RuledMode,
        contact: f64,
        clearance: f64,
    ) -> Result<Vec<Stroke>, Refusal> {
        if !clearance.is_finite() || clearance < 0. {
            return Err(Refusal::Limits);
        }
        let moving = match mode {
            RuledMode::Fixed | RuledMode::Levels | RuledMode::StepThenFixed => None,
            RuledMode::Follow { chord, split }
            | RuledMode::StepThenFollow { chord, split }
            | RuledMode::Fit { chord, split } => {
                if !chord.is_finite() || chord <= 0. || !contact.is_finite() || contact < 0. {
                    return Err(Refusal::Limits);
                }
                Some((chord.min(contact), split))
            }
        };
        let (floor, foot) = self.foot;
        let h = self.top - floor;
        let k = self.stations;
        if k.len() < 2
            || k.iter()
                .any(|&(x, q)| !x.is_finite() || q < 0. || !(h * q).is_finite())
            || k.windows(2)
                .any(|p| p[1].0 <= p[0].0 || !(p[1].0 - p[0].0).is_finite())
        {
            return Err(Refusal::Profile);
        }
        if k.len() > 2 * MAX_CUTS {
            return Err(Refusal::Resolution);
        }
        // Leave arithmetic headroom inside the caller's interval. Large
        // station origins can lose a kink even when the Y offset fits.
        // This does not reserve downstream posting or replay tolerances.
        let scale = k.iter().map(|&(x, q)| x.abs().max(h * q)).fold(
            foot.abs().max(floor.abs()).max(self.top.abs()).max(1.),
            f64::max,
        );
        let rate = k
            .windows(2)
            .map(|p| h * (p[1].1 - p[0].1).abs() / (p[1].0 - p[0].0))
            .fold(0., f64::max);
        let margin = 64. * f64::EPSILON * scale * (1. + rate);
        if limits.leave_max > limits.leave_min && 2. * margin >= limits.leave_max - limits.leave_min
        {
            return Err(Refusal::Resolution);
        }
        if limits.leave_min < 0. {
            return Err(Refusal::Limits);
        }
        let limits = Limits {
            leave_min: limits.leave_min + margin,
            leave_max: limits.leave_max - margin,
            ..limits
        };
        // Share the floor coverage, allowance, tool and width checks with
        // a vertical extrusion of this foot.
        let floor_cuts = schedule(
            &[self.foot, (self.top, foot)],
            outer,
            cutter,
            limits,
            Mode::Levels,
        )?;
        let mut strokes: Vec<_> = floor_cuts.into_iter().map(Stroke::from).collect();
        let CutterShape::Flat { diameter } = cutter.shape() else {
            return Err(Refusal::Tool);
        };
        // Check the opposite end of the ordinate range too. At large
        // offsets a representable allowance at the foot can disappear at
        // the head of the wall.
        for &(_, q) in k {
            let y = foot - h * q;
            let inner = y + limits.leave_min;
            let outer = y + limits.leave_max;
            if !outer.is_finite() || outer <= inner || (limits.leave_min > 0. && inner <= y) {
                return Err(Refusal::Resolution);
            }
        }
        let band = limits.leave_max - limits.leave_min;
        let peak = k.iter().map(|p| h * p.1).fold(0., f64::max);
        if peak <= band {
            return Ok(strokes);
        }
        let staged = matches!(
            mode,
            RuledMode::StepThenFixed | RuledMode::StepThenFollow { .. }
        ) && clearance > 0.;
        let mut pivot = floor + clearance;
        if staged && (!pivot.is_finite() || pivot <= floor) {
            return Err(Refusal::Resolution);
        }
        let d = interference(k, h, diameter / 2.);
        if !d.is_finite() || d >= band {
            return Err(Refusal::Residual);
        }
        let mut remaining = 2 * (MAX_CUTS - strokes.len());
        if staged || matches!(mode, RuledMode::Levels) {
            // At height fraction f each neighboring section differs by f
            // times its top displacement. The disc sag is unchanged, so
            // f*D bounds its interference. Over the next interval the
            // allowance grows by at most peak*delta_f. Take the largest
            // step satisfying both constraints. There is no tilted edge.
            // Clearance is a minimum. Keep the entire last step, avoiding
            // a thin remnant pass just below the start of the tilted cuts.
            let mut f = 0.;
            loop {
                let next = f + limits.width.min(band - f * d) / peak;
                if next >= 1. {
                    return Ok(strokes);
                }
                let z = floor + next * h;
                if !(next > f && z > strokes.last().unwrap().start.z && z < self.top)
                    || remaining < k.len() + 2
                {
                    return Err(Refusal::Resolution);
                }
                remaining -= k.len() + 2;
                let path: Vec<_> = k
                    .iter()
                    .map(|&(x, q)| {
                        (
                            x,
                            Cut {
                                z,
                                y: foot + limits.leave_min + next * (d - h * q),
                                slope: 0.,
                            },
                        )
                    })
                    .collect();
                strokes.push(Stroke {
                    start: path[0].1,
                    path,
                });
                if staged && z >= pivot {
                    pivot = z;
                    break;
                }
                f = next;
            }
        }
        // A staged pivot already has an upright sweep at the local edge
        // foot - shift*q(x) + leave_min + f*D. Continue from that sweep.
        // At any higher level t the neighbor reserve is f*D + t*(1-f)*D
        // with t measured as a fraction of the remaining height.
        let shift = if staged { pivot - floor } else { 0. };
        let spent = (shift / h) * d;
        let band = if staged {
            band - spent
        } else if clearance > 0. {
            let peak_draft = k.iter().map(|p| p.1).fold(0., f64::max);
            let tighter = super::lifted_limits(limits, floor, self.top, clearance, peak_draft)?;
            tighter.leave_max - tighter.leave_min
        } else {
            band
        };
        let push = |strokes: &mut Vec<Stroke>, mut path: Vec<(f64, Cut)>| {
            for (_, cut) in &mut path {
                cut.z = pivot;
            }
            strokes.push(Stroke {
                start: path[0].1,
                path,
            });
        };
        let h = if staged { self.top - pivot } else { h };
        let peak = k.iter().map(|p| h * p.1).fold(0., f64::max);
        if peak <= band {
            return Ok(strokes);
        }
        let low = k.iter().map(|p| h * p.1).fold(peak, f64::min);
        let d = d - spent;
        if d >= band {
            return Err(Refusal::Residual);
        }
        let last = peak - band;
        // The low end of the tilted edge starts at the shifted pivot.
        // Use the actual remaining height, including chart-origin rounding.
        let reach = |drop: f64| (self.top - pivot) * chipwise_trig::hypot(drop / h, 1.);
        if reach(last) > cutter.flute_length() {
            return Err(Refusal::Flute);
        }
        // The upright floor and the first support cover the low end.
        // Minimize u*(u-D)/(u-B) over drafts u>B, u in [low,peak].
        let critical = band + band.sqrt() * (band - d).sqrt();
        let u = critical.clamp(low, peak);
        if u <= band {
            return Err(Refusal::Resolution);
        }
        let first = last.min(u * ((u - d) / (u - band)));
        let origin = (foot + limits.leave_min + spent, shift, h);
        if let Some((chord, split)) = moving {
            let follow = matches!(
                mode,
                RuledMode::Follow { .. } | RuledMode::StepThenFollow { .. }
            );
            let tilt = if follow { peak } else { last };
            if reach(tilt) > cutter.flute_length() {
                return Err(Refusal::Flute);
            }
            // Follow already has D of offset at the steepest station.
            let travel = if follow { peak - d } else { last };
            let n = count(travel, limits.width)?;
            // Second derivative norm of R*(1,t)/hypot(1,t) is bounded
            // by 2R. Linear interpolation error <= R*delta_t²/4.
            let step = 2. * (chord / (diameter / 2.)).sqrt();
            let rule = if follow {
                Tilt::Follow
            } else {
                Tilt::Fit { base: first, band }
            };
            let path = self.trace(origin, d, rule, step, remaining)?;
            remaining -= path.len() + 2;
            for i in 1..n {
                let pass = match split {
                    WidthSplit::Parallel => {
                        if path.len() + 2 > remaining {
                            return Err(Refusal::Resolution);
                        }
                        let offset = travel * ((n - i) as f64 / n as f64);
                        let mut pass = path.clone();
                        for (_, cut) in &mut pass {
                            cut.y += offset;
                            if !cut.y.is_finite() {
                                return Err(Refusal::Resolution);
                            }
                        }
                        pass
                    }
                    WidthSplit::Fixed => {
                        // Earlier fixed tilts form a grid. At each station
                        // the final sweep need only advance from the closest
                        // lower grid line, even if later tilts are shallower
                        // in the lower part of this particular section.
                        let drop = travel * (i as f64 / n as f64);
                        self.trace(origin, d, Tilt::Hold(drop), 0., remaining)?
                    }
                };
                remaining -= pass.len() + 2;
                push(&mut strokes, pass);
            }
            push(&mut strokes, path);
            return Ok(strokes);
        }
        // Adjacent supports a,b bound the intermediate residual by
        // (b-a+D)^2/(4*(b-a)) when a+B < u <= b+B and u < b+D.
        // At u >= b+D the upper support alone suffices.
        let gap = (band.sqrt() + (band - d).sqrt()).powi(2).min(limits.width);
        let prefix = count(first, limits.width)?;
        let tail = count(last - first, gap)?;
        for drop in (1..=prefix)
            .map(|i| first * (i as f64 / prefix as f64))
            .chain((1..=tail).map(|i| first + (last - first) * (i as f64 / tail as f64)))
        {
            let path = self.trace(origin, d, Tilt::Hold(drop), 0., remaining)?;
            remaining -= path.len() + 2;
            push(&mut strokes, path);
        }
        Ok(strokes)
    }

    // For a fitted contact, the tilt displacement is max(base,u-band).
    // The intercept is max(0,tilt+D-u). Split at both changes of slope so
    // each piece has a linear intercept and draft. A fixed tilt has no
    // second breakpoint, and following the ruling has neither.
    fn trace(
        &self,
        origin: (f64, f64, f64),
        d: f64,
        rule: Tilt,
        step: f64,
        budget: usize,
    ) -> Result<Vec<(f64, Cut)>, Refusal> {
        let floor = self.foot.0;
        let (origin, shift, h) = origin;
        let k = self.stations;
        if k.len() + 2 > budget {
            return Err(Refusal::Resolution);
        }
        let contact = |u: f64| {
            let tilt = match rule {
                Tilt::Follow => u,
                Tilt::Hold(drop) => drop,
                Tilt::Fit { base, band } => base.max(u - band),
            };
            Cut {
                z: floor,
                y: origin - shift * (u / h) + ((tilt - u) + d).max(0.),
                slope: -tilt / h,
            }
        };
        let mut path = vec![(k[0].0, contact(k[0].1 * h))];
        for pair in k.windows(2) {
            let ((x, q), (y, r)) = (pair[0], pair[1]);
            let (a, b) = (h * q, h * r);
            let mut ends = [(y, b); 3];
            let mut len = 0;
            let breaks = match rule {
                Tilt::Follow => [None, None],
                Tilt::Hold(drop) => [Some(drop + d), None],
                Tilt::Fit { base, band } => [Some(base + d), Some(base + band)],
            };
            for u in breaks.into_iter().flatten() {
                if a.min(b) < u && u < a.max(b) {
                    let mid = x + (y - x) * ((u - a) / (b - a));
                    if !(x < mid && mid < y) {
                        return Err(Refusal::Resolution);
                    }
                    ends[len] = (mid, u);
                    len += 1;
                }
            }
            if a > b {
                ends[..len].reverse()
            }
            for &(end, u) in &ends[..=len] {
                let (start, from) = *path.last().unwrap();
                let to = contact(u);
                let delta = (to.slope - from.slope).abs();
                let n = if delta == 0. { 1 } else { count(delta, step)? };
                if n + path.len() + 2 > budget {
                    return Err(Refusal::Resolution);
                }
                for i in 1..n {
                    let f = i as f64 / n as f64;
                    path.push((
                        start + f * (end - start),
                        Cut {
                            z: floor,
                            y: from.y + f * (to.y - from.y),
                            slope: from.slope + f * (to.slope - from.slope),
                        },
                    ));
                }
                path.push((end, to));
            }
        }
        if path.windows(2).any(|p| p[0].0 >= p[1].0)
            || path
                .iter()
                .any(|(_, c)| !c.y.is_finite() || !c.slope.is_finite())
        {
            return Err(Refusal::Resolution);
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mill(flute: f64) -> Cutter {
        Cutter::new(CutterShape::Flat { diameter: 6. }, flute).unwrap()
    }
    const LIMITS: Limits = Limits {
        leave_min: 0.225,
        leave_max: 0.31,
        width: 1.2,
    };

    fn wall(stations: &[Vertex]) -> RuledWall<'_> {
        RuledWall {
            foot: (-2., 3.),
            top: 4.,
            stations,
        }
    }

    fn section(stroke: &Stroke, x: f64) -> Cut {
        let p = &stroke.path;
        if p.is_empty() {
            return stroke.start;
        }
        let i = p.partition_point(|p| p.0 < x).clamp(1, p.len() - 1);
        let ((a, u), (b, v)) = (p[i - 1], p[i]);
        let f = (x - a) / (b - a);
        Cut {
            z: u.z,
            y: u.y + f * (v.y - u.y),
            slope: u.slope + f * (v.slope - u.slope),
        }
    }

    // Independently intersect the two generators and both end planes at
    // one height. Adjacent sections may remove more, never less.
    fn verify(w: RuledWall<'_>, width: f64) {
        verify_lift(w, width, 0.);
    }
    fn verify_lift(w: RuledWall<'_>, width: f64, clearance: f64) {
        let limits = Limits { width, ..LIMITS };
        let tool = mill(22.);
        for mode in [
            RuledMode::Levels,
            RuledMode::Fixed,
            RuledMode::Fit {
                chord: 0.0003,
                split: WidthSplit::Fixed,
            },
            RuledMode::Follow {
                chord: 0.0003,
                split: WidthSplit::Fixed,
            },
            RuledMode::Fit {
                chord: 0.0003,
                split: WidthSplit::Parallel,
            },
            RuledMode::Follow {
                chord: 0.0003,
                split: WidthSplit::Parallel,
            },
        ] {
            let strokes = w
                .plan_above_floor(5., &tool, limits, mode, 0.001, clearance)
                .unwrap();
            for pair in w.stations.windows(2) {
                for i in 0..=40 {
                    let f = i as f64 / 40.;
                    let x = pair[0].0 + f * (pair[1].0 - pair[0].0);
                    let q = pair[0].1 + f * (pair[1].1 - pair[0].1);
                    for j in 0..=40 {
                        let z = (w.top - w.foot.0) * j as f64 / 40.;
                        let target = w.foot.1 - q * z;
                        let mut edge = 5_f64;
                        for stroke in &strokes {
                            let cut = section(stroke, x);
                            let dz = cut.z - w.foot.0;
                            if matches!(mode, RuledMode::Levels) {
                                assert_eq!(cut.slope, 0.);
                            } else if !stroke.path.is_empty() {
                                assert!((dz - clearance).abs() < 1e-12);
                            }
                            let z = z - dz;
                            if z < 0. {
                                continue;
                            }
                            let t = -cut.slope;
                            let n = chipwise_trig::hypot(t, 1.);
                            let b = cut.y;
                            let mut left = b - t * z;
                            let mut right = left + 6. * n;
                            if t > 0. {
                                left = left.max(b + (z - tool.flute_length() * n) / t);
                                right = right.min(b + z / t);
                            }
                            assert!(left >= target + limits.leave_min - 1e-9);
                            if left < edge {
                                assert!(right + 1e-9 >= edge);
                                assert!(edge - left <= width + 1e-9);
                                edge = left;
                            }
                        }
                        assert!(
                            edge - target <= limits.leave_max + 1e-9,
                            "q={q}, x={x}, z={z}, gap={}",
                            edge - target
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn lifting_a_ruled_sweep_preserves_width_and_stock_at_every_station() {
        for k in [
            &[(-24., 0.), (-4., 0.2), (28., 0.08)][..],
            &[(0., 0.19), (20., 0.04)],
        ] {
            let w = wall(k);
            verify_lift(w, 0.55, 0.02);
            assert!(matches!(
                w.plan_above_floor(5., &mill(22.), LIMITS, RuledMode::Fixed, 0.001, 0.5),
                Err(Refusal::Residual)
            ));
        }
    }

    #[test]
    fn fitted_travel_matches_the_analytic_envelope() {
        let mill = mill(22.);
        for (k, expected) in [
            (&[(0., 0.16), (28., 0.18)][..], 0.),
            (&[(0., 0.04), (28., 0.2)][..], 7.0092281),
            (
                &[(0., 0.08), (12., 0.19), (18., 0.10), (28., 0.16)][..],
                12.002829,
            ),
        ] {
            let strokes = wall(k)
                .plan(
                    4.,
                    &mill,
                    LIMITS,
                    RuledMode::Fit {
                        chord: 0.0003,
                        split: WidthSplit::Parallel,
                    },
                    0.001,
                )
                .unwrap();
            assert_eq!(strokes.len(), 2);
            let mut angle = 0.;
            for p in strokes[1].path.windows(2) {
                assert!(p[0].0 < p[1].0);
                assert!((p[1].1.slope - p[0].1.slope).abs() <= 0.02000001);
                angle += (chipwise_trig::atan(p[1].1.slope) - chipwise_trig::atan(p[0].1.slope))
                    .abs()
                    .to_degrees();
            }
            assert!((angle - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn bound_chord_and_distinguish_width_from_reach() {
        let w = wall(&[(0., 0.04), (28., 0.32)]);
        let mode = RuledMode::Follow {
            chord: 0.001,
            split: WidthSplit::Parallel,
        };
        let tool = mill(22.);
        let strokes = w.plan(4., &tool, LIMITS, mode, 0.0001).unwrap();
        assert_eq!(strokes.len(), 3);
        for pass in &strokes[1..] {
            for pair in pass.path.windows(2) {
                let [(x, a), (y, b)] = [pair[0], pair[1]];
                let tip = |c: Cut| {
                    let r = 3. / chipwise_trig::hypot(c.slope, 1.);
                    (c.y + r, c.z - r * c.slope)
                };
                let mid = tip(section(pass, (x + y) / 2.));
                let (p, q) = (tip(a), tip(b));
                assert!(
                    chipwise_trig::hypot(mid.0 - (p.0 + q.0) / 2., mid.1 - (p.1 + q.1) / 2.)
                        <= 0.0001
                );
            }
        }
        for bad in [0., -0.01, f64::NAN, f64::INFINITY] {
            assert!(matches!(
                w.plan(
                    4.,
                    &tool,
                    LIMITS,
                    RuledMode::Fit {
                        chord: bad,
                        split: WidthSplit::Parallel
                    },
                    0.001
                ),
                Err(Refusal::Limits)
            ));
        }
        assert!(matches!(
            w.plan(4., &tool, LIMITS, mode, 0.),
            Err(Refusal::Resolution)
        ));
        assert!(matches!(
            w.plan(4., &mill(6.28), LIMITS, mode, 0.001),
            Err(Refusal::Flute)
        ));
        assert!(
            w.plan(
                4.,
                &mill(6.28),
                LIMITS,
                RuledMode::Fit {
                    chord: 0.001,
                    split: WidthSplit::Parallel
                },
                0.001
            )
            .is_ok()
        );
    }

    #[test]
    fn adjacent_tilts_cover_reversals_and_split_wide_cuts() {
        for q in [0., 0.001, 0.04, 0.18, 0.35] {
            for r in [0., 0.012, 0.09, 0.21, 0.44] {
                verify(wall(&[(-40., q), (-2., r), (33., 0.13)]), 1.2);
            }
        }
        verify(wall(&[(-9., 0.35), (9., 0.35)]), 0.07);
        verify(wall(&[(0., 0.01), (18., 0.01)]), 0.5);
    }

    #[test]
    fn a_lift_can_recover_reach_but_cannot_spend_the_whole_stock_band() {
        let w = wall(&[(0., 0.04), (28., 0.20)]);
        let tool = mill(6.05);
        let lift = w.clearance_for_reach(tool.flute_length(), 0.01).unwrap();
        assert!((lift - (6.01 - 6.05 / 1.04_f64.sqrt())).abs() < 1e-12);
        verify_lift(w, 0.6, lift);
        for mode in [
            RuledMode::Fixed,
            RuledMode::Follow {
                chord: 0.001,
                split: WidthSplit::Fixed,
            },
            RuledMode::Fit {
                chord: 0.001,
                split: WidthSplit::Parallel,
            },
        ] {
            let plan = |z| w.plan_above_floor(5., &tool, LIMITS, mode, 0.001, z);
            assert!(matches!(plan(0.01), Err(Refusal::Flute)));
            let strokes = plan(lift).unwrap();
            for (_, cut) in strokes.iter().flat_map(|s| &s.path) {
                assert!(
                    cut.z + tool.flute_length() / chipwise_trig::hypot(cut.slope, 1.)
                        >= w.top + 0.01 - 1e-12
                );
            }
        }
        let steep = wall(&[(0., 0.5), (28., 0.5)]);
        let pivot = steep.clearance_for_reach(6.05, 0.01).unwrap();
        assert!(matches!(
            steep.plan_above_floor(5., &tool, LIMITS, RuledMode::Fixed, 0.001, pivot),
            Err(Refusal::Residual)
        ));
        assert_eq!(w.clearance_for_reach(5.99, 0.), Err(Refusal::Flute));
        assert_eq!(w.clearance_for_reach(6., f64::NAN), Err(Refusal::Limits));
        assert_eq!(wall(&[]).clearance_for_reach(6., 0.), Err(Refusal::Profile));
    }

    #[test]
    fn upright_levels_accept_exact_flute_reach_and_bound_work() {
        let strip = wall(&[(0., 0.04), (28., 0.20)]);
        let levels = strip
            .plan(5., &mill(6.), LIMITS, RuledMode::Levels, 0.)
            .unwrap();
        assert!(levels.iter().all(|s| s.start.slope == 0.));
        assert!(levels.iter().filter(|s| s.start.z > strip.foot.0).count() >= 14);
        assert!(matches!(
            strip.plan(5., &mill(6.), LIMITS, RuledMode::Fixed, 0.),
            Err(Refusal::Flute)
        ));
        let dense = (0..2000).map(|i| (i as f64, 0.2)).collect::<Vec<_>>();
        assert!(matches!(
            wall(&dense).plan(5., &mill(6.), LIMITS, RuledMode::Levels, 0.),
            Err(Refusal::Resolution)
        ));
    }

    #[test]
    fn neighboring_station_cannot_cut_the_protected_top() {
        // Tiny steep facet, almost exhausted band and a reversal with
        // neighboring facets inside the cutter radius.
        for k in [
            &[(0., 0.), (0.1, 0.014), (28., 0.20)][..],
            &[(0., 0.01), (5., 0.209)][..],
            &[(0., 0.07), (1., 0.103), (2., 0.08), (12., 0.18)][..],
        ] {
            let w = wall(k);
            let d = interference(k, 6., 3.);
            assert!(d < 0.085 && d > 0.05);
            verify(w, 1.2);
            for mode in [
                RuledMode::Levels,
                RuledMode::Fixed,
                RuledMode::Fit {
                    chord: 0.0003,
                    split: WidthSplit::Parallel,
                },
                RuledMode::Follow {
                    chord: 0.0003,
                    split: WidthSplit::Parallel,
                },
            ] {
                let strokes = w.plan(5., &mill(22.), LIMITS, mode, 0.001).unwrap();
                for pair in k.windows(2) {
                    for i in 0..=60 {
                        let x = pair[0].0 + (pair[1].0 - pair[0].0) * i as f64 / 60.;
                        for stroke in strokes.iter().filter(|s| !s.path.is_empty()) {
                            let cut = section(stroke, x);
                            let t = -cut.slope;
                            let inner = cut.y - 6. * t;
                            for j in -60..=60 {
                                let dx = j as f64 / 20.;
                                let neighbor = x + dx;
                                if neighbor < k[0].0 || neighbor > k.last().unwrap().0 {
                                    continue;
                                }
                                let edge = inner
                                    + chipwise_trig::hypot(t, 1.) * (3. - (9. - dx * dx).sqrt());
                                let height = if matches!(mode, RuledMode::Levels) {
                                    cut.z - w.foot.0
                                } else {
                                    6.
                                };
                                let protected = w.foot.1 + LIMITS.leave_min
                                    - height * super::super::at(k, neighbor);
                                assert!(edge >= protected - 1e-9);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bound_short_spans_flute_length_and_invalid_stations() {
        let normal = mill(22.);
        let huge = wall(&[(1e15, 0.01), (1e15 + 100., 0.15)]);
        assert!(matches!(
            huge.strokes(5., &normal, LIMITS),
            Err(Refusal::Resolution)
        ));
        let dense: Vec<_> = (0..=2 * MAX_CUTS).map(|i| (i as f64, 0.1)).collect();
        assert!(matches!(
            wall(&dense).strokes(5., &normal, LIMITS),
            Err(Refusal::Resolution)
        ));
        for k in [
            &[(0., 0.1), (0., 0.2)],
            &[(0., -0.1), (1., 0.2)],
            &[(0., 0.), (1., f64::NAN)],
        ] {
            assert!(matches!(
                wall(k).strokes(5., &normal, LIMITS),
                Err(Refusal::Profile)
            ));
        }
        let strip = wall(&[(0., 0.04), (28., 0.20)]);
        assert!(matches!(
            strip.strokes(5., &mill(6.05), LIMITS),
            Err(Refusal::Flute)
        ));
        assert!(matches!(
            wall(&[(0., 0.04), (3., 0.20)]).strokes(5., &normal, LIMITS),
            Err(Refusal::Residual)
        ));
        assert!(matches!(
            strip.strokes(
                5.,
                &normal,
                Limits {
                    width: 1e-7,
                    ..LIMITS
                }
            ),
            Err(Refusal::Resolution)
        ));
    }
}

#[cfg(test)]
mod bridge_tests;
