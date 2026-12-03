// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted bulge and chord conversion from camlib src/planar.rs and
// point/segment projection from src/geometry.rs at d05c0df. See LICENSE.camlib.md.

use super::{Approximation, Plane2dError, Result, check_tolerance};
use crate::{
    Aabb2, Chart, Curve3, GeomError, Part, Point2, Point3, PointIn, Polyline2, Rigid, Unit2, Unit3,
    UnitIn, Vec2,
};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

const MAX_SAMPLES: usize = 1_000_000;

/// A directed straight or circular segment in a chart.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seg2 {
    /// A straight segment.
    Line {
        /// Start point.
        from: Point2,
        /// End point.
        to: Point2,
    },
    /// A circular segment with a sweep in (0, 2π]. Equal endpoints encode a full circle.
    Arc {
        /// Start point.
        from: Point2,
        /// End point.
        to: Point2,
        /// Circle center.
        center: Point2,
        /// Counterclockwise traversal when true.
        ccw: bool,
    },
}

impl Seg2 {
    /// Start point.
    pub fn from(self) -> Point2 {
        match self {
            Self::Line { from, .. } | Self::Arc { from, .. } => from,
        }
    }

    /// End point.
    pub fn to(self) -> Point2 {
        match self {
            Self::Line { to, .. } | Self::Arc { to, .. } => to,
        }
    }

    /// Signed sweep of an arc in radians, and zero for a line.
    pub fn sweep(self) -> f64 {
        match self {
            Self::Line { .. } => 0.0,
            Self::Arc {
                from,
                to,
                center,
                ccw,
            } => {
                let signed = if from == to {
                    TAU
                } else {
                    directed_angle(from - center, to - center, ccw)
                };
                if ccw { signed } else { -signed }
            }
        }
    }

    /// Length in millimetres.
    pub fn length(self) -> f64 {
        match self {
            Self::Line { from, to } => norm(to - from),
            Self::Arc { from, center, .. } => norm(from - center) * self.sweep().abs(),
        }
    }

    pub(super) fn validate(self, tol: f64) -> Result<()> {
        if !self.from().is_finite() || !self.to().is_finite() {
            return Err(GeomError::NonFinite {
                what: "planar endpoint",
            }
            .into());
        }
        if let Self::Arc {
            from, to, center, ..
        } = self
        {
            let start_mm = norm(from - center);
            let end_mm = norm(to - center);
            let extent = center.abs() + Vec2::splat(start_mm);
            if !extent.is_finite() || !end_mm.is_finite() {
                return Err(GeomError::NonFinite { what: "planar arc" }.into());
            }
            if end_mm == 0.0 || (start_mm - end_mm).abs() > tol {
                return Err(GeomError::RadiusMismatch { start_mm, end_mm }.into());
            }
        }
        let length = self.length();
        if !length.is_finite() {
            return Err(GeomError::NonFinite {
                what: "planar segment length",
            }
            .into());
        }
        if length == 0.0 {
            return Err(GeomError::Degenerate {
                what: "planar segment",
                value_mm: length,
            }
            .into());
        }
        Ok(())
    }

    pub(super) fn roundoff(self) -> f64 {
        let center_scale = match self {
            Self::Arc { center, .. } => center.abs().max_element(),
            Self::Line { .. } => 0.0,
        };
        center_scale
            .max(self.from().abs().max_element())
            .max(self.to().abs().max_element())
            .max(1.0)
            * (32.0 * f64::EPSILON)
    }

    /// Evaluates a clamped fractional parameter, with NaN selecting the start.
    pub fn point_at(self, fraction: f64) -> Point2 {
        if fraction.is_nan() || fraction <= 0.0 {
            return self.from();
        }
        if fraction >= 1.0 {
            return self.to();
        }
        match self {
            Self::Line { from, to } => from + (to - from) * fraction,
            Self::Arc { from, center, .. } => {
                let radial = from - center;
                let angle = self.sweep() * fraction;
                let half_sine = (0.5 * angle).sin();
                from + radial * (-2.0 * half_sine * half_sine) + radial.perp() * angle.sin()
            }
        }
    }

    /// Unit tangent at a clamped fractional parameter.
    pub fn tangent_at(self, fraction: f64) -> Result<Unit2> {
        let tangent = match self {
            Self::Line { from, to } => to - from,
            Self::Arc { center, ccw, .. } => {
                let radial = self.point_at(fraction) - center;
                if ccw { radial.perp() } else { -radial.perp() }
            }
        };
        Unit2::new(tangent / norm(tangent)).ok_or_else(|| {
            GeomError::Degenerate {
                what: "planar segment tangent",
                value_mm: 0.0,
            }
            .into()
        })
    }

    /// Closest point to `p`, with equidistant choices resolved in traversal order.
    pub fn closest_point(self, p: Point2) -> Point2 {
        match self {
            Self::Line { from, to } => line_closest(p, from, to),
            Self::Arc {
                from,
                to,
                center,
                ccw,
            } => {
                let d = p - center;
                let length = norm(d);
                let end = if norm(p - from) <= norm(p - to) {
                    from
                } else {
                    to
                };
                let angle = directed_angle(from - center, d, ccw);
                let sweep = self.sweep().abs();
                if length > 0.0 && angle <= sweep {
                    let projected = if sweep < 1e-3 {
                        self.point_at(angle / sweep)
                    } else {
                        center + (d / length) * norm(from - center)
                    };
                    if norm(p - projected) < norm(p - end) {
                        return projected;
                    }
                }
                end
            }
        }
    }

    /// Segment with reversed direction.
    pub fn reversed(self) -> Self {
        match self {
            Self::Line { from, to } => Self::Line { from: to, to: from },
            Self::Arc {
                from,
                to,
                center,
                ccw,
            } => Self::Arc {
                from: to,
                to: from,
                center,
                ccw: !ccw,
            },
        }
    }

    pub(super) fn bounds(self) -> Aabb2 {
        let mut bounds = Aabb2::from_points([self.from(), self.to()]);
        if let Self::Arc {
            from, center, ccw, ..
        } = self
        {
            let radial = from - center;
            let sweep = self.sweep().abs();
            for axis in [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y] {
                let angle = directed_angle(radial, axis, ccw);
                if angle < sweep {
                    let point = if sweep < 1e-3 {
                        self.point_at(angle / sweep)
                    } else {
                        center + axis * norm(radial)
                    };
                    bounds.include_point(point);
                }
            }
        }
        bounds
    }

    pub(super) fn winding(self, p: Point2) -> i32 {
        match self {
            Self::Line { from, to } => {
                if p.x > from.x.max(to.x) {
                    return 0;
                }
                let turn = super::constructed::orient(from, to, p);
                if from.y <= p.y && p.y < to.y && turn > 0.0 {
                    1
                } else if to.y <= p.y && p.y < from.y && turn < 0.0 {
                    -1
                } else {
                    0
                }
            }
            Self::Arc { center, ccw, .. } => ArcWinding::new(self, center, ccw).at(self, p),
        }
    }
}

/// Query-independent portions of a circular segment's ray crossings.
#[derive(Debug)]
pub(super) struct ArcWinding {
    center: Point2,
    radius: f64,
    sweep: f64,
    cuts: [(f64, f64); 4],
    crossing_sides: [f64; 3],
}

impl ArcWinding {
    pub(super) fn new(arc: Seg2, center: Point2, ccw: bool) -> Self {
        let from = arc.from();
        let to = arc.to();
        let radial = from - center;
        let sweep = arc.sweep().abs();
        // The half-open ray crossing rule is applied on monotone y
        // intervals. Splitting at extrema makes tangencies cancel.
        let mut cuts = [(0.0, from.y), (sweep, to.y), (sweep, to.y), (sweep, to.y)];
        for (i, axis) in [Vec2::Y, Vec2::NEG_Y].into_iter().enumerate() {
            let angle = directed_angle(radial, axis, ccw);
            if angle > 0.0 && angle < sweep {
                cuts[i + 2] = (angle, arc.point_at(angle / sweep).y);
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let crossing_sides = std::array::from_fn(|i| {
            let [(a, y0), (b, y1)] = [cuts[i], cuts[i + 1]];
            if sweep <= 4e-8 || y0 == y1 {
                return 0.0;
            }
            let middle = if ccw { 0.5 * (a + b) } else { -0.5 * (a + b) };
            rotate(radial, middle).x
        });
        Self {
            center,
            radius: norm(radial),
            sweep,
            cuts,
            crossing_sides,
        }
    }

    pub(super) fn at(&self, arc: Seg2, p: Point2) -> i32 {
        let dy = (p.y - self.center.y).abs();
        let x = (self.radius - dy).max(0.0).sqrt() * (self.radius + dy).sqrt();
        self.cuts
            .windows(2)
            .zip(self.crossing_sides)
            .map(|(w, side)| {
                let [(a, y0), (b, y1)] = [w[0], w[1]];
                let sign = if y0 <= p.y && p.y < y1 {
                    1
                } else if y1 <= p.y && p.y < y0 {
                    -1
                } else {
                    return 0;
                };
                if self.sweep <= 4e-8 {
                    // Radius minus ray height can lose a shallow arc's
                    // whole sagitta. Solve on this monotone span.
                    let mut lo = a / self.sweep;
                    let mut hi = b / self.sweep;
                    for _ in 0..52 {
                        let mid = (lo + hi) * 0.5;
                        if (arc.point_at(mid).y < p.y) == (sign > 0) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    if p.x < arc.point_at((lo + hi) * 0.5).x {
                        sign
                    } else {
                        0
                    }
                } else if p.x - self.center.x < x.copysign(side) {
                    sign
                } else {
                    0
                }
            })
            .sum()
    }
}

/// A chordal approximation of a contour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Flattened2 {
    /// Polyline in traversal order.
    pub polyline: Polyline2,
    /// Accumulated approximation, including the measured maximum sagitta.
    pub approximation: Approximation,
}

/// A connected, nonempty line/arc chain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ContourData")]
pub struct Contour2 {
    segments: Vec<Seg2>,
    closed: bool,
    pub(super) approximation: Approximation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContourData {
    segments: Vec<Seg2>,
    closed: bool,
    #[serde(default)]
    approximation: Approximation,
}

impl TryFrom<ContourData> for Contour2 {
    type Error = Plane2dError;

    fn try_from(data: ContourData) -> Result<Self> {
        if !data.approximation.valid() {
            return Err(Plane2dError::Resolution("invalid contour approximation"));
        }
        let result = Self {
            segments: data.segments,
            closed: data.closed,
            approximation: data.approximation,
        };
        result.validate(result.roundoff())?;
        // Serialized values must preserve the connected chain invariant.
        result.validate_joins(0.0)?;
        Ok(result)
    }
}

impl Contour2 {
    /// Builds a chain and reconciles joins within `tol` in millimetres.
    /// Arc centers can move within `tol` to reconcile small radius discrepancies.
    /// The geometric effect of reconciliation is reported in the approximation.
    pub fn new(segments: Vec<Seg2>, closed: bool, tol: f64) -> Result<Self> {
        let mut contour = Self {
            segments,
            closed,
            approximation: Approximation::default(),
        };
        contour.validate(tol)?;
        let mut previous = contour.segments[0].from();
        let first = previous;
        let last = contour.segments.len() - 1;
        let mut error: f64 = 0.0;
        for (i, seg) in contour.segments.iter_mut().enumerate() {
            let to = if closed && i == last { first } else { seg.to() };
            let (adjusted, change) = reconcile(*seg, previous, to, tol)?;
            error = error.max(change);
            *seg = adjusted;
            previous = to;
        }
        contour.validate(tol.max(contour.roundoff()))?;
        contour.approximation.normalization_error_mm = error;
        if !contour.approximation.valid() {
            return Err(Plane2dError::Resolution(
                "arc or join displacement is not representable",
            ));
        }
        Ok(contour)
    }

    /// Imports `[x, y, bulge]` vertices. Closed input omits the repeated start.
    /// The final bulge of open input is zero.
    pub fn from_bulges(vertices: &[[f64; 3]], closed: bool, tol: f64) -> Result<Self> {
        if vertices.len() < 2 || (!closed && vertices.last().is_some_and(|v| v[2] != 0.0)) {
            return Err(Plane2dError::Topology("invalid bulge chain endpoints"));
        }
        if vertices.iter().flatten().any(|x| !x.is_finite()) {
            return Err(GeomError::NonFinite {
                what: "bulge vertex",
            }
            .into());
        }
        let count = vertices.len() - usize::from(!closed);
        let mut segments = Vec::with_capacity(count);
        for (i, &[x, y, bulge]) in vertices[..count].iter().enumerate() {
            let [u, v, _] = vertices[(i + 1) % vertices.len()];
            let from = Point2::new(x, y);
            let to = Point2::new(u, v);
            let seg = if bulge == 0.0 {
                Seg2::Line { from, to }
            } else {
                let chord = to - from;
                let center = from + chord * 0.5 + chord.perp() * (0.25 / bulge - 0.25 * bulge);
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw: bulge > 0.0,
                }
            };
            segments.push(seg);
        }
        Self::new(segments, closed, tol)
    }

    /// Exports bulge vertices. Arcs over π are split for compatibility with Cavalier.
    pub fn to_bulges(&self) -> Vec<[f64; 3]> {
        let mut vertices = Vec::with_capacity(self.segments.len() + 1);
        for &seg in &self.segments {
            let sweep = seg.sweep();
            let from = seg.from();
            if sweep.abs() <= PI {
                vertices.push([from.x, from.y, bulge(sweep)]);
            } else {
                let middle = if let Seg2::Arc {
                    from, to, center, ..
                } = seg
                {
                    if from == to {
                        center + (center - from)
                    } else {
                        seg.point_at(0.5)
                    }
                } else {
                    seg.point_at(0.5)
                };
                let half = bulge(0.5 * sweep);
                vertices.extend([[from.x, from.y, half], [middle.x, middle.y, half]]);
            }
        }
        if !self.closed {
            let end = self.segments[self.segments.len() - 1].to();
            vertices.push([end.x, end.y, 0.0]);
        }
        vertices
    }

    /// Ordered chain segments.
    pub fn segments(&self) -> &[Seg2] {
        &self.segments
    }

    /// Whether the chain encloses one or more signed lobes.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Recorded fitting or endpoint reconciliation, in millimetres.
    pub fn approximation(&self) -> Approximation {
        self.approximation
    }

    pub(super) fn with_source_approximation(mut self, source: Approximation) -> Result<Self> {
        self.approximation.chord_error_mm += source.chord_error_mm;
        self.approximation.quantization_grid_mm += source.quantization_grid_mm;
        self.approximation.normalization_error_mm += source.normalization_error_mm;
        if !self.approximation.valid() {
            return Err(Plane2dError::Resolution(
                "contour approximation is not representable",
            ));
        }
        Ok(self)
    }

    /// Total length in millimetres.
    pub fn length(&self) -> f64 {
        self.segments.iter().map(|s| s.length()).sum()
    }

    fn at(&self, s: f64) -> (Seg2, f64) {
        let mut remaining = if s.is_nan() { 0.0 } else { s.max(0.0) };
        for (i, &seg) in self.segments.iter().enumerate() {
            let len = seg.length();
            if remaining < len || i + 1 == self.segments.len() {
                return (seg, (remaining / len).min(1.0));
            }
            remaining -= len;
        }
        unreachable!("validated nonempty contour");
    }

    /// Point at arc length `s`, clamped to the chain.
    pub fn point_at(&self, s: f64) -> Point2 {
        let (seg, t) = self.at(s);
        seg.point_at(t)
    }

    /// Tangent at arc length `s`, using the outgoing segment at interior joints.
    pub fn tangent_at(&self, s: f64) -> Result<Unit2> {
        let (seg, t) = self.at(s);
        seg.tangent_at(t)
    }

    /// Signed area using exact circular sectors. Open chains use a closing chord.
    pub fn signed_area(&self) -> f64 {
        let origin = self.segments[0].from();
        0.5 * self
            .segments
            .iter()
            .map(|&seg| {
                let cross = (seg.from() - origin).perp_dot(seg.to() - origin);
                match seg {
                    Seg2::Line { .. } => cross,
                    Seg2::Arc { from, center, .. } => {
                        let a = seg.sweep();
                        let r = norm(from - center);
                        // Avoid cancellation for small arc segments.
                        let sector = if a.abs() < 0.01 {
                            a.powi(3) * (1.0 / 6.0 - a * a / 120.0 + a.powi(4) / 5040.0)
                        } else {
                            a - a.sin()
                        };
                        cross + (r * sector) * r
                    }
                }
            })
            .sum::<f64>()
    }

    /// Whether the signed area is positive.
    pub fn is_ccw(&self) -> bool {
        self.signed_area() > 0.0
    }

    /// Copies the chain in reverse traversal order.
    pub fn reversed(&self) -> Self {
        Self {
            segments: self.segments.iter().rev().map(|s| s.reversed()).collect(),
            ..self.clone()
        }
    }

    /// Bounding box including circular extrema.
    pub fn bounds(&self) -> Aabb2 {
        self.segments
            .iter()
            .fold(Aabb2::empty(), |b, s| b.union(&s.bounds()))
    }

    /// Chords with maximum sagitta `tol` on the reconciled contour, up to
    /// floating-point roundoff. A closed result repeats its start.
    pub fn flatten(&self, tol: f64) -> Result<Polyline2> {
        Ok(self.flatten_reported(tol)?.polyline)
    }

    /// Flattens and reports the accumulated chord and input approximation.
    pub fn flatten_reported(&self, tol: f64) -> Result<Flattened2> {
        let (points, sagitta) = self.sample(tol, f64::INFINITY)?;
        let mut approximation = self.approximation;
        approximation.chord_error_mm += sagitta;
        if !approximation.valid() {
            return Err(Plane2dError::Resolution(
                "flattening approximation is not representable",
            ));
        }
        Ok(Flattened2 {
            polyline: Polyline2::new(points)?,
            approximation,
        })
    }

    // Returns the actual largest sagitta. A spacing limit also subdivides lines.
    pub(super) fn sample(&self, tol: f64, spacing: f64) -> Result<(Vec<Point2>, f64)> {
        check_tolerance(tol)?;
        let mut points = vec![self.segments[0].from()];
        let mut deviation: f64 = 0.0;
        for &segment in &self.segments {
            let mut count = (segment.length() / spacing).ceil().max(1.0);
            if let Seg2::Arc { from, center, .. } = segment {
                let radius = norm(from - center);
                let step = if tol >= radius {
                    PI
                } else {
                    4.0 * (FRAC_1_SQRT_2 * (tol.sqrt() / radius.sqrt())).asin()
                };
                count = count.max((segment.sweep().abs() / step).ceil());
                let sine = (segment.sweep() / (4.0 * count)).sin();
                deviation = deviation.max(radius * (2.0 * sine * sine));
            }
            if !count.is_finite() || count > (MAX_SAMPLES - points.len()) as f64 {
                return Err(Plane2dError::Resolution(
                    "chord sampling exceeds one million points",
                ));
            }
            points.extend((1..=count as usize).map(|i| segment.point_at(i as f64 / count)));
        }
        Ok((points, deviation))
    }

    /// Closest point on the chain.
    pub fn closest_point(&self, p: Point2) -> Point2 {
        self.segments
            .iter()
            .map(|s| s.closest_point(p))
            .min_by(|a, b| norm(*a - p).total_cmp(&norm(*b - p)))
            .unwrap_or(self.segments[0].from())
    }

    /// Signed winding about a point away from the boundary. Open chains use a closing chord.
    pub fn winding_number(&self, p: Point2) -> i32 {
        if !p.is_finite() || !box_contains(self.bounds(), p) {
            return 0;
        }
        let winding = self.segments.iter().map(|s| s.winding(p)).sum::<i32>();
        if self.closed {
            winding
        } else {
            winding
                + Seg2::Line {
                    from: self.segments[self.segments.len() - 1].to(),
                    to: self.segments[0].from(),
                }
                .winding(p)
        }
    }

    /// Checks finite geometry, nonzero lengths, compatible radii and joins.
    pub fn validate(&self, tol: f64) -> Result<()> {
        check_tolerance(tol)?;
        if self.segments.is_empty() {
            return Err(Plane2dError::Topology("empty contour"));
        }
        for &seg in &self.segments {
            seg.validate(tol)?;
        }
        if !self.length().is_finite() || !self.signed_area().is_finite() {
            return Err(GeomError::NonFinite {
                what: "planar contour measure",
            }
            .into());
        }
        self.validate_joins(tol)
    }

    fn validate_joins(&self, tol: f64) -> Result<()> {
        let n = self.segments.len();
        for i in 0..n - usize::from(!self.closed) {
            if norm(self.segments[i].to() - self.segments[(i + 1) % n].from()) > tol {
                return Err(Plane2dError::Topology(
                    "contour endpoints do not join within tolerance",
                ));
            }
        }
        Ok(())
    }

    /// Lifts the chart segments at constant chart depth into the part frame.
    pub fn to_curves3(&self, transform: &Rigid<Chart, Part>, z: f64) -> Vec<Curve3> {
        let point = |p: Point2| {
            transform
                .apply_point(PointIn::new(Point3::new(p.x, p.y, z)))
                .into_inner()
        };
        self.segments
            .iter()
            .map(|&s| match s {
                Seg2::Line { from, to } => Curve3::Line {
                    from: point(from),
                    to: point(to),
                },
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw,
                } => Curve3::Arc {
                    from: point(from),
                    to: point(to),
                    center: point(center),
                    normal: transform
                        .apply_unit(UnitIn::new(if ccw { Unit3::Z } else { Unit3::NEG_Z }))
                        .into_inner(),
                },
            })
            .collect()
    }

    pub(super) fn roundoff(&self) -> f64 {
        self.segments
            .iter()
            .map(|s| s.roundoff())
            .fold(32.0 * f64::EPSILON, f64::max)
    }

    pub(super) fn canonicalize(&mut self, ccw: bool) {
        if self.is_ccw() != ccw {
            *self = self.reversed();
        }
        let single = self.segments.len() == 1;
        for seg in &mut self.segments {
            *seg = match *seg {
                Seg2::Line { from, to } => Seg2::Line {
                    from: clean(from),
                    to: clean(to),
                },
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw,
                } => {
                    let center = clean(center);
                    let (from, to) = if from == to && single {
                        let seam = clean(circle_seam(center, norm(from - center)).unwrap_or(from));
                        (seam, seam)
                    } else {
                        (clean(from), clean(to))
                    };
                    Seg2::Arc {
                        from,
                        to,
                        center,
                        ccw,
                    }
                }
            };
        }
        if let Some((start, _)) = self
            .segments
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| seg_order(a, b))
        {
            self.segments.rotate_left(start);
        }
    }
}

fn reconcile(seg: Seg2, from: Point2, to: Point2, tol: f64) -> Result<(Seg2, f64)> {
    let start_shift = norm(from - seg.from());
    let end_shift = norm(to - seg.to());
    let Seg2::Arc {
        mut center, ccw, ..
    } = seg
    else {
        return Ok((Seg2::Line { from, to }, start_shift.max(end_shift)));
    };
    let original_radius = norm(seg.from() - center);
    let start = from - center;
    let end = to - center;
    let r1 = norm(start);
    let r2 = norm(end);
    let scale = center
        .abs()
        .max(from.abs())
        .max(to.abs())
        .max_element()
        .max(r1);
    let roundoff = (32.0 * f64::EPSILON) * scale;
    let mut center_shift = 0.0;
    if from != to && (r1 - r2).abs() > roundoff {
        let chord = to - from;
        let axis = chord / norm(chord);
        let shift = ((start + end) * 0.5).dot(axis);
        if !shift.is_finite() || shift.abs() > tol {
            return Err(Plane2dError::Resolution(
                "arc center cannot reconcile endpoint radii within tolerance",
            ));
        }
        center += axis * shift;
        center_shift = shift.abs();
    }
    let adjusted = Seg2::Arc {
        from,
        to,
        center,
        ccw,
    };
    if (from == to) != (seg.from() == seg.to()) {
        return Err(Plane2dError::Topology(
            "join snap changes full-circle closure",
        ));
    }
    let sweep_shift = (adjusted.sweep() - seg.sweep()).abs();
    if sweep_shift > PI {
        return Err(Plane2dError::Topology(
            "join snap changes the arc sweep branch",
        ));
    }
    if (norm(from - center) - norm(to - center)).abs() > roundoff {
        return Err(Plane2dError::Resolution(
            "arc center reconciliation did not resolve the endpoint radii",
        ));
    }
    // Write the arc relative to its start as (rotation(t) - I) * radial.
    // Changes in center and radial direction are amplified by at most two;
    // the additional angle change moves the curve by at most radius * angle.
    let displacement = if start_shift == 0.0 && end_shift == 0.0 && center_shift == 0.0 {
        0.0
    } else {
        (3.0 * start_shift + 2.0 * center_shift + original_radius * sweep_shift).max(end_shift)
    };
    Ok((adjusted, displacement))
}

pub(super) fn circle_seam(center: Point2, radius: f64) -> Option<Point2> {
    [Vec2::NEG_X, Vec2::NEG_Y, Vec2::X, Vec2::Y]
        .into_iter()
        .map(|axis| center + axis * radius)
        .find(|&p| p.is_finite() && p != center)
}

fn clean(p: Point2) -> Point2 {
    p + Vec2::ZERO
}

pub(super) fn point_order(a: Point2, b: Point2) -> Ordering {
    a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
}

fn seg_order(a: &Seg2, b: &Seg2) -> Ordering {
    point_order(a.from(), b.from())
        .then(point_order(a.to(), b.to()))
        .then_with(|| match (*a, *b) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => Ordering::Equal,
            (Seg2::Line { .. }, _) => Ordering::Less,
            (_, Seg2::Line { .. }) => Ordering::Greater,
            (
                Seg2::Arc {
                    center: c, ccw: u, ..
                },
                Seg2::Arc {
                    center: d, ccw: v, ..
                },
            ) => point_order(c, d).then(u.cmp(&v)),
        })
}

pub(super) fn contour_order(a: &Contour2, b: &Contour2) -> Ordering {
    for (s, t) in a.segments.iter().zip(&b.segments) {
        let order = seg_order(s, t);
        if !order.is_eq() {
            return order;
        }
    }
    a.segments.len().cmp(&b.segments.len())
}

pub(super) fn box_contains(b: Aabb2, p: Point2) -> bool {
    p.cmpge(b.min).all() && p.cmple(b.max).all()
}

pub(super) fn norm(v: Vec2) -> f64 {
    v.x.hypot(v.y)
}

pub(super) fn directed_angle(a: Vec2, b: Vec2, ccw: bool) -> f64 {
    let a = a / norm(a);
    let b = b / norm(b);
    let cross = a.perp_dot(b);
    let angle = (if ccw { cross } else { -cross }).atan2(a.dot(b));
    if angle < 0.0 { TAU + angle } else { angle }
}

fn rotate(v: Vec2, angle: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    v * cos + v.perp() * sin
}

fn bulge(sweep: f64) -> f64 {
    if sweep.abs() == PI {
        sweep.signum()
    } else {
        (sweep * 0.25).tan()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LineProjection {
    start: Point2,
    direction: Vec2,
    unit: Vec2,
    length: f64,
}

impl LineProjection {
    pub(super) fn new(start: Point2, end: Point2) -> Self {
        let direction = end - start;
        let length = norm(direction);
        let unit = if length == 0.0 {
            Vec2::ZERO
        } else {
            direction / length
        };
        Self {
            start,
            direction,
            unit,
            length,
        }
    }

    #[inline]
    pub(super) fn closest(self, point: Point2) -> Point2 {
        if self.length == 0.0 {
            return self.start;
        }
        let t = ((point - self.start).dot(self.unit) / self.length).clamp(0.0, 1.0);
        self.start + self.direction * t
    }
}

pub(super) fn line_closest(p: Point2, a: Point2, b: Point2) -> Point2 {
    LineProjection::new(a, b).closest(p)
}
