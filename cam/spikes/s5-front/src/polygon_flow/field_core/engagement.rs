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
    bottom: f64,
    edges: Vec<[Point; 2]>,
    rows: Vec<Vec<usize>>,
}

impl Gauge {
    pub(super) fn new(stock: &Paths64, radius: f64) -> Self {
        let edges: Vec<_> = stock
            .iter()
            .flat_map(|path| path.iter().zip(path.iter().cycle().skip(1)))
            .filter(|(a, b)| a != b)
            .map(|(&a, &b)| [mm(a), mm(b)])
            .collect();
        let ys = edges.iter().flatten().map(|p| p[1]);
        let bottom = ys.clone().reduce(f64::min).unwrap_or(0.0) - radius;
        let top = ys.reduce(f64::max).unwrap_or(0.0) + radius;
        let row = |y| ((y - bottom) / radius) as usize;
        let mut rows = vec![Vec::new(); row(top) + 1];
        for (i, &[a, b]) in edges.iter().enumerate() {
            for bin in &mut rows[row(a[1].min(b[1]) - radius)..=row(a[1].max(b[1]) + radius)] {
                bin.push(i);
            }
        }
        Self {
            region: Region::indexed(stock),
            radius,
            bottom,
            edges,
            rows,
        }
    }

    fn at(&self, centre: Point, tangent: Point, crossings: &mut Vec<f64>) -> Load {
        if centre[1] < self.bottom {
            return Load::default();
        }
        let Some(row) = self
            .rows
            .get(((centre[1] - self.bottom) / self.radius) as usize)
        else {
            return Load::default();
        };
        let normal = [-tangent[1], tangent[0]];
        crossings.clear();
        crossings.extend([-FRAC_PI_2, 0.0, FRAC_PI_2]);
        for &i in row {
            let [a, b] = self.edges[i];
            if centre[0] < a[0].min(b[0]) - self.radius
                || centre[0] > a[0].max(b[0]) + self.radius
                || centre[1] < a[1].min(b[1]) - self.radius
                || centre[1] > a[1].max(b[1]) + self.radius
            {
                continue;
            }
            let edge = sub(b, a);
            let start = sub(a, centre);
            let len2 = dot(edge, edge);
            let closest = -dot(start, edge) / len2;
            let cross = start[0] * edge[1] - start[1] * edge[0];
            let discriminant = self.radius.powi(2) - cross * cross / len2;
            if discriminant <= 0.0 {
                continue;
            }
            let delta = (discriminant / len2).sqrt();
            for t in [closest - delta, closest + delta] {
                if (0.0..=1.0).contains(&t) {
                    let hit = mix(start, sub(b, centre), t);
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
