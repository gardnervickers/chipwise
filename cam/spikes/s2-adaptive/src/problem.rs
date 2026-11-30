use serde::{Deserialize, Serialize};

pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Domain {
    Plane,
    Periodic { period: f64 },
}

impl Domain {
    pub fn delta(self, a: Point, b: Point) -> Point {
        let mut v = [b[0] - a[0], b[1] - a[1]];
        if let Self::Periodic { period } = self {
            v[1] = (v[1] + 0.5 * period).rem_euclid(period) - 0.5 * period;
        }
        v
    }

    pub fn wrap(self, mut q: Point) -> Point {
        if let Self::Periodic { period } = self {
            q[1] = q[1].rem_euclid(period);
        }
        q
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Polygon {
    pub outer: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Region {
    pub polygons: Vec<Polygon>,
    /// Circuits with no circumferential boundary. Only valid on a periodic chart.
    pub bands: Vec<[f64; 2]>,
}

fn edges(path: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    path.iter()
        .copied()
        .zip(path.iter().copied().cycle().skip(1))
}

fn contains_loop(path: &[Point], q: Point) -> bool {
    let mut inside = false;
    for (a, b) in edges(path) {
        if (a[1] > q[1]) != (b[1] > q[1])
            && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

fn bounds(points: impl Iterator<Item = Point>) -> [Point; 2] {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for q in points {
        for i in 0..2 {
            lo[i] = lo[i].min(q[i]);
            hi[i] = hi[i].max(q[i]);
        }
    }
    [lo, hi]
}

impl Polygon {
    fn contains(&self, q: Point) -> bool {
        contains_loop(&self.outer, q) && !self.holes.iter().any(|h| contains_loop(h, q))
    }

    fn images(&self, domain: Domain, q: Point) -> std::array::IntoIter<Option<Point>, 3> {
        match domain {
            Domain::Plane => [Some(q), None, None],
            Domain::Periodic { period } => {
                // Loops are supplied as continuous lifts in the covering chart,
                // with a circumferential extent shorter than one revolution.
                let anchor = self.outer.first().map_or(0., |v| v[1]);
                let y = anchor + (q[1] - anchor + period / 2.).rem_euclid(period) - period / 2.;
                [
                    Some([q[0], y]),
                    Some([q[0], y - period]),
                    Some([q[0], y + period]),
                ]
            }
        }
        .into_iter()
    }

    fn signed_distance(&self, q: Point, scale: Point) -> f64 {
        let mut best = f64::INFINITY;
        for path in std::iter::once(&self.outer).chain(&self.holes) {
            for (a, b) in edges(path) {
                let v = [(b[0] - a[0]) * scale[0], (b[1] - a[1]) * scale[1]];
                let w = [(q[0] - a[0]) * scale[0], (q[1] - a[1]) * scale[1]];
                let n = v[0] * v[0] + v[1] * v[1];
                let t = if n == 0. {
                    0.
                } else {
                    ((v[0] * w[0] + v[1] * w[1]) / n).clamp(0., 1.)
                };
                let x = w[0] - t * v[0];
                let y = w[1] - t * v[1];
                best = best.min(x * x + y * y);
            }
        }
        let sign = if self.contains(q) { 1. } else { -1. };
        sign * best.sqrt()
    }
}

impl Region {
    pub fn contains(&self, domain: Domain, q: Point) -> bool {
        self.bands.iter().any(|[a, b]| q[0] >= *a && q[0] <= *b)
            || self
                .polygons
                .iter()
                .any(|p| p.images(domain, q).flatten().any(|image| p.contains(image)))
    }

    pub fn signed_distance(&self, domain: Domain, q: Point, scale: Point) -> f64 {
        let mut distance = f64::NEG_INFINITY;
        for [left, right] in &self.bands {
            distance = distance.max((q[0] - left).min(right - q[0]) * scale[0]);
        }
        for polygon in &self.polygons {
            for image in polygon.images(domain, q).flatten() {
                distance = distance.max(polygon.signed_distance(image, scale));
            }
        }
        distance
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum CuttingSense {
    Climb,
    Conventional,
}

#[derive(Clone, Copy)]
pub enum Metric {
    Constant(Point),
    Local(fn(Point) -> Point),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ChartProblem {
    pub name: String,
    pub level: f64,
    /// Depth traversed from the previous stock level or shell top.
    pub stepdown_mm: f64,
    pub domain: Domain,
    /// Non-overlapping polygons and full bands, already compensated for allowance.
    /// Includes the air-side extension at an open stock edge.
    pub region: Region,
    /// Actual stock in the machining region, with rest-material holes if present.
    pub initial_material: Region,
    pub tool_radius: f64,
    pub target_deg: f64,
    pub cutting_sense: CuttingSense,
    pub min_cut_radius: f64,
    #[serde(skip)]
    pub metric: Option<Metric>,
    pub open_entry: Option<Point>,
    /// Start preference only. The periodic lattice remains aligned to chart_origin.
    pub entry_anchor: Option<Point>,
    pub chart_origin: f64,
    pub shell_scale: Point,
}

impl ChartProblem {
    pub fn scale(&self, q: Point) -> Point {
        match self.metric {
            None => [1., 1.],
            Some(Metric::Constant(scale)) => scale,
            Some(Metric::Local(scale)) => scale(q),
        }
    }

    pub fn bounds(&self) -> [Point; 2] {
        let [mut lo, mut hi] = bounds(
            self.region
                .polygons
                .iter()
                .flat_map(|p| p.outer.iter().copied()),
        );
        for [left, right] in &self.region.bands {
            lo[0] = lo[0].min(*left);
            hi[0] = hi[0].max(*right);
        }
        if let Domain::Periodic { period } = self.domain {
            lo[1] = self.chart_origin;
            hi[1] = self.chart_origin + period;
        }
        [lo, hi]
    }

    pub fn clearance(&self, q: Point) -> f64 {
        let base = self.region.signed_distance(self.domain, q, [1., 1.]);
        let scale = self.scale(q);
        if scale != [1., 1.] {
            base.min(self.region.signed_distance(self.domain, q, scale))
        } else {
            base
        }
    }

    pub fn allowed(&self, q: Point) -> bool {
        self.clearance(q) >= self.tool_radius - 0.000_002
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Entry,
    Cut,
    Link,
    Lift,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub to: Point,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Helix,
    Plunge,
    Outside,
    Ramp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryEvent {
    pub first_move: usize,
    pub kind: EntryKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutPhase {
    #[default]
    Main,
    Recovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CutRun {
    pub first_move: usize,
    pub phase: CutPhase,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Path {
    pub start: Option<Point>,
    pub moves: Vec<Move>,
    #[serde(default)]
    pub entries: Vec<EntryEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cut_runs: Vec<CutRun>,
    pub notes: Vec<String>,
    pub failure: Option<String>,
}
