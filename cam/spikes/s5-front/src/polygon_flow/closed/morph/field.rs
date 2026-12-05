//! Harmonic guides from S5's polygon field solver. The pocket planner certifies
//! each offered chord against the chronological polygon stock.

use super::super::super::{Paths64, Point, Region, area, distance, mix, mm, ring};

mod contour;
mod solve;

const MAX_CELLS: usize = 65_536;
const FIXED: usize = usize::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Clear,
    Interior,
    Wall,
}

pub(super) struct Field {
    origin: Point,
    pitch: f64,
    width: usize,
    height: usize,
    values: Vec<f64>,
    // Where linear interpolation should start and stop along each grid edge.
    // The boundary interval ends at the actual polygon, between grid nodes.
    edges: Vec<[[f64; 2]; 2]>,
}

impl Field {
    pub(super) fn new(wall: &Paths64, clear: &Paths64, mut pitch: f64) -> Option<Self> {
        if !pitch.is_finite() || pitch <= 0.0 {
            return None;
        }
        let mut points = wall.iter().flatten().copied().map(mm);
        let first = points.next()?;
        let (low, high) = points.fold((first, first), |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        });
        let span = [high[0] - low[0], high[1] - low[1]];
        pitch = pitch.max(span[0].max(span[1]) / (MAX_CELLS as f64 / 6.0));
        let [width, height] = loop {
            // Sample at least one fixed wall station outside the bounding box.
            let size = span.map(|extent| (extent / pitch).ceil() as usize + 3);
            if size[0] * size[1] <= MAX_CELLS {
                break size;
            }
            pitch *= 1.25;
        };
        let origin = std::array::from_fn(|axis| {
            let count = [width, height][axis];
            low[axis] + 0.5 * (span[axis] - (count - 1) as f64 * pitch)
        });
        let point = |i: usize| station(origin, pitch, i % width, i / width);
        let wall = Region::indexed(wall);
        let clear = Region::indexed(clear);
        let cells: Vec<_> = (0..width * height)
            .map(|i| {
                let p = point(i);
                if !wall.contains(p) {
                    Cell::Wall
                } else if clear.contains(p) {
                    Cell::Clear
                } else {
                    Cell::Interior
                }
            })
            .collect();
        let active: Vec<_> = cells
            .iter()
            .enumerate()
            .filter_map(|(i, &cell)| (cell == Cell::Interior).then_some(i))
            .collect();
        if active.is_empty() || !cells.contains(&Cell::Clear) {
            return None;
        }
        let mut ids = vec![FIXED; cells.len()];
        for (row, &i) in active.iter().enumerate() {
            ids[i] = row;
        }
        let mut edges = vec![[[0.0, 1.0]; 2]; cells.len()];
        for (i, edges) in edges.iter_mut().enumerate() {
            for (axis, other) in [
                (i % width + 1 < width).then_some(i + 1),
                (i + width < cells.len()).then_some(i + width),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(j) = other
                    && cells[i] != cells[j]
                {
                    let a = point(i);
                    let b = point(j);
                    let crosses = |from, to, cell| match cell {
                        Cell::Clear => interface_fraction(|t| clear.contains(mix(from, to, t))),
                        Cell::Wall => interface_fraction(|t| !wall.contains(mix(from, to, t))),
                        Cell::Interior => 0.0,
                    };
                    let lo = crosses(a, b, cells[i]);
                    let hi = 1.0 - crosses(b, a, cells[j]);
                    // At a wall contact the two fixed values can share an
                    // edge. If the clear region crosses the wall, use the
                    // wall as both ends of the interpolation interval.
                    edges[axis] = if lo <= hi {
                        [lo, hi]
                    } else if cells[i] == Cell::Wall {
                        [lo, lo]
                    } else {
                        [hi, hi]
                    };
                }
            }
        }
        let mut rhs = Vec::with_capacity(active.len());
        let mut neighbors = Vec::with_capacity(active.len());
        for &i in &active {
            let adjacent = [i - 1, i - width, i + 1, i + width];
            let distances = [
                1.0 - edges[i - 1][0][0],
                1.0 - edges[i - width][1][0],
                edges[i][0][1],
                edges[i][1][1],
            ];
            rhs.push(
                adjacent
                    .iter()
                    .zip(distances)
                    .filter(|&(&j, _)| cells[j] == Cell::Wall)
                    .map(|(_, distance)| conductance(distance))
                    .sum(),
            );
            // S5's shortened Dirichlet arms and unit interior conductance
            // preserve a symmetric system for the tracker solver.
            neighbors.push(std::array::from_fn(|k| {
                (ids[adjacent[k]], conductance(distances[k]))
            }));
        }
        let solution = solve::solve(&neighbors, &rhs)?;
        let mut values: Vec<_> = cells
            .iter()
            .map(|&cell| f64::from(cell == Cell::Wall))
            .collect();
        for (index, value) in active.into_iter().zip(solution) {
            values[index] = value.clamp(0.0, 1.0);
        }

        Some(Self {
            origin,
            pitch,
            width,
            height,
            values,
            edges,
        })
    }

    pub(super) fn rings(&self, level: f64) -> Paths64 {
        trace(
            self.width,
            self.height,
            &self.values,
            level,
            |x, y, dx, dy, t| {
                let [lo, hi] = self.edges[y * self.width + x][dy];
                let t = lo + (hi - lo) * t;
                let a = station(self.origin, self.pitch, x, y);
                let b = station(self.origin, self.pitch, x + dx, y + dy);
                mix(a, b, t)
            },
        )
    }
}

fn station(origin: Point, pitch: f64, x: usize, y: usize) -> Point {
    [origin[0] + x as f64 * pitch, origin[1] + y as f64 * pitch]
}

fn conductance(fraction: f64) -> f64 {
    fraction.max(1.0 / 64.0).recip()
}

// The subcell Dirichlet interface search from S5 `wavefront/poisson.rs`.
fn interface_fraction(inside: impl Fn(f64) -> bool) -> f64 {
    let (mut lower, mut upper) = (0.0, 1.0);
    for _ in 0..6 {
        let middle = (lower + upper) * 0.5;
        if inside(middle) {
            lower = middle;
        } else {
            upper = middle;
        }
    }
    (lower + upper) * 0.5
}

pub(super) fn rings_from_values(
    width: usize,
    height: usize,
    values: &[f64],
    level: f64,
    origin: Point,
    pitch: f64,
) -> Paths64 {
    trace(width, height, values, level, |x, y, dx, dy, t| {
        mix(
            station(origin, pitch, x, y),
            station(origin, pitch, x + dx, y + dy),
            t,
        )
    })
}

fn trace(
    width: usize,
    height: usize,
    values: &[f64],
    level: f64,
    interpolate: impl Fn(usize, usize, usize, usize, f64) -> Point,
) -> Paths64 {
    contour::marching_squares(width, height, values, level, interpolate)
        .into_iter()
        .filter_map(|contour| {
            if !contour.closed {
                return None;
            }
            let mut path = ring(&contour.points);
            // The tracker puts low potential on the right. Reverse it to
            // make the low-potential set a Clipper polygon with CCW exteriors.
            path.reverse();
            (path.len() >= 3 && area(&path) != 0.0).then_some(path)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    #[test]
    fn annulus_interpolates_between_polygon_boundaries() {
        let circle = |radius| {
            ring(
                &(0..192)
                    .map(|i| {
                        let angle = TAU * i as f64 / 192.0;
                        [radius * angle.cos(), radius * angle.sin()]
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let field = Field::new(&vec![circle(12.0)], &vec![circle(4.0)], 0.31).unwrap();
        let rings = field.rings(0.5);
        let [path] = rings.as_slice() else {
            panic!("expected one level loop");
        };
        assert!(area(path) > 0.0);
        assert_ne!(path.first(), path.last());
        let expected = 48.0_f64.sqrt();
        assert!(
            path.iter()
                .all(|&p| (distance(mm(p), [0.0; 2]) - expected).abs() < 0.15)
        );
    }

    #[test]
    fn levels_share_the_wall_at_first_contact() {
        let rectangle = |left, right, bottom, top| {
            ring(&[[left, bottom], [right, bottom], [right, top], [left, top]])
        };
        let wall = vec![rectangle(-8.0, 8.0, -8.0, 8.0)];
        for left in [-8.0, -8.5] {
            let clear = vec![rectangle(left, 0.0, -4.0, 4.0)];
            let field = Field::new(&wall, &clear, 0.31).unwrap();
            let bounds = |level| {
                let rings = field.rings(level);
                let [path] = rings.as_slice() else {
                    panic!("expected one level loop");
                };
                assert!(area(path) > 0.0);
                path.iter().fold([0.0_f64; 2], |[lo, hi], &p| {
                    let x = mm(p)[0];
                    [lo.min(x), hi.max(x)]
                })
            };
            let [early_lo, early_hi] = bounds(0.25);
            let [late_lo, late_hi] = bounds(0.75);
            assert!((early_lo + 8.0).abs() < 0.01);
            assert!((late_lo + 8.0).abs() < 0.01);
            assert!(late_hi > early_hi + 1.0);
        }
    }

    #[test]
    fn level_rings_wind_islands_as_holes() {
        let values = [
            1., 1., 1., 1., 1., 1., 0., 0., 0., 1., 1., 0., 1., 0., 1., 1., 0., 0., 0., 1., 1., 1.,
            1., 1., 1.,
        ];
        let rings = rings_from_values(5, 5, &values, 0.5, [0.0, 0.0], 1.0);
        assert_eq!(rings.len(), 2);
        assert!(area(&rings[0]) > 0.0);
        assert!(area(&rings[1]) < 0.0);
    }
}
