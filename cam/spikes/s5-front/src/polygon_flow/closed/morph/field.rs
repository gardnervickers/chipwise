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
    Reflect,
}

pub(in crate::polygon_flow) struct Field {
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
    pub(in crate::polygon_flow) fn cell_count(&self) -> usize {
        self.values.len()
    }

    pub(in crate::polygon_flow) fn new(
        wall: &Paths64,
        clear: &Paths64,
        pitch: f64,
    ) -> Option<Self> {
        Self::build(wall, clear, None, pitch, |_| true)
    }

    /// The touching region bounds the unknowns. Across its boundary, the
    /// protected centre offset is one, cleared space is zero and the
    /// remaining edge of the legal enclosure has zero normal flux.
    pub(in crate::polygon_flow) fn mixed(
        touching: &Paths64,
        clear: &Paths64,
        blocked: &Paths64,
        pitch: f64,
        source_at: impl Fn(Point) -> bool,
    ) -> Option<Self> {
        Self::build(touching, clear, Some(blocked), pitch, source_at)
    }

    fn build(
        bounds: &Paths64,
        clear: &Paths64,
        blocked: Option<&Paths64>,
        mut pitch: f64,
        source_at: impl Fn(Point) -> bool,
    ) -> Option<Self> {
        if !pitch.is_finite() || pitch <= 0.0 {
            return None;
        }
        let max_cells = if blocked.is_some() {
            200_000
        } else {
            MAX_CELLS
        };
        let mut points = bounds.iter().flatten().copied().map(mm);
        let first = points.next()?;
        let (low, high) = points.fold((first, first), |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        });
        let span = [high[0] - low[0], high[1] - low[1]];
        pitch = pitch.max(span[0].max(span[1]) / (max_cells as f64 / 6.0));
        let [width, height] = loop {
            // Sample at least one fixed wall station outside the bounding box.
            let size = span.map(|extent| (extent / pitch).ceil() as usize + 3);
            if size[0] * size[1] <= max_cells {
                break size;
            }
            pitch *= 1.25;
        };
        let origin = std::array::from_fn(|axis| {
            let count = [width, height][axis];
            low[axis] + 0.5 * (span[axis] - (count - 1) as f64 * pitch)
        });
        let point = |i: usize| station(origin, pitch, i % width, i / width);
        let bounds = Region::indexed(bounds);
        let clear = Region::indexed(clear);
        let blocked = blocked.map(Region::indexed);
        let classify = |p| {
            if let Some(blocked) = &blocked {
                if bounds.contains(p) {
                    Cell::Interior
                } else if blocked.contains(p) {
                    Cell::Wall
                } else if clear.contains(p) && source_at(p) {
                    Cell::Clear
                } else {
                    Cell::Reflect
                }
            } else if !bounds.contains(p) {
                Cell::Wall
            } else if clear.contains(p) {
                Cell::Clear
            } else {
                Cell::Interior
            }
        };
        let cells: Vec<_> = (0..width * height).map(|i| classify(point(i))).collect();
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
                        Cell::Clear if blocked.is_none() => {
                            interface_fraction(|t| clear.contains(mix(from, to, t)))
                        }
                        Cell::Wall if blocked.is_none() => {
                            interface_fraction(|t| !bounds.contains(mix(from, to, t)))
                        }
                        Cell::Clear | Cell::Wall => {
                            interface_fraction(|t| classify(mix(from, to, t)) == cell)
                        }
                        Cell::Interior | Cell::Reflect => 0.0,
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
            let weight = |k| {
                if cells[adjacent[k]] == Cell::Reflect {
                    0.0
                } else {
                    conductance(distances[k])
                }
            };
            let mut row = std::array::from_fn(|k| (ids[adjacent[k]], weight(k)));
            if row.iter().all(|&(_, weight)| weight == 0.0) {
                row[0] = (FIXED, 1.0);
            }
            neighbors.push(row);
        }
        let solution = if blocked.is_some() {
            solve::solve_with_tolerance(&neighbors, &rhs, 1e-6, 768)?
        } else {
            solve::solve(&neighbors, &rhs)?
        };
        let mut values: Vec<_> = cells
            .iter()
            .map(|&cell| f64::from(cell == Cell::Wall))
            .collect();
        for (index, value) in active.into_iter().zip(solution) {
            values[index] = value.clamp(0.0, 1.0);
        }
        // Extrapolate one ghost layer for contour extraction. The caller
        // clips the extrapolated contour at the legal enclosure.
        let mut extended = values.clone();
        for (i, cell) in cells.iter().enumerate() {
            if *cell != Cell::Reflect {
                continue;
            }
            let adjacent = [
                i.checked_sub(1).filter(|_| i % width > 0),
                i.checked_sub(width),
                (i % width + 1 < width).then_some(i + 1),
                (i + width < cells.len()).then_some(i + width),
            ];
            let mut count = 0;
            let mut sum = 0.0;
            for j in adjacent
                .into_iter()
                .flatten()
                .filter(|&j| cells[j] != Cell::Reflect)
            {
                sum += values[j];
                count += 1;
            }
            if count > 0 {
                extended[i] = sum / f64::from(count);
            }
        }

        Some(Self {
            origin,
            pitch,
            width,
            height,
            values: extended,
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

    pub(in crate::polygon_flow) fn contours(&self, level: f64) -> Paths64 {
        contour::marching_squares(
            self.width,
            self.height,
            &self.values,
            level,
            |x, y, dx, dy, t| {
                let [lo, hi] = self.edges[y * self.width + x][dy];
                let a = station(self.origin, self.pitch, x, y);
                let b = station(self.origin, self.pitch, x + dx, y + dy);
                mix(a, b, lo + (hi - lo) * t)
            },
        )
        .into_iter()
        .filter_map(|contour| {
            let mut path = ring(&contour.points);
            // Keep high potential (stock) on the right of the cut.
            path.reverse();
            if contour.closed && path.len() >= 3 {
                path.push(path[0]);
            }
            (path.len() >= 2).then_some(path)
        })
        .collect()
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
    fn straight_level_set_between_source_wall_and_reflecting_ends() {
        let rectangle = |left, right, bottom, top| {
            vec![ring(&[
                [left, bottom],
                [right, bottom],
                [right, top],
                [left, top],
            ])]
        };
        let touching = rectangle(0.0, 16.0, 0.0, 24.0);
        let source = rectangle(-2.0, 0.0, 0.0, 24.0);
        let wall = rectangle(16.0, 18.0, 0.0, 24.0);
        let field = Field::mixed(&touching, &source, &wall, 0.3, |_| true).unwrap();
        let level = field.contours(0.5);
        let interior: Vec<_> = level
            .iter()
            .flatten()
            .copied()
            .map(mm)
            .filter(|p| p[0] > 0.0 && p[0] < 16.0 && p[1] > 1.0 && p[1] < 23.0)
            .collect();
        assert!(interior.len() > 50);
        assert!(interior.iter().all(|p| (p[0] - 8.0).abs() < 0.02));
        assert!(interior.windows(2).all(|pair| pair[0][1] < pair[1][1]));
    }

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
