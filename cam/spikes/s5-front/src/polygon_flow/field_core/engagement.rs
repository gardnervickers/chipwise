use super::*;
use std::f64::consts::FRAC_PI_2;

const PROBE_PITCH: f64 = 0.40;
const LEFT_TOLERANCE: f64 = 1e-7;

#[derive(Clone, Copy, Default)]
pub(super) struct Load {
    right: f64,
    left: f64,
}

impl Load {
    pub(super) fn angle(self) -> f64 {
        self.right + self.left
    }

    pub(super) fn climb(self, limit: f64) -> bool {
        self.left <= LEFT_TOLERANCE && self.angle() <= limit
    }
}

#[derive(Clone, Copy)]
pub(super) struct Probe {
    pub(super) middle: Load,
    ends: [Load; 2],
}

impl Probe {
    pub(super) fn climb(self, limit: f64) -> bool {
        self.middle.climb(limit) && self.ends.into_iter().all(|load| load.climb(limit))
    }
}

/// Intersect the cutter circle with the chronological Clipper polygon. Between
/// consecutive crossings, one winding query classifies the entire arc.
pub(super) struct Gauge {
    region: Region,
    radius: f64,
    low: Point,
    high: Point,
    pitch: Point,
    dimensions: [usize; 2],
    edges: Vec<Edge>,
    bins: Vec<Vec<usize>>,
}

struct Edge {
    a: Point,
    delta: Point,
    inverse_length_squared: f64,
    low: Point,
    high: Point,
}

impl Gauge {
    pub(super) fn new(stock: &Paths64, radius: f64) -> Self {
        let edges: Vec<_> = stock
            .iter()
            .flat_map(|path| path.iter().zip(path.iter().cycle().skip(1)))
            .filter(|(a, b)| a != b)
            .map(|(&a, &b)| {
                let [a, b] = [mm(a), mm(b)];
                let delta = sub(b, a);
                Edge {
                    a,
                    delta,
                    inverse_length_squared: dot(delta, delta).recip(),
                    low: std::array::from_fn(|i| a[i].min(b[i]) - radius),
                    high: std::array::from_fn(|i| a[i].max(b[i]) + radius),
                }
            })
            .collect();
        let low = std::array::from_fn(|i| {
            edges
                .iter()
                .map(|e| e.low[i])
                .reduce(f64::min)
                .unwrap_or(0.0)
        });
        let high = std::array::from_fn(|i| {
            edges
                .iter()
                .map(|e| e.high[i])
                .reduce(f64::max)
                .unwrap_or(0.0)
        });
        let pitch = std::array::from_fn(|i| radius.max((high[i] - low[i]) / 128.0));
        let index = |p: Point| -> [usize; 2] {
            std::array::from_fn(|i| ((p[i] - low[i]) / pitch[i]) as usize)
        };
        let dimensions = index(high).map(|n| n + 1);
        let mut bins = vec![Vec::new(); dimensions[0] * dimensions[1]];
        for (i, edge) in edges.iter().enumerate() {
            let [x0, y0] = index(edge.low);
            let [x1, y1] = index(edge.high);
            for y in y0..=y1 {
                for bin in &mut bins[y * dimensions[0] + x0..=y * dimensions[0] + x1] {
                    bin.push(i);
                }
            }
        }
        Self {
            region: Region::indexed(stock),
            radius,
            low,
            high,
            pitch,
            dimensions,
            edges,
            bins,
        }
    }

    fn at(&self, centre: Point, tangent: Point, crossings: &mut Vec<f64>) -> Load {
        if (0..2).any(|i| centre[i] < self.low[i] || centre[i] > self.high[i]) {
            return Load::default();
        }
        let [x, y] = std::array::from_fn(|i| ((centre[i] - self.low[i]) / self.pitch[i]) as usize);
        let bin = &self.bins[y * self.dimensions[0] + x];
        let normal = [-tangent[1], tangent[0]];
        crossings.clear();
        crossings.extend([-FRAC_PI_2, 0.0, FRAC_PI_2]);
        for &i in bin {
            let edge = &self.edges[i];
            if centre[0] < edge.low[0]
                || centre[0] > edge.high[0]
                || centre[1] < edge.low[1]
                || centre[1] > edge.high[1]
            {
                continue;
            }
            let start = sub(edge.a, centre);
            let closest = -dot(start, edge.delta) * edge.inverse_length_squared;
            let cross = start[0] * edge.delta[1] - start[1] * edge.delta[0];
            let discriminant = self.radius.powi(2) - cross * cross * edge.inverse_length_squared;
            if discriminant <= 0.0 {
                continue;
            }
            let delta = (discriminant * edge.inverse_length_squared).sqrt();
            for t in [closest - delta, closest + delta] {
                if (0.0..=1.0).contains(&t) {
                    let hit = std::array::from_fn(|i| start[i] + t * edge.delta[i]);
                    let forward = dot(hit, tangent);
                    if forward > 0.0 {
                        crossings.push(dot(hit, normal).atan2(forward));
                    }
                }
            }
        }
        crossings.sort_unstable_by(f64::total_cmp);
        let mut load = Load::default();
        for pair in crossings.windows(2) {
            let width = pair[1] - pair[0];
            if width <= 1e-9 {
                continue;
            }
            let angle = (pair[0] + pair[1]) * 0.5;
            let (sine, cosine) = angle.sin_cos();
            let point = std::array::from_fn(|i| {
                centre[i] + self.radius * (tangent[i] * cosine + normal[i] * sine)
            });
            if self.region.contains(point) {
                if angle < 0.0 {
                    load.right += width;
                } else {
                    load.left += width;
                }
            }
        }
        load
    }

    pub(super) fn probes(&self, path: &Path64) -> Vec<Probe> {
        let mut crossings = Vec::new();
        path.windows(2)
            .map(|edge| {
                let [a, b] = [mm(edge[0]), mm(edge[1])];
                let tangent = direction(a, b);
                Probe {
                    middle: self.at(mix(a, b, 0.5), tangent, &mut crossings),
                    ends: [a, b].map(|p| self.at(p, tangent, &mut crossings)),
                }
            })
            .collect()
    }

    pub(super) fn midpoint_load(&self, edge: &[Point64]) -> Load {
        let [a, b] = [mm(edge[0]), mm(edge[1])];
        self.at(mix(a, b, 0.5), direction(a, b), &mut Vec::new())
    }

    pub(super) fn midpoints(&self, path: &Path64) -> Vec<Load> {
        let mut crossings = Vec::new();
        path.windows(2)
            .map(|edge| {
                let [a, b] = [mm(edge[0]), mm(edge[1])];
                self.at(mix(a, b, 0.5), direction(a, b), &mut crossings)
            })
            .collect()
    }

    /// Reuse the spacing probes. A chord excluded by its midpoint cannot
    /// contribute to a stretch, so its endpoints need no circle intersection.
    pub(super) fn probes_with_midpoints(
        &self,
        path: &Path64,
        middles: &[Load],
        minimum: f64,
        limit: f64,
    ) -> Vec<Probe> {
        let mut crossings = Vec::new();
        path.windows(2)
            .zip(middles)
            .map(|(edge, &middle)| {
                let ends = if middle.angle() > 0.85 * minimum && middle.climb(limit) {
                    let [a, b] = [mm(edge[0]), mm(edge[1])];
                    let tangent = direction(a, b);
                    [a, b].map(|p| self.at(p, tangent, &mut crossings))
                } else {
                    [middle; 2]
                };
                Probe { middle, ends }
            })
            .collect()
    }

    pub(super) fn fits(&self, path: &Path64, limit: f64) -> bool {
        let mut crossings = Vec::new();
        path.windows(2).all(|edge| {
            let [a, b] = [mm(edge[0]), mm(edge[1])];
            let tangent = direction(a, b);
            let count = (distance(a, b) / (PROBE_PITCH * 0.5)).ceil() as usize;
            (0..=count).all(|i| {
                let centre = mix(a, b, i as f64 / count as f64);
                self.at(centre, tangent, &mut crossings).climb(limit)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_forward_arc_on_a_straight_stock_edge() {
        let stock = vec![ring(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 0.0],
            [-20.0, 0.0],
        ])];
        let gauge = Gauge::new(&stock, 6.0);
        let mut crossings = Vec::new();
        let climb = gauge.at([0.0, 4.0], [1.0, 0.0], &mut crossings);
        let conventional = gauge.at([0.0, 4.0], [-1.0, 0.0], &mut crossings);
        let expected = (2.0_f64 / 3.0).acos();
        assert!((climb.right - expected).abs() < 1e-8);
        assert_eq!(climb.left, 0.0);
        assert!((conventional.left - expected).abs() < 1e-8);
        assert_eq!(conventional.right, 0.0);
    }
}
