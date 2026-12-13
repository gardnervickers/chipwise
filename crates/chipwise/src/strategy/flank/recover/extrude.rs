//! Fit a nonincreasing extruded profile to a meshed through wall.
//!
//! The sheet faces +Y and the profile `y = p(z)` is extruded along X. The
//! deviation of a sheet point is `|y - p(z)|`. Knots are the sorted unique
//! vertex heights.
//!
//! Why knots suffice. At height `z` a triangle's section is a segment, an
//! edge or a vertex. Its ends lie on triangle edges and `y` is affine along
//! it, so the extreme `y` of the whole sheet at `z` is attained on an edge
//! spanning `z`. No vertex lies strictly between consecutive knots, so the
//! edges spanning a slab are fixed and each gives `y` affine in `z`. The
//! sheet's upper bound `hi` is a maximum of affine functions (convex) and its
//! lower bound `lo` a minimum (concave). At a knot include all incident edges.
//! A profile whose breakpoints are knots is affine on every slab, so
//! `hi - p` and `p - lo` are convex there and peak at the slab ends.
//!
//! Tightest profile. Any nonincreasing `p` with peak `D` has
//! `hi_j - D <= p_j <= p_i <= lo_i + D` for knots `i <= j`, so
//! `D* = max_{i <= j} (hi_j - lo_i) / 2` bounds every nonincreasing profile,
//! piecewise linear or not. `p_k = max_{j >= k} hi_j - D*` attains it, so the
//! bound is exact. Within that band the fit keeps each knot's midpoint where
//! monotonicity allows, which reproduces planar and piecewise linear walls.
//!
//! The returned peak is measured again on the simplified profile, triangle by
//! triangle, at the triangle's vertex heights and the profile's breakpoints.
//! Between those heights `y - p(z)` is affine on the triangle piece, so these
//! heights bound it without relying on the knot argument above.

/// One sheet triangle in chart coordinates, mm.
type Tri = [[f64; 3]; 3];

/// Most edge, chord and triangle evaluations one fit may spend.
const WORK_LIMIT: usize = 1 << 25;
/// Knots within this distance of a chord are redundant, mm.
const COLLINEAR: f64 = 1e-9;

/// Fit `(z, y)` knots, floor first with `y` nonincreasing, and the peak
/// deviation over the sheet. Refuse when the peak exceeds `budget`, the
/// input is not finite, the sheet spans no height or the work limit is hit.
pub(super) fn fit(sheet: &[Tri], budget: f64) -> Option<(Vec<(f64, f64)>, f64)> {
    fit_within(sheet, budget, WORK_LIMIT)
}

fn fit_within(sheet: &[Tri], budget: f64, limit: usize) -> Option<(Vec<(f64, f64)>, f64)> {
    if !(budget.is_finite() && budget >= 0.)
        || !sheet.iter().flatten().flatten().all(|c| c.is_finite())
    {
        return None;
    }
    let mut work = Work(limit);
    let knots = knots(sheet);
    if knots.len() < 2 {
        return None;
    }
    let (hi, lo) = bounds(sheet, &knots, &mut work)?;
    let (nominal, floor) = nominal(&hi, &lo);
    if floor > budget {
        return None;
    }
    let profile = simplify(&knots, &nominal, &mut work)?;
    let error = peak(sheet, &profile, &mut work)?;
    if error <= budget {
        return Some((profile, error));
    }
    if profile.len() == knots.len() {
        return None;
    }
    // Dropping nearly collinear vertices must not spend the last of
    // a tight fitting reserve. Retry with the unsimplified profile.
    let all: Vec<_> = knots.into_iter().zip(nominal).collect();
    let error = peak(sheet, &all, &mut work)?;
    (error <= budget).then_some((all, error))
}

/// Remaining evaluations before the fit refuses.
struct Work(usize);

impl Work {
    fn spend(&mut self, n: usize) -> Option<()> {
        self.0 = self.0.checked_sub(n)?;
        Some(())
    }
}

/// Sorted unique vertex heights, with -0 folded into 0.
fn knots(sheet: &[Tri]) -> Vec<f64> {
    let mut z: Vec<f64> = sheet.iter().flatten().map(|v| v[2] + 0.).collect();
    z.sort_by(f64::total_cmp);
    z.dedup();
    z
}

/// `y` on the segment `a b` at height `z`, exact at both ends.
fn lerp(a: &[f64; 3], b: &[f64; 3], z: f64) -> f64 {
    let t = ((z - a[2]) / (b[2] - a[2])).clamp(0., 1.);
    (1. - t) * a[1] + t * b[1]
}

/// Highest and lowest sheet `y` at every knot, from vertices and edge crossings.
fn bounds(sheet: &[Tri], knots: &[f64], work: &mut Work) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut hi = vec![f64::NEG_INFINITY; knots.len()];
    let mut lo = vec![f64::INFINITY; knots.len()];
    for tri in sheet {
        for (i, v) in tri.iter().enumerate() {
            let k = knots.partition_point(|&z| z < v[2]);
            hi[k] = hi[k].max(v[1]);
            lo[k] = lo[k].min(v[1]);
            let w = &tri[(i + 1) % 3];
            let (a, b) = if v[2] <= w[2] { (v, w) } else { (w, v) };
            let start = knots.partition_point(|&z| z <= a[2]);
            let end = knots.partition_point(|&z| z < b[2]);
            if start >= end {
                continue;
            }
            work.spend(end - start)?;
            let span = knots[start..end].iter().zip(&mut hi[start..end]);
            for ((&z, hi), lo) in span.zip(&mut lo[start..end]) {
                let y = lerp(a, b, z);
                *hi = hi.max(y);
                *lo = lo.min(y);
            }
        }
    }
    Some((hi, lo))
}

/// Nonincreasing knot values with the least possible peak, and that peak.
fn nominal(hi: &[f64], lo: &[f64]) -> (Vec<f64>, f64) {
    // The minimum feasible height at a knot is the highest outward
    // coordinate still to come, less the minimax error. These lower
    // bounds never increase, so choosing the closest feasible midpoint
    // below the previous ordinate cannot block a later knot.
    let mut p = hi.to_vec();
    let mut above = f64::NEG_INFINITY;
    let mut floor = 0_f64;
    for (bound, &l) in p.iter_mut().zip(lo).rev() {
        above = above.max(*bound);
        *bound = above;
        floor = floor.max((above - l) / 2.);
    }
    let mut previous = f64::INFINITY;
    for ((y, &h), &l) in p.iter_mut().zip(hi).zip(lo) {
        previous = previous.min(h.midpoint(l).max(*y - floor).min(l + floor));
        *y = previous;
    }
    (p, floor)
}

/// Drop knots within `COLLINEAR` of the chord between kept neighbours.
fn simplify(knots: &[f64], p: &[f64], work: &mut Work) -> Option<Vec<(f64, f64)>> {
    let n = knots.len();
    let mut out = vec![(knots[0], p[0])];
    let mut anchor = 0;
    while anchor + 1 < n {
        let (mut least, mut most) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut end = anchor + 1;
        let (za, ya) = (knots[anchor], p[anchor]);
        for (m, (z, y)) in knots.iter().zip(p).enumerate().skip(anchor + 1) {
            work.spend(1)?;
            let (dz, rise) = (z - za, y - ya);
            if (least..=most).contains(&(rise / dz)) {
                end = m;
            }
            least = least.max((rise - COLLINEAR) / dz);
            most = most.min((rise + COLLINEAR) / dz);
            if least > most {
                break;
            }
        }
        out.push((knots[end], p[end]));
        anchor = end;
    }
    Some(out)
}

/// Profile `y` at `z`, exact at its knots.
fn eval(profile: &[(f64, f64)], z: f64) -> f64 {
    let i = profile
        .partition_point(|k| k.0 < z)
        .clamp(1, profile.len() - 1);
    let (a, b) = (profile[i - 1], profile[i]);
    let t = ((z - a.0) / (b.0 - a.0)).clamp(0., 1.);
    (1. - t) * a.1 + t * b.1
}

/// Lowest and highest `y` of a triangle's section at `z`.
fn section(tri: &Tri, z: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..3 {
        let (v, w) = (&tri[i], &tri[(i + 1) % 3]);
        let (a, b) = if v[2] <= w[2] { (v, w) } else { (w, v) };
        if z < a[2] || z > b[2] {
            continue;
        }
        let ys = if a[2] == b[2] {
            [a[1], b[1]]
        } else {
            [lerp(a, b, z); 2]
        };
        for y in ys {
            lo = lo.min(y);
            hi = hi.max(y);
        }
    }
    (lo, hi)
}

/// Peak `|y - p(z)|` over every triangle.
fn peak(sheet: &[Tri], profile: &[(f64, f64)], work: &mut Work) -> Option<f64> {
    let mut peak = 0f64;
    for tri in sheet {
        let zmin = tri.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
        let zmax = tri.iter().map(|v| v[2]).fold(f64::NEG_INFINITY, f64::max);
        let start = profile.partition_point(|k| k.0 <= zmin);
        let end = profile.partition_point(|k| k.0 < zmax).max(start);
        work.spend(3 + end - start)?;
        let heights = tri.iter().map(|v| v[2]);
        for z in heights.chain(profile[start..end].iter().map(|k| k.0)) {
            let (lo, hi) = section(tri, z);
            let p = eval(profile, z);
            if !p.is_finite() || !lo.is_finite() || !hi.is_finite() || lo > hi {
                return None;
            }
            peak = peak.max(hi - p).max(p - lo);
        }
    }
    Some(peak)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two triangles per cell of a structured sheet `y(x, z)`.
    fn grid(xs: &[f64], zs: &[f64], y: impl Fn(f64, f64) -> f64) -> Vec<Tri> {
        let v = |x: f64, z: f64| [x, y(x, z), z];
        let mut out = vec![];
        for zw in zs.windows(2) {
            for xw in xs.windows(2) {
                let (a, b) = (v(xw[0], zw[0]), v(xw[1], zw[0]));
                let (c, d) = (v(xw[1], zw[1]), v(xw[0], zw[1]));
                out.push([a, b, c]);
                out.push([a, c, d]);
            }
        }
        out
    }

    fn steps(lo: f64, hi: f64, n: usize) -> Vec<f64> {
        (0..=n)
            .map(|i| lo + (hi - lo) * i as f64 / n as f64)
            .collect()
    }

    fn close(profile: &[(f64, f64)], expected: &[(f64, f64)]) {
        assert_eq!(profile.len(), expected.len(), "{profile:?}");
        for (p, e) in profile.iter().zip(expected) {
            assert!(
                (p.0 - e.0).abs() < 1e-9 && (p.1 - e.1).abs() < 1e-9,
                "{profile:?}"
            );
        }
    }

    /// Dense barycentric sampling, independent of the knot argument.
    fn sampled_peak(sheet: &[Tri], profile: &[(f64, f64)]) -> f64 {
        let n = 24;
        let mut peak = 0f64;
        for t in sheet {
            for i in 0..=n {
                for j in 0..=n - i {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let w = 1. - u - v;
                    let at = |c: usize| u * t[0][c] + v * t[1][c] + w * t[2][c];
                    peak = peak.max((at(1) - eval(profile, at(2))).abs());
                }
            }
        }
        peak
    }

    #[test]
    fn tilted_plane_is_exact_with_two_knots() {
        let sheet = grid(&[0., 3., 10.], &[0., 1.5, 4., 9., 20.], |_, z| 5. - 0.2 * z);
        let (profile, peak) = fit(&sheet, 1e-6).unwrap();
        close(&profile, &[(0., 5.), (20., 1.)]);
        assert!(peak < 1e-9);
    }

    #[test]
    fn plan_skewed_plane_centres_the_section() {
        let sheet = grid(&steps(0., 10., 4), &steps(0., 20., 5), |x, z| {
            5. - 0.2 * z + 0.05 * x
        });
        assert!(fit(&sheet, 0.24).is_none());
        let (profile, peak) = fit(&sheet, 0.3).unwrap();
        close(&profile, &[(0., 5.25), (20., 1.25)]);
        assert!((peak - 0.25).abs() < 1e-9);
    }

    #[test]
    fn twisted_sheet_meets_loose_budget_and_refuses_tight() {
        // Half the section width is 0.05 |z - 10|, largest at floor and top.
        let twist = |x: f64, z: f64| 5. - 0.2 * z + 0.1 * (x / 10. - 0.5) * (z - 10.);
        let sheet = grid(&[0., 5., 10.], &steps(0., 20., 8), twist);
        assert!(fit(&sheet, 0.49).is_none());
        let (profile, peak) = fit(&sheet, 0.51).unwrap();
        close(&profile, &[(0., 5.), (20., 1.)]);
        assert!((peak - 0.5).abs() < 1e-9);
        assert!((sampled_peak(&sheet, &profile) - peak).abs() < 1e-9);
    }

    #[test]
    fn twist_against_draft_keeps_monotone_bound() {
        // The midline rises, so the bound comes from knots at different heights.
        let sheet = grid(&[0., 10.], &steps(0., 10., 5), |x, z| 0.02 * z + 0.01 * x);
        // hi_top - lo_floor = 0.2 + 0.1, so D* = 0.15 and the profile is flat.
        let (profile, peak) = fit(&sheet, 0.2).unwrap();
        close(&profile, &[(0., 0.15), (10., 0.15)]);
        assert!((peak - 0.15).abs() < 1e-9);
        assert!(fit(&sheet, 0.149).is_none());
        assert!(sampled_peak(&sheet, &profile) <= peak + 1e-12);
    }

    #[test]
    fn interior_edge_crossing_sets_knot_bounds() {
        // The knot at z = 4 is a vertex only on the left; the right edge
        // crosses it at y = -0.8.
        let (a, b, c) = ([0., 0., 0.], [10., 0., 0.], [10., -2., 10.]);
        let (d, e) = ([0., 0., 10.], [0., 0., 4.]);
        let sheet = [[a, b, e], [e, b, c], [e, c, d]];
        let knots = knots(&sheet);
        assert_eq!(knots, [0., 4., 10.]);
        let (hi, lo) = bounds(&sheet, &knots, &mut Work(usize::MAX)).unwrap();
        assert_eq!(hi, [0., 0., 0.]);
        assert!((lo[1] + 0.8).abs() < 1e-12 && lo[2] == -2. && lo[0] == 0.);
        // Midpoints 0, -0.4, -1 are collinear, so the z = 4 knot is dropped.
        let (profile, peak) = fit(&sheet, 1.).unwrap();
        close(&profile, &[(0., 0.), (10., -1.)]);
        assert!((peak - 1.).abs() < 1e-12);
    }

    #[test]
    fn downward_step_keeps_its_vertices_exactly() {
        let sheet = grid(&[0., 4., 10.], &[0., 5., 6., 10.], |_, z| {
            if z <= 5. { 0.3 } else { 0. }
        });
        let (profile, peak) = fit(&sheet, 0.).unwrap();
        assert_eq!(profile, [(0., 0.3), (5., 0.3), (6., 0.), (10., 0.)]);
        assert_eq!(peak, 0.);
    }

    #[test]
    fn mild_undercut_fits_only_within_budget() {
        let sheet = grid(&[0., 4., 10.], &[0., 5., 6., 10.], |_, z| {
            if z <= 5. { 0. } else { 0.3 }
        });
        let (profile, peak) = fit(&sheet, 0.2).unwrap();
        close(&profile, &[(0., 0.15), (10., 0.15)]);
        assert!((peak - 0.15).abs() < 1e-12);
        assert!(fit(&sheet, 0.15 + 1e-9).is_some());
        assert!(fit(&sheet, 0.15 - 1e-9).is_none());
        assert!(fit(&sheet, 0.1).is_none());
    }

    #[test]
    fn undercut_on_drafted_wall_bends_only_near_the_step() {
        // Draft 0.1 per mm with a 0.2 mm outward step over z 10..10.5.
        let wall = |_: f64, z: f64| 2. - 0.1 * z + if z > 10. { 0.25 } else { 0. };
        let sheet = grid(&[0., 10.], &[0., 5., 10., 10.5, 15., 20.], wall);
        let (profile, peak) = fit(&sheet, 0.2).unwrap();
        // hi at 10.5 is 1.2, lo at 10 is 1.0: D* = 0.1.
        assert!((peak - 0.1).abs() < 1e-12);
        assert!(profile.windows(2).all(|w| w[1].1 <= w[0].1));
        assert!((eval(&profile, 0.) - 2.).abs() < 1e-12);
        assert!((eval(&profile, 20.) - 0.25).abs() < 1e-12);
        assert!((sampled_peak(&sheet, &profile) - peak).abs() < 1e-9);
        assert!(fit(&sheet, 0.09).is_none());
    }

    #[test]
    fn check_sees_profile_breaks_inside_triangles() {
        let sheet = grid(&[0., 10.], &[0., 10.], |_, _| 0.);
        let profile = [(0., 0.), (4., 1.), (10., 0.)];
        let peak = peak(&sheet, &profile, &mut Work(usize::MAX)).unwrap();
        assert!((peak - 1.).abs() < 1e-12);
    }

    #[test]
    fn irregular_mesh_peak_matches_sampling() {
        let xs = [0., 1.3, 4.1, 7.7, 10.];
        let zs = [0., 0.7, 3.2, 3.3, 8.9, 12., 15.5];
        let wavy = |x: f64, z: f64| 3. - 0.15 * z + 0.02 * chipwise_trig::sin(x * 0.9 + z * 1.7);
        let sheet = grid(&xs, &zs, wavy);
        let (profile, peak) = fit(&sheet, 1.).unwrap();
        assert!(
            profile
                .windows(2)
                .all(|w| w[1].1 <= w[0].1 && w[1].0 > w[0].0)
        );
        assert!(sampled_peak(&sheet, &profile) <= peak + 1e-12);
        assert!(peak <= 0.04);
    }

    #[test]
    fn refuses_nonfinite_or_degenerate_input() {
        let sheet = grid(&[0., 10.], &[0., 10.], |_, z| -0.1 * z);
        assert!(fit(&sheet, f64::NAN).is_none());
        assert!(fit(&sheet, f64::INFINITY).is_none());
        assert!(fit(&sheet, -1.).is_none());
        assert!(fit(&[], 1.).is_none());
        let mut bad = sheet.clone();
        bad[1][2][1] = f64::NAN;
        assert!(fit(&bad, 1.).is_none());
        bad[1][2][1] = f64::INFINITY;
        assert!(fit(&bad, 1.).is_none());
    }

    #[test]
    fn simplification_must_not_consume_a_tight_reserve() {
        let sheet = grid(&[0., 1.], &[0., 1., 2.], |_, z| {
            if z == 1. { 1. + 5e-10 } else { 2. - z }
        });
        let (profile, error) = fit(&sheet, 1e-12).unwrap();
        assert_eq!(profile.len(), 3);
        assert_eq!(error, 0.);
    }

    #[test]
    fn work_limit_refuses_instead_of_running_long() {
        let sheet = grid(&[0., 10.], &steps(0., 20., 40), |_, z| -0.1 * z);
        assert!(fit_within(&sheet, 1., 10).is_none());
        assert!(fit_within(&sheet, 1., 10_000).is_some());
    }
}
