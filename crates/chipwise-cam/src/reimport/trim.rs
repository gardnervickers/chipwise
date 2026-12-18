use super::{Part, SAME, Value, delta, distance};
use serde::Deserialize;
use std::collections::BTreeSet;

type Point = [f64; 3];

/// The importer's analytic circle record. The display tessellation's interior
/// samples can change with the part size even when this curve did not.
#[derive(Clone, Copy, Deserialize)]
struct Circle {
    center: Point,
    axis: Point,
    sweep: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Curve<'a> {
    points: &'a [Point],
    circle: Option<Circle>,
}

impl Curve<'_> {
    pub(super) fn line(self) -> Option<[Point; 2]> {
        let [start, end] = self.points else {
            return None;
        };
        self.circle.is_none().then_some([*start, *end])
    }
}

pub(super) fn curves(part: &Part) -> Vec<Option<Curve<'_>>> {
    let Some(model) = &part.model else {
        return Vec::new();
    };
    model
        .polylines()
        .enumerate()
        .map(|(slot, points)| {
            let points = points.filter(|points| points.len() >= 2)?;
            let circle = Circle::deserialize(&part.mesh["chamfer_edges"][slot]["circle"]).ok();
            Some(Curve { points, circle })
        })
        .collect()
}

/// Match the path and orientation by one translation. An analytic arc also
/// needs the same trimmed endpoints, so a changed seam cannot move a station
/// along a closed chain.
pub(super) fn translated(a: Curve, b: Curve) -> Option<(Point, bool)> {
    let along = |reverse: bool| {
        let at = |i: usize| b.points[if reverse { b.points.len() - 1 - i } else { i }];
        let by = delta(a.points[0], at(0));
        let matches = |x, y| distance(delta(x, y), by) <= SAME;
        match (a.circle, b.circle) {
            (Some(old), Some(new)) => {
                let axis: f64 = old.axis.into_iter().zip(new.axis).map(|(a, b)| a * b).sum();
                let radius = distance(old.center, a.points[0]);
                let axis_error = distance(old.axis, new.axis.map(|v| v * axis.signum())) * radius;
                let sign = axis.signum() * if reverse { -1. } else { 1. };
                let sweep_error = (old.sweep - sign * new.sweep).abs() * radius;
                (axis_error <= SAME
                    && sweep_error <= SAME
                    && matches(old.center, new.center)
                    && matches(*a.points.last()?, at(b.points.len() - 1)))
                .then_some(by)
            }
            (None, None) => (a.points.len() == b.points.len()
                && a.points.iter().enumerate().all(|(i, &p)| matches(p, at(i))))
            .then_some(by),
            _ => None,
        }
    };
    match (along(false), along(true)) {
        (Some(by), None) => Some((by, false)),
        (None, Some(by)) => Some((by, true)),
        _ => None,
    }
}

type Wire<'a> = Vec<Curve<'a>>;

pub(super) struct Trim<'a> {
    wires: Vec<Wire<'a>>,
    wire_sizes: Vec<usize>,
}

// A translated wire has the same cyclic sequence of curves, independent of
// the exporter's first edge, traversal order and each curve's native direction.
fn translated_wire(a: &Wire, b: &Wire, by: Point) -> bool {
    let len = a.len();
    if len == 0 || len != b.len() {
        return false;
    }
    let same = |a, b| translated(a, b).is_some_and(|(shift, _)| distance(shift, by) <= SAME);
    (0..len).any(|start| {
        a.iter()
            .enumerate()
            .all(|(i, &curve)| same(curve, b[(start + i) % len]))
            || a.iter()
                .enumerate()
                .all(|(i, &curve)| same(curve, b[(start + len - i) % len]))
    })
}

impl<'a> Trim<'a> {
    pub(super) fn read(value: &Value, curves: &[Option<Curve<'a>>]) -> Option<Self> {
        let wires: Vec<Wire<'a>> = value
            .as_array()?
            .iter()
            .map(|wire| {
                wire.as_array()?
                    .iter()
                    .map(|edge| curves.get(edge[0].as_u64()? as usize).copied().flatten())
                    .collect()
            })
            .collect::<Option<_>>()?;
        let mut wire_sizes: Vec<_> = wires.iter().map(Vec::len).collect();
        wire_sizes.sort_unstable();
        Some(Self { wires, wire_sizes })
    }

    pub(super) fn same_wire_structure(&self, other: &Self) -> bool {
        self.wire_sizes == other.wire_sizes
    }

    pub(super) fn translates_to(&self, other: &Self, by: Point) -> bool {
        if self.wires.is_empty() || !self.same_wire_structure(other) {
            return false;
        }
        let mut taken = BTreeSet::new();
        for wire in &self.wires {
            let mut matches = other
                .wires
                .iter()
                .enumerate()
                .filter(|(_, other)| translated_wire(wire, other, by));
            let Some((slot, _)) = matches.next() else {
                return false;
            };
            if matches.next().is_some() || !taken.insert(slot) {
                return false;
            }
        }
        true
    }

    /// The importer lists a planar face's exterior wire first.
    pub(super) fn same_outer_wire(&self, other: &Self) -> bool {
        self.wires
            .first()
            .zip(other.wires.first())
            .is_some_and(|(a, b)| translated_wire(a, b, [0.; 3]))
    }
}

#[test]
fn circular_translation_preserves_sweep_and_direction_across_resampling() {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    let a = Curve {
        points: &[
            [1., 0., 0.],
            [FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.],
            [0., 1., 0.],
        ],
        circle: Some(Circle {
            center: [0., 0., 0.],
            axis: [0., 0., 1.],
            sweep: FRAC_PI_2,
        }),
    };
    let reversed = Curve {
        points: &[[0., 1., 4.], [1., 0., 4.]],
        circle: Some(Circle {
            center: [0., 0., 4.],
            axis: [0., 0., -1.],
            sweep: FRAC_PI_2,
        }),
    };
    assert_eq!(translated(a, reversed), Some(([0., 0., 4.], true)));
    let other_arc = Curve {
        circle: reversed.circle.map(|c| Circle {
            sweep: -3. * FRAC_PI_2,
            ..c
        }),
        ..reversed
    };
    assert!(translated(a, other_arc).is_none());
}
