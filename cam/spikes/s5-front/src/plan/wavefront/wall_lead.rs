//! Walk the inset legal boundary to the first cleared centre on either side
//! of a contact. The caller supplies the chronological stock and certificates.

use crate::section::{Point, Polylines};

use super::super::{
    MAX_VERTICES,
    field::intersection_parameters,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
};
use super::frame::Frame;

pub(super) struct Boundary<'a> {
    pub rings: &'a Polylines,
    pub band: f64,
    pub spacing: f64,
    pub radius: f64,
    pub frame: Frame,
}

impl Boundary<'_> {
    /// The endpoint and its adjacent body point are in outward order. Return
    /// a route from the body to clearance, irrespective of the cutting sense.
    pub(super) fn walk(
        &self,
        endpoint: Point,
        towards_body: Point,
        leaves_domain: bool,
        legal: impl Fn(Point, Point) -> bool,
        clear: impl Fn(Point) -> bool,
    ) -> Option<Vec<Point>> {
        let outward = unit(sub(endpoint, towards_body));
        let ray_end = add(endpoint, scale(outward, 3.0 * self.radius));
        let (ring, index, contact) = self
            .edges()
            .filter_map(|(ring, index, a, b)| {
                let chord = sub(b, a);
                let length_squared = dot(chord, chord);
                if length_squared <= self.frame.tolerance().powi(2) {
                    return None;
                }
                let projection = lerp(
                    a,
                    b,
                    (dot(sub(endpoint, a), chord) / length_squared).clamp(0.0, 1.0),
                );
                let contact = if distance(endpoint, projection) <= self.band {
                    projection
                } else if leaves_domain {
                    let station = intersection_parameters(endpoint, ray_end, a, b)
                        .into_iter()
                        .flatten()
                        .min_by(f64::total_cmp)?;
                    lerp(endpoint, ray_end, station)
                } else {
                    return None;
                };
                legal(endpoint, contact).then_some((ring, index, contact))
            })
            .min_by_key(|&(_, _, p)| {
                (
                    (distance(endpoint, p) / self.frame.tolerance()).round() as i64,
                    self.frame.key(p),
                )
            })?;
        if distance(endpoint, contact) > self.frame.tolerance() && clear(contact) {
            return Some(vec![endpoint, contact]);
        }
        let ring = &self.rings[ring];
        let n = ring.len();
        let epsilon = self.frame.tolerance();
        let mut limit = f64::INFINITY;
        let mut best = None;
        for forward in [true, false] {
            let mut route = vec![endpoint];
            if distance(endpoint, contact) > epsilon {
                route.push(contact);
            }
            let vertices = (0..n).map(|offset| {
                if forward {
                    ring[(index + 1 + offset) % n]
                } else {
                    ring[(index + n - offset) % n]
                }
            });
            let mut travelled = distance(endpoint, contact);
            let mut previous = contact;
            'walk: for vertex in vertices.chain([contact]) {
                let length = distance(previous, vertex);
                let steps = (length / self.spacing).ceil() as usize;
                for step in 1..=steps {
                    let point = lerp(previous, vertex, step as f64 / steps as f64);
                    travelled += length / steps as f64;
                    let from = route.last().copied()?;
                    if travelled > limit + epsilon
                        || route.len() == MAX_VERTICES
                        || !legal(from, point)
                    {
                        break 'walk;
                    }
                    route.push(point);
                    if clear(point) {
                        let key = self.frame.key(point);
                        if best.as_ref().is_none_or(|(old_key, _)| {
                            travelled < limit - epsilon || key < *old_key
                        }) {
                            limit = travelled;
                            best = Some((key, route));
                        }
                        break 'walk;
                    }
                }
                previous = vertex;
            }
        }
        best.map(|(_, route)| route)
    }

    pub(super) fn touches(&self, p: Point) -> bool {
        self.edges()
            .any(|(_, _, a, b)| super::super::geometry::segment_distance(p, a, b) <= self.band)
    }

    fn edges(&self) -> impl Iterator<Item = (usize, usize, Point, Point)> + '_ {
        self.rings.iter().enumerate().flat_map(|(ring, points)| {
            points
                .iter()
                .copied()
                .zip(points.iter().copied().cycle().skip(1))
                .enumerate()
                .map(move |(i, (a, b))| (ring, i, a, b))
        })
    }
}

/// Round a wall/body join, using at most the room in its two adjacent chords.
/// An empty result leaves the original corner for the normal chord guard.
pub(super) fn fillet(
    [a, corner, b]: [Point; 3],
    radius: f64,
    band: f64,
    legal: impl Fn(Point, Point) -> bool,
) -> Vec<Point> {
    let incoming = unit(sub(corner, a));
    let outgoing = unit(sub(b, corner));
    let turn = dot(outgoing, left(incoming)).atan2(dot(incoming, outgoing));
    let tangent = (turn.abs() * 0.5).tan();
    let room = distance(a, corner).min(distance(corner, b)) * 0.5;
    let radius = radius.min(room / tangent);
    if !(radius > band && tangent > 0.0 && room > band) {
        return Vec::new();
    }
    let start = add(corner, scale(incoming, -radius * tangent));
    let radial = scale(left(incoming), -radius * turn.signum());
    let centre = sub(start, radial);
    let step = 4.0 * (band / (2.0 * radius)).sqrt().min(1.0).asin();
    let count = (turn.abs() / step).ceil() as usize;
    if !(2..=MAX_VERTICES).contains(&count) {
        return Vec::new();
    }
    let curve: Vec<_> = (0..=count)
        .map(|i| {
            let (sin, cos) = (turn * i as f64 / count as f64).sin_cos();
            add(centre, add(scale(radial, cos), scale(left(radial), sin)))
        })
        .collect();
    let valid = std::iter::once(a)
        .chain(curve.iter().copied())
        .zip(curve.iter().copied().chain([b]))
        .all(|(from, to)| legal(from, to));
    if valid { curve } else { Vec::new() }
}
