//! S5 tracker marching squares with ordered, oriented contours.

use super::{Point, distance};

const NONE: usize = usize::MAX;
const EPS: f64 = 1e-10;

pub(super) struct Contour {
    /// Closed contours have an implicit final chord back to the first vertex.
    pub(super) points: Vec<Point>,
    pub(super) closed: bool,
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
    interpolate: impl Fn(usize, usize, usize, usize, f64) -> Point,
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
        interpolate(x, y, dx, dy, t)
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
