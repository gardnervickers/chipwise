//! Plan flank contacts above a flat shoulder.
//!
//! The section is normal to the traversal. Its coordinates are (height,
//! outward distance), in mm. The profile runs up from the requested floor
//! and cannot lean outward as it rises. Through walls need two open ends.
//! Revolved walls need the entire circumference. The blank extends to a
//! known limit, with no stock above the last vertex. Use a flat end mill.
//!
//! This construction gives desired contacts, not verified motion. The host
//! chooses a traversal, checks that the wall and stock match these assumptions,
//! and resolves the poses, links and assembly clearance in the shared chain.
//! The horizontal width bound is geometric. Verify engagement independently.

mod choices;
mod layer;
mod recover;
mod revolved;
mod ruled;
mod through;
pub use choices::{LayerChoice, layer_choices};
pub use layer::{Division, Layering, LowerLayers, schedule_layers};
pub use recover::{ExtrudedFit, FitError, RevolvedFit, RuledFit, ShoulderFit, ThroughFits};
pub use revolved::{Laps, RevolvedAxes, RevolvedWall, Seam};
pub use ruled::{RuledMode, RuledWall, WidthSplit};
pub use through::{FloorTurns, Section, ThroughWall};

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::{Cutter, CutterShape};

type Vertex = (f64, f64);
const MAX_CUTS: usize = 10_000;

/// Which straight lines to fit to the requested section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Upright cuts at successive heights.
    Levels,
    /// Use the upright floor cut and at most one more inclination.
    /// Fit the residual band across facets. Refuse if no such support fits.
    SingleTilt,
    /// Full-height supporting lines of the concave envelope.
    Supports,
    /// After full-height passes, raise the tip and change slope to
    /// recover recesses under each supporting line.
    Variable,
    /// Follow the shallowest slope, stepping up to expose recessed bands.
    Bands,
}

/// Planned horizontal distances, in mm. Reserve downstream tolerances
/// before selecting the allowed interval for material left on the wall.
/// On a facet of slope m the corresponding normal distance is the
/// horizontal distance divided by sqrt(1 + m²).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Least material to leave outside the wall.
    pub leave_min: f64,
    /// Greatest material to leave, strictly above the minimum.
    pub leave_max: f64,
    /// Maximum lateral step into material.
    pub width: f64,
}

/// Lowest point of the work-facing generator and the slope of the tool axis.
/// In the section the unit axis is (1, slope) normalized. Offset the contact
/// by one cutter radius along the normalized (-slope, 1) to get the tip center.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    /// Height of the lowest point on the end disc.
    pub z: f64,
    /// Outward coordinate at that point.
    pub y: f64,
    /// Change in outward distance per unit of height.
    pub slope: f64,
}

/// Why a contact schedule could not be constructed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The polyline is invalid or has an undercut.
    Profile,
    /// The cutter has no flat end.
    Tool,
    /// Width, blank extent or residual budget cannot be used.
    Limits,
    /// The incoming blank does not extend past the protected foot.
    NoFloorStock,
    /// The requested supporting lines would leave excess stock.
    Residual,
    /// The cutting edge would end within the material.
    Flute,
    /// A lower pass could touch retained material with its shank.
    Shank,
    /// A cutting traversal changes inclination and cannot be one index.
    ChangingAxis,
    /// The requested separation cannot be represented or requires too many passes.
    Resolution,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Profile => "Expected a finite, nonincreasing wall with increasing height",
            Self::Tool => "The shoulder requires a flat end mill",
            Self::Limits => "Check the wall allowance, residual budget, stock extent and cut width",
            Self::NoFloorStock => "Expected stock beyond the protected foot of the wall",
            Self::Residual => "Flank supports exceed the wall residual budget",
            Self::Flute => "The cutting edge does not reach the top of the wall",
            Self::Shank => "Cannot establish clearance for the specified shank",
            Self::ChangingAxis => "Cannot index a stroke that changes inclination during cutting",
            Self::Resolution => "Cannot resolve the requested wall spacing within the pass limit",
        })
    }
}
impl std::error::Error for Refusal {}

fn refusal(ctx: &PatternCtx<'_>, cause: Refusal) -> PlanError {
    let kind = match cause {
        Refusal::Flute => PlanErrorKind::InsufficientFluteLength,
        Refusal::Resolution | Refusal::Residual => PlanErrorKind::ToleranceNotAchievable,
        _ => PlanErrorKind::InvalidInput,
    };
    PlanError::new(ctx.op, Stage::Pattern, None, kind, cause.to_string())
}

fn validate(profile: &[Vertex]) -> Result<(), Refusal> {
    if profile.len() < 2
        || profile
            .iter()
            .any(|&(z, y)| !z.is_finite() || !y.is_finite())
        || profile
            .windows(2)
            .any(|w| w[0].0 >= w[1].0 || w[0].1 < w[1].1 || !slope(w[0], w[1]).is_finite())
    {
        return Err(Refusal::Profile);
    }
    let last = profile[profile.len() - 1];
    if !(last.0 - profile[0].0).is_finite() || !(profile[0].1 - last.1).is_finite() {
        return Err(Refusal::Profile);
    }
    Ok(())
}

fn count(gap: f64, step: f64) -> Result<usize, Refusal> {
    let n = (gap / step).ceil();
    if !(step > 0. && n >= 0. && n <= MAX_CUTS as f64) || (gap > 0. && n == 0.) {
        return Err(Refusal::Resolution);
    }
    Ok(n as usize)
}
fn shallowest(profile: &[Vertex]) -> f64 {
    profile
        .windows(2)
        .map(|w| slope(w[0], w[1]))
        .fold(f64::NEG_INFINITY, f64::max)
}

fn slope(a: Vertex, b: Vertex) -> f64 {
    (b.1 - a.1) / (b.0 - a.0)
}

fn at(profile: &[Vertex], z: f64) -> f64 {
    let i = profile
        .partition_point(|p| p.0 <= z)
        .clamp(1, profile.len() - 1);
    let a = profile[i - 1];
    a.1 + slope(a, profile[i]) * (z - a.0)
}

// The upper concave hull is the smallest wall containing the protected
// section that can be cut by full-height straight flanks.
fn hull(profile: &[Vertex]) -> Vec<Vertex> {
    let mut h = Vec::new();
    for &p in profile {
        while h.len() >= 2 {
            let n = h.len();
            if slope(h[n - 2], h[n - 1]) > slope(h[n - 1], p) {
                break;
            }
            h.pop();
        }
        h.push(p);
    }
    h
}

/// Ordered cuts from the outside in. Supply the outward extreme of the
/// incoming stock in the same coordinates as the wall. A raised pass starts
/// where the preceding cut reaches the permitted residual.
pub fn schedule(
    profile: &[(f64, f64)],
    outer: f64,
    cutter: &Cutter,
    limits: Limits,
    mode: Mode,
) -> Result<Vec<Cut>, Refusal> {
    let CutterShape::Flat { diameter } = cutter.shape() else {
        return Err(Refusal::Tool);
    };
    if limits.width > *diameter {
        return Err(Refusal::Limits);
    }
    let cuts = fit(profile, outer, limits, mode, Some(cutter.flute_length()))?;
    let top = profile[profile.len() - 1].0;
    if cuts
        .iter()
        .any(|cut| (top - cut.z) * chipwise_trig::hypot(cut.slope, 1.) > cutter.flute_length())
    {
        return Err(Refusal::Flute);
    }
    Ok(cuts)
}

// For a nonincreasing wall, lifting the entire upper schedule by d
// reproduces its envelope at z-d. The stock increase is at most d times
// the largest inward draft. Keep the upright floor cuts where they are:
// they already cover the first d of height with the same bound.
fn lifted_limits(
    limits: Limits,
    floor: f64,
    top: f64,
    clearance: f64,
    draft: f64,
) -> Result<Limits, Refusal> {
    let pivot = floor + clearance;
    if !pivot.is_finite() || pivot <= floor {
        return Err(Refusal::Resolution);
    }
    let cost = draft * (pivot - floor).max(clearance);
    let upper = limits.leave_max - cost;
    if cost > 0. && upper >= limits.leave_max {
        return Err(Refusal::Resolution);
    }
    if pivot >= top || !upper.is_finite() || upper <= limits.leave_min {
        return Err(Refusal::Residual);
    }
    Ok(Limits {
        leave_max: upper,
        ..limits
    })
}

/// Schedule with minimum vertical clearance for the lowest point of tilted
/// passes. Upright floor cuts remain at the nominal floor.
pub fn schedule_above_floor(
    profile: &[Vertex],
    outer: f64,
    cutter: &Cutter,
    limits: Limits,
    mode: Mode,
    clearance: f64,
) -> Result<Vec<Cut>, Refusal> {
    if !clearance.is_finite() || clearance < 0. {
        return Err(Refusal::Limits);
    }
    let mut cuts = schedule(profile, outer, cutter, limits, mode)?;
    let floor = profile[0].0;
    let top = profile.last().unwrap().0;
    let pivot = floor + clearance;
    if clearance == 0. || cuts.iter().all(|c| c.slope == 0.) {
        return Ok(cuts);
    }
    if !pivot.is_finite() || pivot <= floor {
        return Err(Refusal::Resolution);
    }
    if pivot >= top {
        return Err(Refusal::Residual);
    }
    if cuts.iter().all(|c| c.slope == 0. || c.z >= pivot) {
        return Ok(cuts);
    }
    if mode == Mode::SingleTilt {
        // Only one change of inclination. Rebuild its parallel offsets
        // and check the exact envelope at all knots and the new pivot.
        let last = *cuts.last().unwrap();
        cuts.retain(|c| c.slope == 0.);
        support_offsets(
            &mut cuts,
            (pivot, last.y),
            top,
            0.,
            last.slope,
            limits.width,
        )?;
        check_single(profile, outer, limits, &cuts, Refusal::Residual)?;
    } else {
        let draft = profile
            .windows(2)
            .map(|w| -slope(w[0], w[1]))
            .fold(0., f64::max);
        let tighter = lifted_limits(limits, floor, top, clearance, draft)?;
        cuts = schedule(profile, outer, cutter, tighter, mode)?;
        for c in &mut cuts {
            if c.slope != 0. || c.z > floor {
                c.z += clearance;
            }
        }
        cuts.retain(|c| c.z < top);
    }
    Ok(cuts)
}

/// Slopes of consecutive groups of like inclination, in traversal order.
/// Variable may request a different inclination for every raised pass.
/// Hosts can prepare index requests before a tool is resolved. This is
/// only a geometric proposal. [Mode::SingleTilt] may choose another
/// inclination for limited flute reach. Use the grouped [schedule_above_floor] cuts
/// when requesting a final index against a resolved tool.
pub fn index_slopes(
    profile: &[(f64, f64)],
    outer: f64,
    limits: Limits,
    mode: Mode,
) -> Result<Vec<f64>, Refusal> {
    let mut slopes = fit(profile, outer, limits, mode, None)?
        .into_iter()
        .map(|cut| cut.slope)
        .collect::<Vec<_>>();
    slopes.dedup();
    Ok(slopes)
}

fn fit(
    profile: &[Vertex],
    outer: f64,
    limits: Limits,
    mode: Mode,
    flute: Option<f64>,
) -> Result<Vec<Cut>, Refusal> {
    validate(profile)?;
    let Limits {
        leave_min: stock_left,
        leave_max,
        width,
    } = limits;
    if ![outer, stock_left, leave_max, width]
        .iter()
        .all(|v| v.is_finite())
        || stock_left < 0.
        || leave_max <= stock_left
        || width <= 0.
    {
        return Err(Refusal::Limits);
    }
    let (floor, foot) = profile[0];
    let (top, head) = profile[profile.len() - 1];
    // Reject sections whose coordinate scale swallows the requested
    // allowance or the residual interval. Hosts should use a local frame.
    if profile.iter().any(|&(_, y)| {
        let inner = y + stock_left;
        let outer = y + leave_max;
        !outer.is_finite() || outer <= inner || (stock_left > 0. && inner <= y)
    }) {
        return Err(Refusal::Resolution);
    }
    let thickness = outer - foot - stock_left;
    if thickness <= 0. {
        return Err(Refusal::NoFloorStock);
    }
    let radial = (leave_max - stock_left).min(width);
    let finish = |cuts: Vec<Cut>| {
        for cut in &cuts {
            if !cut.y.is_finite() || !(floor..=top).contains(&cut.z) || !cut.slope.is_finite() {
                return Err(Refusal::Resolution);
            }
        }
        Ok(cuts)
    };
    // Only a level end face can clear the complete floor without overrun.
    let n = count(thickness, width)?;
    let mut cuts = Vec::new();
    for i in (0..n).rev() {
        cuts.push(Cut {
            z: floor,
            y: foot + stock_left + thickness * i as f64 / n as f64,
            slope: 0.,
        });
    }
    if mode == Mode::SingleTilt {
        if let Some((start, m)) = single_tilt(profile, leave_max - stock_left, flute)? {
            support_offsets(&mut cuts, (start, foot + stock_left), top, 0., m, width)?;
        }
        check_single(profile, outer, limits, &cuts, Refusal::Resolution)?;
        return finish(cuts);
    }
    if matches!(mode, Mode::Levels | Mode::Bands) {
        // Factor out a common tilt. Residual profile in the sheared
        // coordinates is still nonincreasing. One more index is enough.
        let m = if mode == Mode::Levels {
            0.
        } else {
            shallowest(profile)
        };
        let tilt_gap = -m * (top - floor);
        support_offsets(&mut cuts, (floor, foot + stock_left), top, 0., m, width)?;
        let projected = profile
            .iter()
            .map(|&(z, y)| (z, y - m * (z - floor)))
            .collect::<Vec<_>>();
        // At the start of a raised pass the disc touches only a point.
        // At most |m| * step of axial travel is needed to meet the
        // preceding cut. Reserve its extra projected taper in the budget.
        let rate = projected
            .windows(2)
            .map(|w| -slope(w[0], w[1]))
            .fold(0., f64::max);
        let step = radial / (1. + m.abs() * rate);
        let delta = (foot - head - tilt_gap).max(0.);
        let count = count(delta, step)?;
        if cuts.len() + count.saturating_sub(1) > MAX_CUTS {
            return Err(Refusal::Resolution);
        }
        for i in 1..count {
            let y = foot - delta * i as f64 / count as f64;
            let k = projected.partition_point(|p| p.1 > y);
            if k == 0 || k >= projected.len() {
                return Err(Refusal::Resolution);
            }
            let a = projected[k - 1];
            let z = a.0 + (y - a.1) / slope(a, projected[k]);
            cuts.push(Cut {
                z,
                y: y + m * (z - floor) + stock_left,
                slope: m,
            });
        }
        return finish(cuts);
    }
    let supports = hull(profile);
    if mode == Mode::Supports
        && profile
            .iter()
            .any(|&(z, y)| at(&supports, z) - y > leave_max - stock_left)
    {
        return Err(Refusal::Residual);
    }
    // The previous and new supporting lines meet at the next vertex.
    // Above it, their separation grows monotonically to its maximum at
    // the top. Parallel offsets split that gap without more index angles.
    // Below it the tool is outside the previous support. Its tilted disc
    // reaches outward faster than the gap opens, so no floor wedge remains.
    let mut previous = 0.;
    for pair in supports.windows(2) {
        let (z, y) = pair[0];
        let m = slope(pair[0], pair[1]);
        support_offsets(&mut cuts, (z, y + stock_left), top, previous, m, width)?;
        previous = m;
    }
    if mode == Mode::Variable {
        recover(profile, &supports, limits, &mut cuts)?;
    }
    finish(cuts)
}

// After the floor cut, the remaining section is bounded by the lesser
// of the upright line at the foot and the new supporting line. Work
// relative to the foot, omitting the common minimum allowance.
//
// For tilt magnitude q the smallest admissible intercept is the maximum
// of y + q*z over the whole profile. Only where the upright cut leaves
// too much must the support also satisfy an upper bound. That bound is
// the minimum of y + q*z over this suffix, plus the residual budget.
// With finite flute F, the pivot must be at or above H-F/hypot(1,q).
// Multiplying this height by q gives another convex lower bound on
// the intercept. The gap between the two bounds is convex in q. Its
// minimum determines feasibility without assuming a wall facet angle.
fn single_tilt(
    profile: &[Vertex],
    budget: f64,
    flute: Option<f64>,
) -> Result<Option<(f64, f64)>, Refusal> {
    let (floor, foot) = profile[0];
    let (top, head) = profile[profile.len() - 1];
    let height = top - floor;
    if flute.is_some_and(|f| f < height) {
        return Err(Refusal::Flute);
    }
    // The subtraction that forms the budget may round just below
    // the drop. The final frame check still validates the upright cut.
    if foot - head <= budget + 2. * f64::EPSILON * budget {
        return Ok(None);
    }
    let first = profile.partition_point(|p| foot - p.1 <= budget);
    let a = profile[first - 1];
    let b = profile[first];
    // Compute the crossing in local coordinates. It may round onto
    // either vertex. At b its own upper bound is at least as strict.
    let crossing =
        ((a.0 - floor) + (budget - (foot - a.1)) / -slope(a, b)).clamp(a.0 - floor, b.0 - floor);
    // The top and crossing constraints imply q*(height-crossing)<=foot-head.
    let bound = (foot - head) / (height - crossing);
    if !bound.is_finite() || bound <= 0. {
        return Err(Refusal::Resolution);
    }
    let evaluate = |q: f64, reach: Option<f64>| {
        let mut lower = 0.;
        let mut upper = q * crossing;
        let mut lower_slope = 0.;
        let mut upper_slope = crossing;
        for (i, &(z, y)) in profile.iter().enumerate() {
            let h = z - floor;
            let value = q.mul_add(h, y - foot);
            if value > lower {
                lower = value;
                lower_slope = h;
            }
            if i >= first && value + budget < upper {
                upper = value + budget;
                upper_slope = h;
            }
        }
        let mut constrained = false;
        if let Some(length) = reach {
            let norm = chipwise_trig::hypot(q, 1.);
            let required = q * (height - length / norm);
            if required > lower {
                constrained = true;
                lower = required;
                lower_slope = height - length / norm.powi(3);
            }
        }
        (lower - upper, lower_slope - upper_slope, lower, constrained)
    };
    let best = |reach| {
        // Positive finite floats are ordered by their unsigned bits.
        // Bisect a subgradient down to adjacent representable rates,
        // even when the feasible range spans many orders of magnitude.
        let (mut lo, mut hi) = (0u64, bound.to_bits());
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if evaluate(f64::from_bits(mid), reach).1 < 0. {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let x = f64::from_bits(lo);
        let y = f64::from_bits(hi);
        let left = evaluate(x, reach);
        let right = evaluate(y, reach);
        if left.0 < right.0 {
            (x, left)
        } else {
            (y, right)
        }
    };
    let (q, (gap, _, lower, constrained)) = best(flute);
    if !gap.is_finite() || !lower.is_finite() {
        return Err(Refusal::Resolution);
    }
    if gap > 0. {
        let (_, (geometry_gap, ..)) = best(None);
        return Err(if flute.is_some() && geometry_gap <= 0. {
            Refusal::Flute
        } else {
            Refusal::Residual
        });
    }
    // Keep slack against both limits when flute reach determines the pivot.
    let intercept = if constrained {
        lower - 0.5 * gap
    } else {
        lower
    };
    let start = floor + intercept / q;
    if !(floor..top).contains(&start) {
        return Err(Refusal::Resolution);
    }
    Ok(Some((start, -q)))
}

// In exact arithmetic the inequalities above suffice. Check the
// materialized intersections as well. An offset smaller than a coordinate
// ulp can move a contact enough to violate the allowance even if the fit
// was well conditioned in its local coordinates.
fn check_single(
    profile: &[Vertex],
    outer: f64,
    limits: Limits,
    cuts: &[Cut],
    excess: Refusal,
) -> Result<(), Refusal> {
    let (top, head) = profile[profile.len() - 1];
    let scale = outer - head;
    let rounding = 32. * f64::EPSILON * scale;
    if !rounding.is_finite() || rounding >= limits.width.min(limits.leave_max - limits.leave_min) {
        return Err(Refusal::Resolution);
    }
    let mut previous = outer;
    for cut in cuts {
        // The difference from the preceding pass grows to its maximum
        // at the top, then stays constant for parallel tilted passes.
        let edge = cut.slope.mul_add(top - cut.z, cut.y);
        if !edge.is_finite() || edge >= previous || previous - edge > limits.width + rounding {
            return Err(Refusal::Resolution);
        }
        previous = edge;
    }
    let last = cuts.last().ok_or(Refusal::Resolution)?;
    // Between section vertices and the inclination change the error is
    // affine. Its extrema are attained at these breakpoints.
    for (z, y) in profile
        .iter()
        .copied()
        .chain([(last.z, at(profile, last.z))])
    {
        let left = last.slope.mul_add((z - last.z).max(0.), last.y - y);
        if !left.is_finite() || left < limits.leave_min - rounding {
            return Err(Refusal::Resolution);
        }
        if left > limits.leave_max + rounding {
            // A fitted line has already satisfied the band analytically.
            // Moving its pivot later can spend that band by design.
            return Err(excess);
        }
    }
    Ok(())
}

// Start each parallel offset where it meets the previous supporting
// line. Below that intersection it would run in air. The tilted end
// disc rises outward while the previous line runs inward.
fn support_offsets(
    out: &mut Vec<Cut>,
    (z, y): Vertex,
    top: f64,
    previous: f64,
    m: f64,
    width: f64,
) -> Result<(), Refusal> {
    let n = count((previous - m) * (top - z), width)?;
    if out.len() + n > MAX_CUTS {
        return Err(Refusal::Resolution);
    }
    for i in (0..n).rev() {
        let rise = (top - z) * (i as f64 / n as f64);
        out.push(Cut {
            z: z + rise,
            y: y + previous * rise,
            slope: m,
        });
    }
    Ok(())
}

// Within a hull chord each new raised pass is at least as upright as
// the last. Hence its gap from that pass only decreases with height.
// Only the latest line and the original chord can bound the next gap.
fn recover(
    profile: &[Vertex],
    supports: &[Vertex],
    limits: Limits,
    out: &mut Vec<Cut>,
) -> Result<(), Refusal> {
    let budget = limits.leave_max - limits.leave_min;
    let mut work = 0usize;
    for pair in supports.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let i = profile.partition_point(|p| p.0 < a.0);
        let j = profile.partition_point(|p| p.0 < b.0);
        let knots = &profile[i..=j];
        if knots.len() == 2 {
            continue;
        }
        let rate = knots
            .windows(2)
            .map(|w| -slope(w[0], w[1]))
            .fold(0., f64::max);
        if rate == 0. {
            continue;
        }
        // Bound the wedge height by step * tilt. Limit tilt so the
        // old and new sweeps join before the next pass can be needed
        // (the wall falls by at most rate per unit height).
        let chord = slope(a, b);
        let tilt = (-chord).min(1. / rate);
        let step = (budget / (1. + tilt * rate)).min(limits.width);
        if step <= 0. {
            return Err(Refusal::Resolution);
        }
        let mut origin = a;
        let mut old = chord;
        loop {
            work += knots.len();
            if work > 1_000_000 {
                return Err(Refusal::Resolution);
            }
            let line = |z| origin.1 + old * (z - origin.0);
            let bound = |z: f64| (a.1 + chord * (z - a.0)).min(line(z));
            let rest = &knots[knots.partition_point(|p| p.0 <= origin.0)..];
            // The two supports can cross inside a facet. Include that
            // breakpoint when searching for the first budget violation.
            let mut points = rest.to_vec();
            if old > chord {
                let cross = origin.0 + (a.1 + chord * (origin.0 - a.0) - origin.1) / (old - chord);
                if cross > origin.0 && cross < b.0 {
                    let k = points.partition_point(|p| p.0 < cross);
                    points.insert(k, (cross, at(knots, cross)));
                }
            }
            if points.iter().all(|&(z, y)| bound(z) - y <= budget) {
                break;
            }
            let mut start = origin;
            let mut hit = None;
            for end in points {
                let gap = bound(end.0) - end.1;
                if gap >= step {
                    let before = bound(start.0) - start.1;
                    let t = (step - before) / (gap - before);
                    hit = Some((
                        start.0 + t * (end.0 - start.0),
                        start.1 + t * (end.1 - start.1),
                    ));
                    break;
                }
                start = end;
            }
            let next = hit.ok_or(Refusal::Resolution)?;
            if !(next.0 > origin.0 && next.0 < b.0) || out.len() >= MAX_CUTS {
                return Err(Refusal::Resolution);
            }
            // Take the steepest admissible support of the remaining
            // vertices, respecting overlap. Beyond b it clears the hull.
            let m = rest
                .iter()
                .filter(|p| p.0 > next.0)
                .map(|&p| slope(next, p))
                .fold(old.max(-tilt), f64::max);
            if !m.is_finite() || m > 0. {
                return Err(Refusal::Resolution);
            }
            out.push(Cut {
                z: next.0,
                y: next.1 + limits.leave_min,
                slope: m,
            });
            origin = next;
            old = m;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALLOWANCE: f64 = 0.2;
    const EXCESS: f64 = 0.15;
    const GRID_MARGIN: f64 = 0.04;
    fn trial(p: &[Vertex], outer: f64, width: f64, mode: Mode) -> Result<Vec<Cut>, Refusal> {
        let tool = Cutter::new(CutterShape::Flat { diameter: 6. }, 22.).unwrap();
        super::schedule(
            p,
            outer,
            &tool,
            Limits {
                leave_min: ALLOWANCE + 0.025,
                leave_max: ALLOWANCE + EXCESS - GRID_MARGIN,
                width,
            },
            mode,
        )
    }

    // Independent horizontal section of the end disc and two generators,
    // including partial overlap when an inclined pass begins above the floor.
    fn check(p: &[Vertex], width: f64, mode: Mode) {
        let stock = p[0].1 + 2.6;
        let cuts = trial(p, stock, width, mode).unwrap();
        check_cuts(p, width, mode, stock, &cuts);
    }
    fn check_cuts(p: &[Vertex], width: f64, mode: Mode, stock: f64, cuts: &[Cut]) {
        let height = p.last().unwrap().0 - p[0].0;
        for i in 0..=1000 {
            let z = p[0].0 + height * (i as f64 / 1000.);
            let target = at(p, z) + ALLOWANCE;
            let mut spans = vec![];
            let mut inner = stock;
            for cut in cuts {
                let dz = z - cut.z;
                if dz < 0. {
                    continue;
                }
                let y = cut.y + cut.slope * dz;
                let end = if cut.slope < 0. {
                    cut.y - dz / cut.slope
                } else {
                    f64::INFINITY
                };
                let far = end.min(y + 6. * chipwise_trig::hypot(cut.slope, 1.));
                assert!(y >= target - 1e-10, "intrusion {mode:?} {cut:?} {z}");
                assert!(inner - y <= width + 1e-9, "wide {cut:?}");
                inner = inner.min(y);
                spans.push((y, far));
            }
            spans.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut remaining = stock;
            for (y, far) in spans {
                if far >= remaining - 1e-10 {
                    remaining = remaining.min(y);
                }
            }
            assert!(
                remaining <= target + EXCESS - GRID_MARGIN + 1e-9,
                "rim {z} {mode:?} extra {}",
                remaining - target
            );
        }
    }

    #[test]
    fn tilted_clearance_respects_the_wall_and_the_upright_floor() {
        let cutter = Cutter::new(CutterShape::Flat { diameter: 6. }, 22.).unwrap();
        let limits = Limits {
            leave_min: 0.225,
            leave_max: 0.31,
            width: 0.48,
        };
        for (p, mode) in [
            (&[(-3., 7.), (-1., 6.8), (3., 5.5)][..], Mode::Supports),
            (&[(0., 7.), (3., 6.25), (6., 6.)], Mode::Bands),
            (
                &[(0., 7.), (1., 6.5), (2., 6.42), (4., 6.1)],
                Mode::Variable,
            ),
            (&[(1., 7.), (7., 5.8)], Mode::SingleTilt),
        ] {
            let cuts = schedule_above_floor(p, 9., &cutter, limits, mode, 0.04).unwrap();
            assert_eq!(cuts[0].z, p[0].0);
            assert_eq!(cuts[0].slope, 0.);
            assert!(cuts.iter().any(|c| c.slope < 0.));
            assert!(cuts.iter().all(|c| c.slope == 0. || c.z >= p[0].0 + 0.04));
            check_cuts(p, limits.width, mode, 9., &cuts);
        }
    }

    #[test]
    fn support_lines_cover_the_section_including_the_floor() {
        for p in [
            &[(0., 8.), (6., 7.)][..],
            &[(1., 5.), (3., 5.), (5., 4.5), (8., 3.)],
            &[(0., 4.), (2., 3.48), (4., 3.)],
        ] {
            for mode in [Mode::Levels, Mode::Supports, Mode::Bands] {
                check(p, 0.7, mode);
            }
        }
    }

    #[test]
    fn recessed_wall_requires_partial_height_passes() {
        let p = [(-2., 7.), (1., 5.4), (5., 5.)];
        assert!(trial(&p, 10., 1., Mode::Supports).is_err());
        check(&p, 1., Mode::Bands);
        check(&p, 1., Mode::Variable);
        check(&p, 1., Mode::Levels);
        check(&[(0., 12.), (2., 9.5), (6., 6.5)], 0.9, Mode::Bands);
    }

    #[test]
    fn refuse_bad_inputs_before_constructing_axes() {
        for p in [
            &[][..],
            &[(1., 1.), (1., 0.)],
            &[(0., 3.), (2., 4.)],
            &[(0., 5.), (1., f64::NAN)],
        ] {
            assert!(trial(p, 10., 1., Mode::Supports).is_err());
        }
        assert_eq!(
            trial(&[(0., 1e16), (6., 1e16)], 1e16 + 4., 1., Mode::Levels),
            Err(Refusal::Resolution)
        );
        for width in [0., -1., 1e-10, f64::INFINITY] {
            assert!(trial(&[(0., 8.), (6., 7.)], 10., width, Mode::Bands).is_err());
        }
    }

    #[test]
    fn tilted_reach_and_control_boundaries() {
        let p = [(0., 4.), (4., 1.)];
        let tool = |flute| Cutter::new(CutterShape::Flat { diameter: 2. }, flute).unwrap();
        let l = Limits {
            leave_min: 0.25,
            leave_max: 0.5,
            width: 1.,
        };
        let plan = |flute, l| schedule(&p, 5., &tool(flute), l, Mode::Supports);
        let cuts = plan(5., l).unwrap();
        assert_eq!(cuts.len(), 4);
        assert_eq!(cuts[0].y, 4.25);
        assert_eq!(plan(4.999, l), Err(Refusal::Flute));
        assert!(schedule(&p, 5., &tool(4.), l, Mode::Levels).is_ok());
        assert_eq!(plan(5., Limits { width: 2.01, ..l }), Err(Refusal::Limits));
        assert_eq!(
            plan(
                5.,
                Limits {
                    leave_max: 0.25,
                    ..l
                }
            ),
            Err(Refusal::Limits)
        );
        assert_eq!(
            plan(
                5.,
                Limits {
                    leave_min: -0.01,
                    ..l
                }
            ),
            Err(Refusal::Limits)
        );
        let ball = Cutter::new(CutterShape::Ball { diameter: 2. }, 6.).unwrap();
        assert_eq!(
            schedule(&p, 5., &ball, l, Mode::Supports),
            Err(Refusal::Tool)
        );
        assert_eq!(
            schedule(&p, 4.25, &tool(5.), l, Mode::Supports),
            Err(Refusal::NoFloorStock)
        );
        assert_eq!(index_slopes(&p, 5., l, Mode::Levels).unwrap(), vec![0.]);
        assert_eq!(
            index_slopes(&p, 5., l, Mode::Supports).unwrap(),
            vec![0., -0.75]
        );
    }

    #[test]
    fn variable_covers_combinations_of_ledges_and_recesses() {
        for mut code in 0..81 {
            let mut p = vec![(0., 5.)];
            for i in 1..=4 {
                let drop = [0., 0.2, 1.1][code % 3];
                code /= 3;
                p.push((i as f64 * 0.75, p.last().unwrap().1 - drop));
            }
            check(&p, 0.45, Mode::Variable);
        }
    }

    #[test]
    fn chamfer_needs_only_the_flute_above_its_intersection() {
        let p = [(0., 4.), (3., 4.), (4., 1.)];
        let l = Limits {
            leave_min: 0.2,
            leave_max: 0.35,
            width: 1.,
        };
        let tool = Cutter::new(CutterShape::Flat { diameter: 6. }, 4.).unwrap();
        for mode in [Mode::Supports, Mode::Variable] {
            let cuts = schedule(&p, 5., &tool, l, mode).unwrap();
            assert!(cuts.iter().filter(|c| c.slope < 0.).all(|c| c.z >= 3.));
            check(&p, 1., mode);
        }
    }

    #[test]
    fn variable_supports_recover_distinct_pockets() {
        for profile in [
            &[(0., 8.6), (3., 7.55), (6., 7.4)][..],
            &[(0., 10.), (2., 9.4), (4., 9.3), (6., 7.9), (8., 7.2)],
            &[(0., 10.), (2., 7.8), (9., 0.99), (10., 0.)],
            &[(0., 10.), (1., 9.9), (1.5, 7.), (10., 0.)],
            &[(1., -1.), (2., -1.6), (4., -2.3), (7., -2.6)],
        ] {
            check(profile, 0.7, Mode::Variable);
        }
    }

    #[test]
    fn single_tilt_uses_the_floor_cut_until_the_support_takes_over() {
        let p = [(0., 8.6), (3., 8.51), (6., 8.)];
        let cuts = trial(&p, 10., 1.2, Mode::SingleTilt).unwrap();
        assert_eq!(cuts.len(), 2);
        assert!(cuts[1].z > 0. && cuts[1].z < 3.);
        check(&p, 1.2, Mode::SingleTilt);
        check(&p, 0.15, Mode::SingleTilt);
        check(
            &[(-5., -1.), (-3., -1.), (-1., -1.4), (2., -2.05)],
            0.25,
            Mode::SingleTilt,
        );
        let p = [(0., 4.), (2., 3.98), (4., 3.94)];
        assert_eq!(trial(&p, 5., 1., Mode::SingleTilt).unwrap().len(), 1);
        let hollow = [(0., 8.6), (3., 7.55), (6., 7.4)];
        assert_eq!(
            trial(&hollow, 10., 1.2, Mode::SingleTilt),
            Err(Refusal::Residual)
        );
    }

    // Eliminate the unknown intercept from every pair of constraints
    // on a line b-q*z. Each pair bounds q on one side. This deliberately
    // uses neither the convex search nor the hull of the planner.
    fn feasible(p: &[Vertex], budget: f64) -> bool {
        let mut lo = 0_f64;
        let mut hi = f64::INFINITY;
        let cap = p[0].1;
        let mut ends = vec![];
        for w in p.windows(2) {
            let [(a, u), (b, v)] = [w[0], w[1]];
            if v + budget < cap {
                if u + budget >= cap {
                    ends.push((a + (b - a) * ((u + budget - cap) / (u - v)), cap));
                }
                ends.push((b, v + budget));
            }
        }
        for &(z, y) in p {
            for &(t, h) in &ends {
                // y+q*z <= b <= h+q*t
                if z < t {
                    lo = lo.max((y - h) / (t - z));
                }
                if z > t {
                    hi = hi.min((h - y) / (z - t));
                }
            }
        }
        lo <= hi
    }

    #[test]
    fn one_inclination_matches_pairwise_feasibility_on_four_facets() {
        for mut code in 0..625 {
            let mut p = vec![(-1., 4.)];
            for z in [0., 0.7, 2., 4.] {
                let drop = [0., 0.021, 0.054, 0.17, 0.409][code % 5];
                code /= 5;
                p.push((z, p.last().unwrap().1 - drop));
            }
            let expected = feasible(&p, EXCESS - GRID_MARGIN - 0.025);
            let plan = trial(&p, 6.6, 0.33, Mode::SingleTilt);
            assert_eq!(plan.is_ok(), expected, "{p:?} {plan:?}");
            if expected {
                check(&p, 0.33, Mode::SingleTilt);
            } else {
                assert_eq!(plan, Err(Refusal::Residual));
            }
        }
    }

    #[test]
    fn single_tilt_checks_the_emitted_pivot_in_the_requested_frame() {
        let tool = Cutter::new(CutterShape::Flat { diameter: 6. }, 22.).unwrap();
        let limits = Limits {
            leave_min: 0.225,
            leave_max: 0.31,
            width: 1.2,
        };
        assert_eq!(
            schedule_above_floor(
                &[(0., 8.6), (6., 7.4)],
                10.,
                &tool,
                limits,
                Mode::SingleTilt,
                0.5
            ),
            Err(Refusal::Residual)
        );
        let wall = [(0., 8.6), (4., 8.51), (8., 8.)];
        check(&wall, 0.5, Mode::SingleTilt);
        let far = wall.map(|(z, y)| (z + 1e16, y));
        assert_eq!(
            trial(&far, 10., 0.5, Mode::SingleTilt),
            Err(Refusal::Resolution)
        );
    }

    #[test]
    fn exact_threshold_and_flute_limited_inclinations() {
        let p = [(100., 0.), (103., -0.15), (106., -3.)];
        let l = Limits {
            leave_min: 0.2,
            leave_max: 0.35,
            width: 1.,
        };
        let tool = |length| Cutter::new(CutterShape::Flat { diameter: 6. }, length).unwrap();
        let upright = schedule(&p[..2], 2., &tool(20.), l, Mode::SingleTilt).unwrap();
        assert!(upright.iter().all(|cut| cut.slope == 0.));
        let cuts = schedule(&p, 2., &tool(20.), l, Mode::SingleTilt).unwrap();
        assert!(cuts.last().unwrap().z <= 103.);
        let p = [(0., 0.), (10., -5.)];
        let l = Limits {
            leave_min: 0.,
            leave_max: 1.,
            width: 1.,
        };
        let cuts = schedule(&p, 2., &tool(11.), l, Mode::SingleTilt).unwrap();
        let end = *cuts.last().unwrap();
        assert!((10. - end.z) * chipwise_trig::hypot(end.slope, 1.) <= 11.);
        let left = end.y + (10. - end.z) * end.slope + 5.;
        assert!((0.0..=1.).contains(&left));
        let tight = Limits {
            leave_max: 0.01,
            ..l
        };
        assert_eq!(
            schedule(&p, 2., &tool(11.), tight, Mode::SingleTilt),
            Err(Refusal::Flute)
        );
    }
}
