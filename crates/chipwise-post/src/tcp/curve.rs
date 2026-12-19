//! Frame-aware arc and helix construction.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::f64::consts::TAU;

use chipwise_gcode::{contract::Plane, linuxcnc::ijk_arc_sweep};
use chipwise_kinematics::{Point, add, cross, dot, norm, rotate, scale, sub};

use super::{Frame, TcpMotion, TcpMove, xyz};
use crate::numbers::NumberFormat;

pub(super) fn plane_axes(plane: Plane) -> [usize; 3] {
    match plane {
        Plane::Xy => [0, 1, 2],
        Plane::Zx => [2, 0, 1],
        Plane::Yz => [1, 2, 0],
    }
}

pub(super) fn plane_word(plane: Plane) -> &'static str {
    match plane {
        Plane::Xy => "G17",
        Plane::Zx => "G18",
        Plane::Yz => "G19",
    }
}

pub(super) fn principal(normal: Point, planes: &[Plane]) -> Option<(Plane, f64)> {
    planes.iter().find_map(|&plane| {
        let [u, v, w] = plane_axes(plane);
        (chipwise_trig::hypot(normal[u], normal[v]) <= 1e-7 && (normal[w].abs() - 1.0).abs() < 1e-9)
            .then_some((plane, normal[w].signum()))
    })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Curve {
    pub from: Point,
    pub to: Point,
    pub center: Point,
    pub normal: Point,
    pub sweep: f64,
}

impl Curve {
    pub fn new(motion: &TcpMove, frame: Frame) -> Option<Self> {
        let TcpMotion::Arc {
            center,
            normal,
            sweep,
        } = motion.motion
        else {
            return None;
        };
        Some(Self {
            from: frame.work_point(xyz(motion.from)),
            to: frame.work_point(xyz(motion.to)),
            center: frame.work_point(center),
            normal: frame.work_vector(normal),
            sweep,
        })
    }

    pub fn at(self, fraction: f64) -> Point {
        if fraction == 0.0 {
            return self.from;
        }
        if fraction == 1.0 {
            return self.to;
        }
        add(
            add(
                self.center,
                rotate(
                    sub(self.from, self.center),
                    self.normal,
                    self.sweep * fraction,
                ),
            ),
            scale(
                self.normal,
                dot(sub(self.to, self.from), self.normal) * fraction,
            ),
        )
    }

    pub fn radius(self) -> f64 {
        norm(sub(self.from, self.center))
    }

    pub fn valid(self) -> bool {
        self.from
            .into_iter()
            .chain(self.to)
            .chain(self.center)
            .chain(self.normal)
            .all(f64::is_finite)
            && (norm(self.normal) - 1.0).abs() < 1e-9
            && self.sweep.is_finite()
            && self.sweep > 0.0
            && self.radius().is_finite()
            && self.radius() > 0.0
            && dot(sub(self.from, self.center), self.normal).abs() < 1e-6
            && norm(sub(self.at(1.0 - 1e-12), self.to)) <= 1e-6
    }

    pub fn chord_pieces(self, budget: f64, kind: chipwise_toolpath::MoveKind) -> Option<usize> {
        // sagitta <= r * delta^2 / 8. A helix's axial coordinate is linear.
        let theta = (8.0 * budget / self.radius()).sqrt().min(1.0);
        let pieces = (self.sweep / theta).ceil();
        let count = chipwise_kinematics::lower::arc_chords(kind, self.sweep, pieces as usize);
        (1..=100_000).contains(&count).then_some(count)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ArcBlock {
    pub plane: Plane,
    pub offsets: Point,
    pub turn_count: u32,
    pub clockwise: bool,
}

impl ArcBlock {
    pub fn fit(curve: Curve, planes: &[Plane], number: NumberFormat, budget: f64) -> Option<Self> {
        let (plane, sign) = principal(curve.normal, planes)?;
        let [u, v, w] = plane_axes(plane);
        let start = grid(number, curve.from).ok()?;
        let end = grid(number, curve.to).ok()?;
        let mut offsets = grid(number, sub(curve.center, start)).ok()?;
        offsets[w] = 0.0;
        let center = add(start, offsets);
        let clockwise = sign < 0.0;
        let expected_sweep = sign * curve.sweep;
        let natural = ijk_arc_sweep(start, end, center, plane, clockwise, 1)?;
        // Round to the nearest additional integer turn even when a full-turn
        // endpoint lands one grid tick to either side of its starting angle.
        let extra = ((expected_sweep.abs() - natural.abs()) / TAU).round();
        if !(0.0..=100_000.0).contains(&extra) {
            return None;
        }
        let turn_count = extra as u32 + 1;
        let sweep = ijk_arc_sweep(start, end, center, plane, clockwise, turn_count)?;
        let mut normal = [0.0; 3];
        normal[w] = sign;
        let decoded = Curve {
            from: start,
            to: end,
            center,
            normal,
            sweep: sweep.abs(),
        };
        // A nearly principal normal also needs a linear bound for large arcs.
        let tilt = norm(cross(normal, curve.normal));
        let extent = curve.radius() * 4.0 + norm(sub(curve.to, curve.from));
        let radial_end = chipwise_trig::hypot(end[u] - center[u], end[v] - center[v]);
        let error = arc_error_bound(curve, decoded, radial_end) + tilt * extent;
        (error <= budget).then_some(Self {
            plane,
            offsets,
            turn_count,
            clockwise,
        })
    }
}

pub(super) fn grid(number: NumberFormat, p: Point) -> Result<Point, String> {
    Ok([
        number.rounded(p[0])?,
        number.rounded(p[1])?,
        number.rounded(p[2])?,
    ])
}

/// Bound centre, start radial vector, radial drift, angular phase and rise errors.
pub(super) fn arc_error_bound(expected: Curve, actual: Curve, end_radius: f64) -> f64 {
    let e_radial = sub(expected.from, expected.center);
    let a_radial = sub(actual.from, actual.center);
    let e_rise = dot(sub(expected.to, expected.from), expected.normal);
    let a_rise = dot(sub(actual.to, actual.from), actual.normal);
    norm(sub(expected.center, actual.center))
        + norm(sub(e_radial, a_radial))
        + (end_radius - actual.radius()).abs()
        + expected.radius() * (expected.sweep - actual.sweep).abs()
        + norm(sub(
            scale(expected.normal, e_rise),
            scale(actual.normal, a_rise),
        ))
}
