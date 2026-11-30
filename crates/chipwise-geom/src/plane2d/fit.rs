//! Fit analytic curves to sampled paths with a two-way deviation bound.

use super::constructed::orient;
use super::contour::norm;
use super::{Approximation, Contour2, Result, Seg2};
use crate::{Curve3, GeomError, Point2, Point3, Polyline3, Unit3, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Planar-run fit and the maximum certified deviation over all runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fit3 {
    /// Contiguous curves in the polyline's original coordinate frame.
    pub curves: Vec<Curve3>,
    /// Two-way deviation, including the displacement onto each run's plane.
    pub approximation: Approximation,
}

/// Fits a sampled path with its original endpoints, within `tol` mm in both
/// directions. The closing vertex may be supplied explicitly or omitted.
///
/// At each step the longest certifiable circular span is preferred, with
/// observed straight runs retained as lines. Circle and sweep bounds skip
/// spans that cannot pass certification. At a join a center preserving the
/// previous tangent is tried first. Adjacent lines are merged if their combined
/// span still satisfies the bound. The result's approximation records the
/// maximum certified deviation in `normalization_error_mm`.
pub fn fit_arcs(points: &[Point2], closed: bool, tol: f64) -> Result<Contour2> {
    fit_arcs_impl(points, closed, tol, true)
}

fn fit_arcs_impl(points: &[Point2], closed: bool, tol: f64, prune: bool) -> Result<Contour2> {
    check_tolerance(tol, "arc fitting tolerance")?;
    if points.iter().any(|p| !p.is_finite()) {
        return Err(GeomError::NonFinite {
            what: "arc fitting point",
        }
        .into());
    }
    let mut points = points.to_vec();
    points.dedup();
    if points.len() < 2 {
        return Err(GeomError::Degenerate {
            what: "arc fitting polyline",
            value_mm: 0.0,
        }
        .into());
    }
    if closed && points.first() != points.last() {
        points.push(points[0]);
    }

    let bounds = (prune && tol > 0.0).then(|| ArcBounds::new(&points, tol));
    let mut pieces: Vec<Piece> = Vec::new();
    let mut start = 0;
    let last = points.len() - 1;
    while start < last {
        let straight_end = (start + 1..last)
            .find(|&i| !straight(points[i - 1], points[i], points[i + 1]))
            .unwrap_or(last);
        let before = pieces
            .last()
            .and_then(|piece| piece.segment.tangent_at(1.0).ok().map(|unit| unit.get()));
        // A run of at least two exactly collinear source segments establishes
        // a straight feature, including the vertex where curvature resumes.
        let arc_end = if tol > 0.0 && straight_end == start + 1 {
            let limit = bounds.as_ref().map_or(last, |b| b.end(&points, start));
            (start + 2..(last - 1).min(limit))
                .find(|&i| straight(points[i], points[i + 1], points[i + 2]))
                .unwrap_or(limit)
        } else {
            start + 1
        };
        let arc = (start + 2..=arc_end).rev().find_map(|end| {
            let outgoing = (end + 2 <= last
                && straight(points[end], points[end + 1], points[end + 2]))
            .then(|| points[end + 1] - points[end]);
            fit_arc(&points[start..=end], before, outgoing, tol).map(|fit| (end, fit))
        });
        let (end, (segment, error)) = arc.unwrap_or_else(|| {
            let segment = Seg2::Line {
                from: points[start],
                to: points[straight_end],
            };
            (straight_end, (segment, 0.0))
        });
        if let Some(previous) = pieces.last_mut()
            && matches!(previous.segment, Seg2::Line { .. })
            && matches!(segment, Seg2::Line { .. })
            && let Some((merged, bound)) = fit_line(&points[previous.start..=end], tol)
        {
            previous.segment = merged;
            previous.error = bound;
        } else {
            pieces.push(Piece {
                start,
                segment,
                error,
            });
        }
        start = end;
    }
    let deviation = pieces.iter().map(|piece| piece.error).fold(0.0, f64::max);
    let mut contour = Contour2::new(
        pieces.into_iter().map(|piece| piece.segment).collect(),
        closed,
        tol,
    )?;
    contour.approximation.normalization_error_mm = deviation;
    Ok(contour)
}

/// Fits lines and circular arcs to planar runs of a 3D polyline.
/// See [`fit_arcs_3d_reported`] for the deviation bound.
pub fn fit_arcs_3d(polyline: &Polyline3, plane_tol: f64, tol: f64) -> Result<Vec<Curve3>> {
    Ok(fit_arcs_3d_reported(polyline, plane_tol, tol)?.curves)
}

/// Fits each 3D run in its least-squares plane through the run endpoints.
/// Limiting both off-plane displacement (`plane_tol`) and total two-way
/// deviation (`tol`) keeps the fitted runs contiguous at exact input vertices.
/// A run with no certifiable fit is emitted as source line segments.
pub fn fit_arcs_3d_reported(polyline: &Polyline3, plane_tol: f64, tol: f64) -> Result<Fit3> {
    fit_arcs_3d_impl(polyline, plane_tol, tol, true)
}

fn fit_arcs_3d_impl(polyline: &Polyline3, plane_tol: f64, tol: f64, prune: bool) -> Result<Fit3> {
    check_tolerance(plane_tol, "arc fitting plane tolerance")?;
    check_tolerance(tol, "arc fitting tolerance")?;
    let points = polyline.points();
    let bounds = (prune && tol > 0.0).then(|| {
        // A candidate plane origin can be far from its witness. Bound
        // subtraction and dot-product roundoff at the scale of the full path.
        let scale = points
            .iter()
            .map(|p| p.abs().max_element())
            .fold(0.0, f64::max);
        let height_tol = tol.min(plane_tol) + 128.0 * f64::EPSILON * scale;
        end_bounds(points, |sample| outside_slab(sample, height_tol))
    });
    let mut curves = Vec::new();
    let mut error: f64 = 0.0;
    let last = points.len() - 1;
    let mut start = 0;
    while start < last {
        let run = if tol > 0.0 {
            let limit = bounds.as_ref().map_or(last, |b| b[start]);
            (start + 2..=limit).rev().find_map(|end| {
                fit_run(&points[start..=end], plane_tol, tol, prune).map(|fit| (end, fit))
            })
        } else {
            None
        };
        if let Some((end, (mut fitted, deviation))) = run {
            curves.append(&mut fitted);
            error = error.max(deviation);
            start = end;
        } else {
            curves.push(Curve3::line(points[start], points[start + 1])?);
            start += 1;
        }
    }
    Ok(Fit3 {
        curves,
        approximation: Approximation {
            normalization_error_mm: error,
            ..Approximation::default()
        },
    })
}

// A witness rejects any span containing all four of its points, regardless of
// the candidate's endpoints. Scan dyadic strides so longer-scale geometry can
// witness smooth paths. Inherit the suffix bound and stop once no new witness
// could shorten it. Missing a witness simply leaves more candidates to fit.
fn end_bounds<P: Copy>(points: &[P], violates: impl Fn([P; 4]) -> bool) -> Vec<usize> {
    let last = points.len() - 1;
    let mut bounds = vec![last; points.len()];
    let mut limit = last;
    for start in (0..last).rev() {
        let mut step = 1;
        while step <= (limit - start) / 3 {
            let end = start + 3 * step;
            if violates([
                points[start],
                points[start + step],
                points[start + 2 * step],
                points[end],
            ]) {
                limit = end - 1;
                break;
            }
            step *= 2;
        }
        bounds[start] = limit;
    }
    bounds
}

struct ArcBounds {
    ends: Vec<usize>,
    length: Vec<f64>,
    tol: f64,
}

impl ArcBounds {
    fn new(points: &[Point2], tol: f64) -> Self {
        let ends = end_bounds(points, |[a, b, c, d]| {
            circle_witness(a, b, c, tol).is_some_and(|w| w.excludes(d - a))
        });
        let mut length = Vec::with_capacity(points.len());
        length.push(0.0);
        let mut sum = 0.0;
        for pair in points.windows(2) {
            // A chord of the fitted circle is no longer than its subarc. Each
            // input chord adds at most two radial deviations and floating-point
            // error. The reserve in certify_arc gives R * 64 eps < tol and
            // bounds the radius, point subtraction and angle roundoff. Eight
            // tolerances per chord also cover the final sweep allowance.
            sum += (norm(pair[1] - pair[0]) - 8.0 * tol).max(0.0);
            length.push(sum);
        }
        Self { ends, length, tol }
    }

    fn end(&self, points: &[Point2], start: usize) -> usize {
        let mut limit = self.ends[start];
        let mut step = 1;
        while step <= (limit - start) / 2 {
            let witness_end = start + 2 * step;
            if let Some(witness) = circle_witness(
                points[start],
                points[start + step],
                points[witness_end],
                self.tol,
            ) {
                // For a witness anchored at the start, the fitted circle has
                // radius at most this bound. Its sweep is at most one turn.
                // Reserve for rounding in the accumulated positive lengths
                // and in the threshold addition. With an unrepresentable
                // length or radius the comparison naturally does no pruning.
                let sum_error = self.length[limit] * (8.0 * f64::EPSILON * points.len() as f64);
                let threshold =
                    self.length[start] + TAU * witness.radius * witness.scale + sum_error;
                if threshold.is_finite() && self.length[limit] > threshold {
                    limit = witness_end
                        + self.length[witness_end..=limit].partition_point(|&s| s <= threshold)
                        - 1;
                }
            }
            step *= 2;
        }
        limit
    }
}

// Bounds a possible circle's center and radius, using distances to three
// vertices. All calculations are relative to a, scaled to unit-sized chords.
struct CircleWitness {
    center: Vec2,
    radius: f64,
    movement: f64,
    tol: f64,
    scale: f64,
}

impl CircleWitness {
    fn excludes(&self, relative: Vec2) -> bool {
        let d = relative / self.scale;
        let margin = 256.0 * f64::EPSILON * (1.0 + norm(d) + self.radius);
        let radial_difference = (norm(d - self.center) - norm(self.center)).abs();
        radial_difference > 2.0 * (self.tol + self.movement) + margin
    }
}

fn circle_witness(a: Point2, b: Point2, c: Point2, tol: f64) -> Option<CircleWitness> {
    let u = b - a;
    let v = c - a;
    let scale = u.abs().max(v.abs()).max_element();
    if !(1e-100..=1e100).contains(&scale) {
        return None;
    }
    let coord = a.abs().max(b.abs()).max(c.abs()).max_element();
    // A passing certificate has radial error at most tol. Widen the
    // annulus for floating-point evaluation, including translated inputs.
    let tol = (2.0 * tol + 256.0 * f64::EPSILON * coord) / scale;
    let (u, v) = (u / scale, v / scale);
    let det = u.perp_dot(v);
    let det_lower = det.abs() - 64.0 * f64::EPSILON;
    if det_lower <= 0.0 {
        return None;
    }
    let inverse_bound = (norm(u) + norm(v) + 64.0 * f64::EPSILON) / det_lower;
    let factor = 2.0 * tol * inverse_bound;
    if !factor.is_finite() || factor >= 0.5 {
        return None;
    }

    // Let C be any possible center and r = |C|. Vertices of the span
    // are within tol of a common radius, so | |u-C| - r | <= 2*tol.
    // Squaring gives |u² - 2*u·C| <= 4*tol*(r+tol), likewise for v.
    // Inverting the rows u and v bounds the displacement from their exact
    // circumcenter by 2*tol*(r+tol)*inverse_bound. Solve that inequality
    // for r, including the observed residual of the computed circumcenter.
    let u_sq = u.length_squared();
    let v_sq = v.length_squared();
    let center = (u.perp() * v_sq - v.perp() * u_sq) / (2.0 * det);
    let roundoff = 256.0 * f64::EPSILON * (1.0 + norm(center));
    let residual = (u_sq - 2.0 * u.dot(center))
        .abs()
        .max((v_sq - 2.0 * v.dot(center)).abs())
        + roundoff;
    let reserve = inverse_bound * residual * 0.5;
    let radius = (norm(center) + factor * tol + reserve) / (1.0 - factor);
    let movement = factor * (radius + tol) + reserve;
    Some(CircleWitness {
        center,
        radius,
        movement,
        tol,
        scale,
    })
}

fn outside_slab([a, b, c, d]: [Point3; 4], tol: f64) -> bool {
    let (u, v, w) = (b - a, c - a, d - a);
    let scale = u.abs().max(v.abs()).max(w.abs()).max_element();
    if !(1e-100..=1e100).contains(&scale) {
        return false;
    }
    let (u, v, w) = (u / scale, v / scale, w / scale);
    let (vw, wu, uv) = (v.cross(w), w.cross(u), u.cross(v));
    // For any feasible unit normal, resolve the determinant along that
    // normal. The three height differences are each bounded by 2*tol.
    // The corresponding projected areas are bounded by these cross norms.
    let thickness = (2.0 * tol) / scale;
    let limit = thickness * (vw.length() + wu.length() + uv.length() + 64.0 * f64::EPSILON)
        + 512.0 * f64::EPSILON;
    u.dot(vw).abs() > limit
}

struct Piece {
    start: usize,
    segment: Seg2,
    error: f64,
}

fn check_tolerance(tol: f64, what: &'static str) -> Result<()> {
    if !tol.is_finite() {
        Err(GeomError::NonFinite { what }.into())
    } else if tol < 0.0 {
        Err(GeomError::OutOfRange {
            what,
            value: tol,
            min: 0.0,
            max: f64::MAX,
        }
        .into())
    } else {
        Ok(())
    }
}

fn straight(a: Point2, b: Point2, c: Point2) -> bool {
    let u = b - a;
    let v = c - b;
    let forward = (u / norm(u)).dot(v / norm(v));
    forward > 0.0 && orient(a, b, c) == 0.0
}

fn fit_line(points: &[Point2], tol: f64) -> Option<(Seg2, f64)> {
    let from = points[0];
    let to = *points.last()?;
    if from == to {
        return None;
    }
    let segment = Seg2::Line { from, to };
    if points.windows(3).all(|w| straight(w[0], w[1], w[2])) {
        return Some((segment, 0.0));
    }
    // Distance to a segment is convex. The vertex maximum encloses the
    // entire source chain. Its projection onto the output covers the segment
    // by continuity, since the source joins the two output endpoints.
    let mut error = 0.0_f64;
    let mut scale = 0.0_f64;
    for &p in points {
        let distance = norm(segment.closest_point(p) - p);
        if !distance.is_finite() {
            return None;
        }
        error = error.max(distance);
        scale = scale.max(p.abs().max_element());
    }
    let error = error + 32.0 * f64::EPSILON * scale;
    (error <= tol).then_some((segment, error))
}

fn fit_arc(
    points: &[Point2],
    incoming: Option<Vec2>,
    outgoing: Option<Vec2>,
    tol: f64,
) -> Option<(Seg2, f64)> {
    let from = points[0];
    let to = *points.last()?;
    let chord = to - from;
    let length = norm(chord);
    let scale = points
        .iter()
        .map(|&p| (p - from).abs().max_element())
        .fold(0.0, f64::max);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    if from == to {
        // Constrained circle fit, with the start vertex on the circle.
        let (mut xx, mut xy, mut yy, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for &p in points {
            let d = (p - from) / scale;
            let rhs = d.length_squared() * 0.5;
            xx += d.x * d.x;
            xy += d.x * d.y;
            yy += d.y * d.y;
            bx += d.x * rhs;
            by += d.y * rhs;
        }
        let determinant = xx.mul_add(yy, -xy * xy);
        if determinant <= f64::EPSILON * xx * yy {
            return None;
        }
        let center = from + (Vec2::new(bx * yy - by * xy, by * xx - bx * xy) / determinant) * scale;
        return certify_arc(points, center, tol);
    }
    if !length.is_finite() {
        return None;
    }
    let u = chord / length;
    let v = u.perp();
    let mid = from + chord * 0.5;
    let tangent_center = |t: Vec2, endpoint: Point2| {
        let turn = v.dot(t);
        (turn.abs() > f64::EPSILON * norm(t)).then(|| mid + v * (t.dot(endpoint - mid) / turn))
    };
    for (tangent, endpoint, fraction) in [(incoming, from, 0.0), (outgoing, to, 1.0)] {
        if let Some(t) = tangent
            && let Some(center) = tangent_center(t, endpoint)
            && let Some(fit) = certify_arc(points, center, tol)
            && fit
                .0
                .tangent_at(fraction)
                .is_ok_and(|tangent| tangent.get().dot(t) > 0.0)
        {
            return Some(fit);
        }
    }

    // Fit the center on the endpoint perpendicular bisector. Translate and
    // normalize first so the fit is insensitive to the chart's origin.
    let d = length / scale;
    let mut denominator = 0.0;
    let mut numerator = 0.0;
    let mut support = (0.0_f64, 0.0_f64);
    for &p in &points[1..points.len() - 1] {
        let delta = (p - from) / scale;
        let (x, y) = (delta.dot(u), delta.dot(v));
        let rhs = x.mul_add(x - d, y * y) * 0.5;
        numerator += y * rhs;
        denominator += y * y;
        if y.abs() > support.0.abs() {
            support = (y, rhs);
        }
    }
    if denominator <= 0.0 {
        return None;
    }
    [numerator / denominator, support.1 / support.0]
        .into_iter()
        .find_map(|h| certify_arc(points, mid + v * (h * scale), tol))
}

fn certify_arc(points: &[Point2], center: Point2, tol: f64) -> Option<(Seg2, f64)> {
    let from = points[0];
    let to = *points.last()?;
    let radius = norm(from - center);
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let end_radius = norm(to - center);
    let roundoff = 64.0
        * f64::EPSILON
        * from
            .abs()
            .max_element()
            .max(to.abs().max_element())
            .max(radius);
    let reserve = 2.0 * (end_radius - radius).abs() + roundoff;
    if reserve >= tol || !reserve.is_finite() {
        return None;
    }
    let mut sweep = 0.0_f64;
    let mut error = 0.0_f64;
    for w in points.windows(2) {
        let a = w[0] - center;
        let b = w[1] - center;
        let ra = norm(a);
        let rb = norm(b);
        if ra <= 0.0 || rb <= 0.0 || !ra.is_finite() || !rb.is_finite() {
            return None;
        }
        let ua = a / ra;
        let ub = b / rb;
        let turn = ua.perp_dot(ub).atan2(ua.dot(ub));
        if turn == 0.0 || turn.abs() >= PI || (sweep != 0.0 && turn.signum() != sweep.signum()) {
            return None;
        }
        sweep += turn;
        // The angular correspondence is monotone on a chord spanning less
        // than pi, and maps the whole chord onto its circular subarc. The
        // radial minimum is at the chord's point closest to the center. The
        // radial maximum is at one of the endpoints. These three values bound
        // the distance in both directions without sampling either curve.
        let chord = Seg2::Line {
            from: w[0],
            to: w[1],
        };
        let r_min = norm(chord.closest_point(center) - center);
        error = error
            .max((ra - radius).abs())
            .max((rb - radius).abs())
            .max((r_min - radius).abs());
        if error + reserve > tol {
            return None;
        }
    }
    let angle_roundoff = 16.0 * f64::EPSILON * points.len() as f64;
    if (from == to && (sweep.abs() - TAU).abs() > angle_roundoff)
        || (from != to && sweep.abs() >= TAU - angle_roundoff)
    {
        return None;
    }
    Some((
        Seg2::Arc {
            from,
            to,
            center,
            ccw: sweep > 0.0,
        },
        error + reserve,
    ))
}

struct Plane {
    origin: Point3,
    x: Vec3,
    y: Vec3,
    normal: Unit3,
}

impl Plane {
    fn through_endpoints(points: &[Point3]) -> Option<Self> {
        let origin = points[0];
        let end = *points.last()?;
        let scale = points
            .iter()
            .map(|&p| (p - origin).abs().max_element())
            .fold(0.0, f64::max);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        if origin != end {
            let x = Unit3::new((end - origin) / (end - origin).abs().max_element())?;
            let (u, v) = x.any_orthonormal_pair();
            let (u, v) = (u.get(), v.get());
            let (mut uu, mut uv, mut vv) = (0.0, 0.0, 0.0);
            for &p in points {
                let d = (p - origin) / scale;
                let (a, b) = (d.dot(u), d.dot(v));
                uu += a * a;
                uv += a * b;
                vv += b * b;
            }
            let angle = 0.5 * (2.0 * uv).atan2(uu - vv);
            let (sin, cos) = angle.sin_cos();
            let normal = Unit3::new(u * -sin + v * cos)?;
            let x = x.get();
            return Some(Self {
                origin,
                x,
                y: normal.get().cross(x),
                normal,
            });
        }
        let mut covariance = [[0.0; 3]; 3];
        for &p in points {
            let d = (p - origin) / scale;
            for (i, row) in covariance.iter_mut().enumerate() {
                for (j, entry) in row.iter_mut().enumerate() {
                    *entry += d[i] * d[j];
                }
            }
        }
        let normal = least_eigenvector(covariance)?;
        let (x, y) = normal.any_orthonormal_pair();
        Some(Self {
            origin,
            normal,
            x: x.get(),
            y: y.get(),
        })
    }

    fn project(&self, p: Point3) -> Point2 {
        let d = p - self.origin;
        Point2::new(d.dot(self.x), d.dot(self.y))
    }

    fn lift(&self, p: Point2) -> Point3 {
        self.origin + (self.x * p.x + self.y * p.y)
    }
}

// Symmetric 3x3 Jacobi diagonalization. Only closed runs need the full solve:
// the two distinct endpoints of an open run already determine one axis.
fn least_eigenvector(mut a: [[f64; 3]; 3]) -> Option<Unit3> {
    let mut eigenvectors = [Vec3::X, Vec3::Y, Vec3::Z];
    for _ in 0..12 {
        for (i, j, k) in [(0, 1, 2), (0, 2, 1), (1, 2, 0)] {
            let cross = a[i][j];
            if cross.abs() <= f64::EPSILON * (a[i][i].abs() + a[j][j].abs()) {
                continue;
            }
            let angle = 0.5 * (2.0 * cross).atan2(a[i][i] - a[j][j]);
            let (s, c) = angle.sin_cos();
            let (x, y) = (a[i][i], a[j][j]);
            a[i][i] = c * c * x + 2.0 * c * s * cross + s * s * y;
            a[j][j] = s * s * x - 2.0 * c * s * cross + c * c * y;
            a[i][j] = 0.0;
            a[j][i] = 0.0;
            let (x, y) = (a[k][i], a[k][j]);
            a[k][i] = c * x + s * y;
            a[k][j] = c * y - s * x;
            a[i][k] = a[k][i];
            a[j][k] = a[k][j];
            let (x, y) = (eigenvectors[i], eigenvectors[j]);
            eigenvectors[i] = c * x + s * y;
            eigenvectors[j] = c * y - s * x;
        }
    }
    let i = (0..3).min_by(|&i, &j| a[i][i].total_cmp(&a[j][j]))?;
    Unit3::new(eigenvectors[i])
}

fn fit_run(points: &[Point3], plane_tol: f64, tol: f64, prune: bool) -> Option<(Vec<Curve3>, f64)> {
    let plane = Plane::through_endpoints(points)?;
    let closed = points.first() == points.last();
    let mut projected = Vec::with_capacity(points.len());
    let mut height = 0.0_f64;
    let mut scale = 0.0_f64;
    for &p in points {
        let d = p - plane.origin;
        height = height.max(d.dot(plane.normal.get()).abs());
        scale = scale.max(p.abs().max_element()).max(d.abs().max_element());
        projected.push(plane.project(p));
    }
    if height > plane_tol || height >= tol {
        return None;
    }
    let reserve = 128.0 * f64::EPSILON * scale;
    let budget = tol - reserve;
    if !budget.is_finite() || budget <= height {
        return None;
    }
    let planar_budget = ((1.0 - height / budget) * (1.0 + height / budget)).sqrt() * budget;
    let fit = fit_arcs_impl(&projected, closed, planar_budget, prune).ok()?;
    if fit.segments().len() == points.len() - 1
        && fit
            .segments()
            .iter()
            .all(|s| matches!(s, Seg2::Line { .. }))
    {
        let lines = points
            .windows(2)
            .map(|w| Curve3::line(w[0], w[1]))
            .collect::<std::result::Result<Vec<_>, _>>()
            .ok()?;
        return Some((lines, 0.0));
    }
    let mut curves = Vec::with_capacity(fit.segments().len());
    for (i, segment) in fit.segments().iter().enumerate() {
        let from = if i == 0 {
            points[0]
        } else {
            plane.lift(segment.from())
        };
        let to = if i + 1 == fit.segments().len() {
            *points.last()?
        } else {
            plane.lift(segment.to())
        };
        let curve = match *segment {
            Seg2::Line { .. } => Curve3::line(from, to).ok()?,
            Seg2::Arc { center, ccw, .. } => Curve3::Arc {
                from,
                to,
                center: plane.lift(center),
                normal: if ccw { plane.normal } else { -plane.normal },
            },
        };
        curve.validate(reserve).ok()?;
        curves.push(curve);
    }
    let error = fit.approximation().normalization_error_mm.hypot(height) + reserve;
    (error <= tol).then_some((curves, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::RngSeed;

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 128,
            rng_seed: RngSeed::Fixed(0x6226_d79a),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn witnesses_keep_the_same_longest_fit_as_exhaustive_search(
            samples in prop::collection::vec((-1.0..1.0, -1.0..1.0, -1.0..1.0), 4..46),
            scale in 0.25_f64..8.0,
            tol in 0.0001..0.12,
            plane_tol in 0.0001..0.12,
            closed: bool,
            reverse: bool,
        ) {
            for mode in 0..3 {
                let mut points: Vec<Point3> = Vec::new();
                for (i, &(u, v, w)) in samples.iter().enumerate() {
                    let t = i as f64 * if closed { TAU / samples.len() as f64 } else { 0.3 };
                    let p = match mode {
                        0 => Point3::new(t, u, v * 0.01),
                        1 => Point3::new(t.cos(), t.sin(), t * 0.13 + w * 0.007),
                        _ => Point3::new(t.cos(), t.sin(), 0.0)
                            * (1.0 + u * tol * 0.13),
                    };
                    points.push(Point3::new(11.0, -19.0, 3.5) + scale * p);
                }
                if reverse {
                    points.reverse();
                }
                let points2: Vec<_> = points.iter().map(|p| p.truncate()).collect();
                let pruned = fit_arcs_impl(&points2, closed, tol, true);
                let all = fit_arcs_impl(&points2, closed, tol, false);
                prop_assert_eq!(serde_json::to_vec(&pruned).unwrap(), serde_json::to_vec(&all).unwrap());

                if closed {
                    points.push(points[0]);
                }
                let points3 = Polyline3::new(points).unwrap();
                let pruned = fit_arcs_3d_impl(&points3, plane_tol, tol, true);
                let all = fit_arcs_3d_impl(&points3, plane_tol, tol, false);
                prop_assert_eq!(serde_json::to_vec(&pruned).unwrap(), serde_json::to_vec(&all).unwrap());
            }
        }
    }
}
