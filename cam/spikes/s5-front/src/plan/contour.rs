//! Ordered marching-squares fronts. The low-distance side is always on the right.

use crate::section::Point;

use super::{
    field::Field,
    geometry::{add, dot, scale, sub},
};

const NONE: usize = usize::MAX;
const EPS: f64 = 1e-10;

#[derive(Clone, Debug)]
pub(super) struct Contour {
    /// Closed contours have an implicit final chord back to the first vertex.
    pub(super) points: Vec<Point>,
    pub(super) closed: bool,
}

/// Sample a cubic with the specified endpoint tangents. The caller
/// certifies the sampled chords against the committed stock.
pub(super) fn tangent_runup(
    start: Point,
    departure: Point,
    end: Point,
    arrival: Point,
    intervals: usize,
) -> Vec<Point> {
    let arm = distance(start, end) / 3.0;
    let first = add(start, scale(departure, arm));
    let last = add(end, scale(arrival, -arm));
    std::iter::once(start)
        .chain((1..intervals).map(|i| {
            let t = i as f64 / intervals as f64;
            let a = lerp(start, first, t);
            let b = lerp(first, last, t);
            let c = lerp(last, end, t);
            lerp(lerp(a, b, t), lerp(b, c, t), t)
        }))
        .chain([end])
        .collect()
}

pub(super) fn trace(field: &Field, iso: f64) -> Vec<Contour> {
    marching_squares(field.width, field.height, &field.distance, iso, |x, y| {
        field.point(x, y)
    })
}

/// The cleared side of a front is the intersection of the distance
/// offset and the legal centre domain. At a wall the clearance field
/// takes over, preserving the direction of the connected boundary.
pub(super) fn trace_clamped(field: &Field, iso: f64, margin: f64) -> Vec<Contour> {
    let values = field
        .distance
        .iter()
        .zip(&field.clearance)
        .map(|(&distance, &clearance)| distance.min(iso + clearance - margin))
        .collect::<Vec<_>>();
    marching_squares(field.width, field.height, &values, iso, |x, y| {
        field.point(x, y)
    })
}

pub(super) fn trace_window(
    field: &Field,
    bounds: [Point; 2],
    iso: f64,
    value: impl Fn(usize) -> f64,
) -> Vec<Contour> {
    let [[lo_x, lo_y], [hi_x, hi_y]] = bounds;
    let cell = |p: f64, axis: usize| ((p - field.origin[axis]) / field.pitch) as usize;
    let x0 = cell(lo_x, 0).saturating_sub(2);
    let y0 = cell(lo_y, 1).saturating_sub(2);
    let x1 = cell(hi_x, 0).saturating_add(4).min(field.width);
    let y1 = cell(hi_y, 1).saturating_add(4).min(field.height);
    if x0 >= x1 || y0 >= y1 {
        return Vec::new();
    }
    let mut values = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        for x in x0..x1 {
            values.push(value(y * field.width + x));
        }
    }
    marching_squares(x1 - x0, y1 - y0, &values, iso, |x, y| {
        field.point(x + x0, y + y0)
    })
}

#[derive(Clone, Copy)]
struct Edge {
    next: usize,
    cell: usize,
    incoming: bool,
}

pub(super) fn marching_squares(
    width: usize,
    height: usize,
    values: &[f64],
    iso: f64,
    point: impl Fn(usize, usize) -> Point,
) -> Vec<Contour> {
    if width < 2 || height < 2 {
        return Vec::new();
    }
    let horizontal = (width - 1) * height;
    let mut graph = vec![
        Edge {
            next: NONE,
            cell: NONE,
            incoming: false,
        };
        horizontal + width * (height - 1)
    ];
    let mut starts = Vec::new();
    for y in 0..height - 1 {
        for x in 0..width - 1 {
            // Traverse the bottom, right, top and left sides counterclockwise.
            let cell = y * width + x;
            let corners = [cell, cell + 1, cell + width + 1, cell + width];
            let v = corners.map(|i| values[i] - iso);
            let low = v.map(|value| value < 0.0);
            if low[0] == low[1] && low[0] == low[2] && low[0] == low[3] {
                continue;
            }
            let edges = [
                y * (width - 1) + x,
                horizontal + y * width + x + 1,
                (y + 1) * (width - 1) + x,
                horizontal + y * width + x,
            ];
            let mut crossings = [0; 4];
            let mut count = 0;
            for i in 0..4 {
                if low[i] != low[(i + 1) % 4] {
                    crossings[count] = i;
                    count += 1;
                }
            }
            let mut join = |a: usize, b: usize| {
                // The edge crossed from high to low is the origin of a chord
                // whose low side lies to its right.
                let (a, b) = if low[a] { (b, a) } else { (a, b) };
                let (from, to) = (edges[a], edges[b]);
                debug_assert_eq!(graph[from].next, NONE);
                debug_assert!(!graph[to].incoming);
                graph[from].next = to;
                graph[from].cell = cell;
                graph[to].incoming = true;
                starts.push(from);
            };
            match count {
                2 => join(crossings[0], crossings[1]),
                4 => {
                    // The bilinear decider compares the products of the two
                    // diagonal classes. At an unresolved saddle, connect the
                    // high-field class independent of its diagonal.
                    let magnitude = v.iter().map(|value| value.abs()).fold(0.0, f64::max);
                    let v = v.map(|value| value / magnitude);
                    let diagonal = v[0] * v[2];
                    let cross_diagonal = v[1] * v[3];
                    let difference = diagonal - cross_diagonal;
                    let tolerance = 32.0 * f64::EPSILON * diagonal.max(cross_diagonal);
                    let connect_diagonal = if difference.abs() > tolerance {
                        difference > 0.0
                    } else {
                        !low[0]
                    };
                    if connect_diagonal {
                        join(0, 1);
                        join(2, 3);
                    } else {
                        join(3, 0);
                        join(1, 2);
                    }
                }
                _ => {}
            }
        }
    }

    let edge_point = |edge: usize| {
        let (x, y, dx, dy) = if edge < horizontal {
            (edge % (width - 1), edge / (width - 1), 1, 0)
        } else {
            let edge = edge - horizontal;
            (edge % width, edge / width, 0, 1)
        };
        let from = values[y * width + x];
        let to = values[(y + dy) * width + x + dx];
        let t = if from.is_infinite() {
            1.0
        } else if to.is_infinite() {
            0.0
        } else {
            ((iso - from) / (to - from)).clamp(0.0, 1.0)
        };
        lerp(point(x, y), point(x + dx, y + dy), t)
    };
    let mut traces = Vec::new();
    // Walk open fronts from their oriented origin before consuming the loops.
    // Sort by first occupied cell afterward so discovery stays in row-major order.
    for closed in [false, true] {
        for &start in &starts {
            if graph[start].next == NONE || graph[start].incoming != closed {
                continue;
            }
            let mut edge = start;
            let mut first_cell = graph[start].cell;
            let mut points = Vec::new();
            loop {
                first_cell = first_cell.min(graph[edge].cell);
                let p = edge_point(edge);
                if points.last().is_none_or(|&last| distance(last, p) > EPS) {
                    points.push(p);
                }
                let next = std::mem::replace(&mut graph[edge].next, NONE);
                if next == NONE || next == start {
                    break;
                }
                edge = next;
            }
            if closed && points.len() > 1 && distance(points[0], *points.last().unwrap()) <= EPS {
                points.pop();
            }
            if points.len() >= if closed { 3 } else { 2 } {
                traces.push((first_cell, start, Contour { points, closed }));
            }
        }
    }
    traces.sort_unstable_by_key(|(cell, edge, _)| (*cell, *edge));
    traces.into_iter().map(|(_, _, contour)| contour).collect()
}

impl Contour {
    /// Put station zero at the projection of a fixed geometric reference.
    /// The projection does not depend on the contour's direction or trace seam.
    pub(super) fn station_from(&mut self, reference: Point) {
        if !self.closed || self.points.len() < 3 {
            return;
        }
        let n = self.points.len();
        let Some((i, station)) = (0..n)
            .filter_map(|i| {
                let a = self.points[i];
                let b = self.points[(i + 1) % n];
                let chord = sub(b, a);
                let squared = dot(chord, chord);
                (squared > EPS * EPS).then(|| {
                    let t = (dot(sub(reference, a), chord) / squared).clamp(0.0, 1.0);
                    (i, lerp(a, b, t))
                })
            })
            .min_by(|(_, a), (_, b)| {
                (distance(*a, reference) / EPS)
                    .round()
                    .total_cmp(&(distance(*b, reference) / EPS).round())
            })
        else {
            return;
        };
        if distance(station, self.points[i]) <= EPS {
            self.points.rotate_left(i);
        } else {
            self.points.rotate_left((i + 1) % n);
            if distance(station, self.points[0]) > EPS {
                self.points.insert(0, station);
            }
        }
    }

    pub(super) fn resample(&self, spacing: f64, max_vertices: usize) -> Option<Self> {
        if !spacing.is_finite() || spacing <= 0.0 {
            return None;
        }
        let edge_count = self.points.len().checked_sub(usize::from(!self.closed))?;
        let mut distances = Vec::with_capacity(edge_count + 1);
        distances.push(0.0);
        for i in 0..edge_count {
            let start = self.points[i];
            let end = self.points[(i + 1) % self.points.len()];
            distances.push(distances[i] + distance(start, end));
        }
        let length = distances[edge_count];
        if length <= EPS {
            return None;
        }
        let intervals = (length / spacing)
            .ceil()
            .max(if self.closed { 3.0 } else { 1.0 });
        if intervals > max_vertices.saturating_sub(usize::from(!self.closed)) as f64 {
            return None;
        }
        let count = intervals as usize + usize::from(!self.closed);
        let mut edge = 0;
        let mut points = Vec::with_capacity(count);
        for i in 0..count {
            let s = length * (i as f64 / intervals);
            while edge + 1 < edge_count && distances[edge + 1] < s {
                edge += 1;
            }
            let extent = distances[edge + 1] - distances[edge];
            let t = if extent > 0.0 {
                (s - distances[edge]) / extent
            } else {
                0.0
            };
            points.push(lerp(
                self.points[edge],
                self.points[(edge + 1) % self.points.len()],
                t,
            ));
        }
        Some(Self {
            points,
            closed: self.closed,
        })
    }

    /// Apply a symmetric binomial filter to an already uniformly sampled front.
    /// Open ends are fixed. The caller checks stock and legality after smoothing.
    pub(super) fn smooth(&mut self, passes: usize) {
        let n = self.points.len();
        if n < 3 {
            return;
        }
        let start = usize::from(!self.closed);
        let mut next = self.points.clone();
        for _ in 0..passes {
            for (i, point) in next.iter_mut().enumerate().take(n - start).skip(start) {
                let a = self.points[(i + n - 1) % n];
                let b = self.points[i];
                let c = self.points[(i + 1) % n];
                *point = lerp(b, lerp(a, c, 0.5), 0.5);
            }
            std::mem::swap(&mut next, &mut self.points);
        }
    }
}

pub(super) fn right_normal(a: Point, b: Point) -> Point {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let length = dx.hypot(dy);
    if length > EPS {
        [dy / length, -dx / length]
    } else {
        [0.0, 0.0]
    }
}

/// Signed circumcircle curvature, positive for a left turn (a concave front).
pub(super) fn signed_curvature(a: Point, b: Point, c: Point) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let bc = [c[0] - b[0], c[1] - b[1]];
    let cross = ab[0] * bc[1] - ab[1] * bc[0];
    let adjacent = distance(a, b) * distance(b, c);
    let product = adjacent * distance(a, c);
    if cross.abs() <= EPS * adjacent && ab[0] * bc[0] + ab[1] * bc[1] < -EPS {
        f64::INFINITY
    } else if product > EPS {
        2.0 * cross / product
    } else {
        0.0
    }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(width: usize, height: usize, values: &[f64]) -> Vec<Contour> {
        marching_squares(width, height, values, 0.0, |x, y| [x as f64, y as f64])
    }

    #[test]
    fn station_projection_survives_a_new_trace_seam_and_reversed_traversal() {
        let mut base = Contour {
            points: vec![[0.0, 0.0], [4.0, 0.0], [4.0, 3.0], [0.0, 3.0]],
            closed: true,
        };
        let mut reversed = base.clone();
        reversed.points.rotate_left(1);
        reversed.points.reverse();
        base.station_from([1.0, -1.0]);
        reversed.station_from([1.0, -1.0]);
        assert_eq!(base.points[0], [1.0, 0.0]);
        assert_eq!(base.points[0], reversed.points[0]);
        assert!(
            base.points[1..]
                .iter()
                .eq(reversed.points[1..].iter().rev())
        );
    }

    #[test]
    fn exact_iso_plateau_deduplicates_vertex_hits() {
        let vertical = grid(3, 3, &[-1., 0., 0., -1., 0., 0., -1., 0., 0.]);
        assert_eq!(vertical.len(), 1);
        assert_eq!(vertical[0].points, [[1., 2.], [1., 1.], [1., 0.]]);
        assert!(!vertical[0].closed);

        let diagonal = grid(3, 3, &[-2., -1., 0., -1., 0., 1., 0., 1., 2.]);
        assert_eq!(diagonal.len(), 1);
        assert_eq!(diagonal[0].points, [[0., 2.], [1., 1.], [2., 0.]]);
    }

    #[test]
    fn saddle_uses_bilinear_connectivity_and_consistent_direction() {
        let keep_low_connected = grid(2, 2, &[-2., 1., 1., -2.]);
        assert_eq!(keep_low_connected.len(), 2);
        let first = &keep_low_connected[0].points;
        assert!(first[0][0] == 0. && first[1][1] == 1.);
        let second = &keep_low_connected[1].points;
        assert!(second[0][0] == 1. && second[1][1] == 0.);

        let keep_high_connected = grid(2, 2, &[-1., 2., 2., -1.]);
        assert_eq!(keep_high_connected.len(), 2);
        let first = &keep_high_connected[0].points;
        assert!(first[0][0] == 0. && first[1][1] == 0.);
        let second = &keep_high_connected[1].points;
        assert!(second[0][0] == 1. && second[1][1] == 1.);
    }

    #[test]
    fn unresolved_saddle_connects_high_corners_on_either_diagonal() {
        for delta in [0.0, f64::EPSILON] {
            let one = grid(2, 2, &[-1.0 - delta, 1.0, 1.0, -1.0]);
            let mirror = grid(2, 2, &[1.0, -1.0 - delta, -1.0, 1.0]);
            assert_eq!(one.len(), 2);
            assert_eq!(mirror.len(), 2);
            for contour in one {
                let [a, b] = contour.points.as_slice() else {
                    panic!("expected one saddle segment");
                };
                let [from, to] = [[1.0 - b[0], b[1]], [1.0 - a[0], a[1]]];
                assert!(mirror.iter().any(|reflected| {
                    distance(reflected.points[0], from) < EPS
                        && distance(reflected.points[1], to) < EPS
                }));
            }
        }
    }

    #[test]
    fn loops_face_material_right_and_smoothing_keeps_open_ends() {
        let loops = grid(3, 3, &[1., 1., 1., 1., -1., 1., 1., 1., 1.]);
        assert_eq!(loops.len(), 1);
        assert!(loops[0].closed);
        let [a, b, c, _] = loops[0].points.as_slice() else {
            panic!("expected diamond")
        };
        assert!(signed_curvature(*a, *b, *c) < 0.0);
        assert_eq!(right_normal([0., 0.], [1., 0.]), [0., -1.]);

        let mut open = Contour {
            points: vec![[0., 0.], [1., 1.], [2., 0.]],
            closed: false,
        }
        .resample(0.75, 10)
        .unwrap();
        open.smooth(3);
        assert_eq!(open.points[0], [0., 0.]);
        assert_eq!(*open.points.last().unwrap(), [2., 0.]);
    }
}
